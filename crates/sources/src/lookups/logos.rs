use crate::Http;
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// A "no logo for this artist" answer is trusted this long.
pub const NO_LOGO_DAYS: u64 = 30;
/// A logo is a few hundred KB; this keeps a bad address from filling the memory.
const MAX_LOGO_BYTES: u64 = 5_000_000;
/// How long to wait before asking a busy MusicBrainz again.
const BUSY_WAITS_MS: [u64; 3] = [1_500, 3_000, 5_000];
const PNG: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];

/// The three services' base addresses, no trailing slash needed.
#[derive(Clone, Debug)]
pub struct LogoBases {
    pub musicbrainz: String,
    pub fanart: String,
    pub wikidata: String,
}

impl Default for LogoBases {
    fn default() -> Self {
        Self {
            musicbrainz: "https://musicbrainz.org".into(),
            fanart: "https://webservice.fanart.tv".into(),
            wikidata: "https://www.wikidata.org".into(),
        }
    }
}

enum Answer {
    Logo(String),
    None,
    Later,
}

/// Official artist logos: the MusicBrainz id, then fanart.tv's logos for it. Logos and "none found" markers live in `dir`.
/// Only a clear "no match" leaves a marker; a refused key, a limit or a network problem leaves nothing, so the next visit asks again.
pub struct ArtistLogos {
    http: Http,
    dir: PathBuf,
    user_agent: String,
    key: Arc<dyn Fn() -> String + Send + Sync>,
    bases: LogoBases,
    project_key: String,
}

fn plain(name: &str) -> String {
    let n = name.trim().to_lowercase();
    n.strip_suffix(" - topic").unwrap_or(&n).trim().to_string()
}

fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

impl ArtistLogos {
    pub fn new(
        http: Http,
        dir: impl Into<PathBuf>,
        user_agent: &str,
        key: Arc<dyn Fn() -> String + Send + Sync>,
        bases: LogoBases,
        project_key: String,
    ) -> Self {
        let trim = |s: String| s.trim_end_matches('/').to_string();
        let bases = LogoBases {
            musicbrainz: trim(bases.musicbrainz),
            fanart: trim(bases.fanart),
            wikidata: trim(bases.wikidata),
        };
        Self {
            http,
            dir: dir.into(),
            user_agent: user_agent.into(),
            key,
            bases,
            project_key,
        }
    }

    pub async fn logo(&self, artist: &str) -> Option<PathBuf> {
        let k = (self.key)().trim().to_string();
        let want = plain(artist);
        if (k.is_empty() && self.project_key.is_empty()) || want.is_empty() {
            return None;
        }
        let id = logo_id(artist);
        let file = self.dir.join(format!("{id}.png"));
        let none = self.dir.join(format!("{id}.none"));
        if file.is_file() {
            return Some(file);
        }
        if let Ok(t) = std::fs::read_to_string(&none) {
            let at = t.trim().parse::<u128>().unwrap_or(0);
            if now_ms().saturating_sub(at) < u128::from(NO_LOGO_DAYS) * 86_400_000 {
                return None;
            }
        }
        let answer = match self.musicbrainz_id_patiently(artist, &want).await {
            None => Answer::None,
            Some(m) if m.is_empty() => Answer::Later,
            Some(m) => self.fanart_logo(&m, &k).await,
        };
        match answer {
            Answer::None => {
                std::fs::create_dir_all(&self.dir).ok()?;
                std::fs::write(&none, now_ms().to_string()).ok();
                None
            }
            Answer::Later => None,
            Answer::Logo(url) => {
                let bytes = self.download(&url).await?;
                // written beside it and moved over, so a crash half way can't leave a broken logo shown for good
                std::fs::create_dir_all(&self.dir).ok()?;
                let part = self.dir.join(format!("{id}.png.part"));
                std::fs::write(&part, bytes).ok()?;
                std::fs::rename(&part, &file).ok()?;
                Some(file)
            }
        }
    }

    /// After a new key, artists marked "none found" are asked for again.
    pub fn forget_none_found(&self) {
        let Ok(rd) = std::fs::read_dir(&self.dir) else { return };
        for e in rd
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "none"))
        {
            std::fs::remove_file(e.path()).ok();
        }
    }

    async fn get_json(&self, url: reqwest::RequestBuilder) -> Result<(u16, Option<Value>), ()> {
        let resp = url
            .header("User-Agent", &self.user_agent)
            .send()
            .await
            .map_err(|_| ())?;
        let code = resp.status().as_u16();
        if !resp.status().is_success() {
            return Ok((code, None));
        }
        let body = Http::text_capped(resp, 5_000_000).await.map_err(|_| ())?;
        Ok((code, Some(serde_json::from_str(&body).map_err(|_| ())?)))
    }

    /// MusicBrainz often turns requests away for a moment (503): wait and ask again, a few times. Some networks can't reach it
    /// at all; then, and when it stays busy, Wikidata gives the same id for most artists.
    async fn musicbrainz_id_patiently(&self, artist: &str, want: &str) -> Option<String> {
        for wait in BUSY_WAITS_MS.iter().copied().chain([0]) {
            match self.musicbrainz_id(artist, want).await {
                Err(()) => break,
                Ok(Some(id)) if id.is_empty() => {}
                Ok(id) => return id,
            }
            if wait > 0 {
                tokio::time::sleep(Duration::from_millis(wait)).await;
            }
        }
        self.wikidata_id(artist, want).await
    }

    /// The id; None for no match; Some("") for try later; Err when unreachable.
    async fn musicbrainz_id(&self, artist: &str, want: &str) -> Result<Option<String>, ()> {
        let q = format!("artist:\"{}\"", artist.replace('\\', "\\\\").replace('"', "\\\""));
        let req = self
            .http
            .client()
            .get(format!("{}/ws/2/artist", self.bases.musicbrainz))
            .query(&[("query", q.as_str()), ("fmt", "json"), ("limit", "5")]);
        let (code, v) = self.get_json(req).await?;
        let Some(v) = v else {
            // a refusal (403: this app blocked, 401) passes like a limit; only a plain empty answer means no match
            return Ok(if code == 400 || code == 404 {
                None
            } else {
                Some(String::new())
            });
        };
        Ok(v["artists"].as_array().and_then(|a| {
            a.iter()
                .find(|x| x["score"].as_i64().unwrap_or(0) >= 90 && plain(x["name"].as_str().unwrap_or("")) == want)
                .and_then(|x| x["id"].as_str())
                .filter(|s| !s.is_empty())
                .map(String::from)
        }))
    }

    /// The MusicBrainz id Wikidata keeps (P434) on the first found item whose English name is exactly the artist's.
    /// None for no match, Some("") for try later.
    async fn wikidata_id(&self, artist: &str, want: &str) -> Option<String> {
        let api = format!("{}/w/api.php", self.bases.wikidata);
        let name = artist.trim();
        let name = name.strip_suffix(" - Topic").unwrap_or(name);
        let later = Some(String::new());
        let req = self.http.client().get(&api).query(&[
            ("action", "wbsearchentities"),
            ("search", name),
            ("language", "en"),
            ("type", "item"),
            ("limit", "7"),
            ("format", "json"),
        ]);
        let Ok((_, Some(v))) = self.get_json(req).await else {
            return later;
        };
        let ids: Vec<String> = v["search"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter(|x| plain(x["label"].as_str().unwrap_or("")) == want)
                    .filter_map(|x| x["id"].as_str().filter(|s| !s.is_empty()).map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        if ids.is_empty() {
            return None;
        }
        let joined = ids.join("|");
        let req = self.http.client().get(&api).query(&[
            ("action", "wbgetentities"),
            ("ids", joined.as_str()),
            ("props", "claims"),
            ("format", "json"),
        ]);
        let Ok((_, Some(v))) = self.get_json(req).await else {
            return later;
        };
        ids.iter().find_map(|id| {
            v["entities"][id]["claims"]["P434"][0]["mainsnak"]["datavalue"]["value"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(String::from)
        })
    }

    async fn fanart_logo(&self, mbid: &str, k: &str) -> Answer {
        let key = if self.project_key.is_empty() {
            k
        } else {
            &self.project_key
        };
        let mut req = self
            .http
            .client()
            .get(format!("{}/v3/music/{mbid}", self.bases.fanart))
            .query(&[("api_key", key)]);
        if !self.project_key.is_empty() && !k.is_empty() {
            req = req.query(&[("client_key", k)]);
        }
        match self.get_json(req).await {
            Err(()) => Answer::Later,
            Ok((404, _)) => Answer::None,
            Ok((_, None)) => Answer::Later,
            Ok((_, Some(o))) => {
                let best = |name: &str| {
                    o[name]
                        .as_array()?
                        .iter()
                        .max_by_key(|x| x["likes"].as_str().and_then(|l| l.parse::<i64>().ok()).unwrap_or(0))
                        .and_then(|x| x["url"].as_str())
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                };
                best("hdmusiclogo")
                    .or_else(|| best("musiclogo"))
                    .map_or(Answer::None, Answer::Logo)
            }
        }
    }

    /// The address comes from fanart.tv: one that isn't an https address (unless fanart.tv itself is plain, in tests) gives no logo.
    async fn download(&self, url: &str) -> Option<Vec<u8>> {
        let u = reqwest::Url::parse(url).ok()?;
        let plain_ok = !self.bases.fanart.starts_with("https://");
        if u.scheme() != "https" && !(plain_ok && u.scheme() == "http") {
            return None;
        }
        let resp = self
            .http
            .client()
            .get(u)
            .header("User-Agent", &self.user_agent)
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let bytes = Http::bytes_capped(resp, MAX_LOGO_BYTES).await.ok()?;
        bytes.starts_with(&PNG).then_some(bytes)
    }
}

/// The file-name stem of an artist's logo and marker: the sha1 of the plain name.
pub fn logo_id(artist: &str) -> String {
    Sha1::digest(plain(artist).as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
