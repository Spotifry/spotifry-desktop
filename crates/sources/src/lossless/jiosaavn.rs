//! 320 kbps copies from JioSaavn's website endpoint. Unofficial; no login, no relay.

use crate::text::{is_same_recording, plain_text, search_title};
use crate::{BROWSER_AGENT, Http, Result, Song, SourceError, Stream};
use base64::Engine;
use des::Des;
use ecb::cipher::{BlockDecryptMut, KeyInit, block_padding::Pkcs7};
use serde_json::Value;

pub const DEFAULT_BASE: &str = "https://www.jiosaavn.com";
const LINK_LIFE_MS: i64 = 60 * 60 * 1000;
/// A public constant from their web player.
const KEY: &[u8; 8] = b"38346591";

/// A song in JioSaavn's search results. `artists` are the performers: `more_info.music` is the composer, so a cover has it too.
#[derive(Clone, Debug, PartialEq)]
pub struct SaavnResult {
    pub title: String,
    pub artists: Vec<String>,
    pub album: String,
    pub duration_sec: i64,
    pub has_320: bool,
    pub encrypted_url: String,
}

pub struct JioSaavn {
    http: Http,
    base: String,
    cdn: Option<String>,
}

impl JioSaavn {
    pub fn new(http: Http, base: &str) -> Self {
        JioSaavn {
            http,
            base: base.trim_end_matches('/').to_string(),
            cdn: None,
        }
    }

    /// Test hook: the 320 file is asked for at this origin instead of the link's own.
    pub fn with_cdn(mut self, origin: &str) -> Self {
        self.cdn = Some(origin.trim_end_matches('/').to_string());
        self
    }

    /// The song at 320 kbps, or None without a sure match, a refusal or a missing file.
    pub async fn find(&self, song: &Song, now: i64) -> Option<Stream> {
        let q = format!(
            "{} {}",
            search_title(song),
            song.artist.strip_suffix(" - Topic").unwrap_or(&song.artist)
        );
        let resp = self
            .http
            .client()
            .get(format!("{}/api.php", self.base))
            .query(&[
                ("__call", "search.getResults"),
                ("_format", "json"),
                ("_marker", "0"),
                ("api_version", "4"),
                ("ctx", "web6dot0"),
                ("n", "5"),
                ("p", "1"),
                ("q", q.as_str()),
            ])
            .header("User-Agent", BROWSER_AGENT)
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let body = Http::text_capped(resp, 2_000_000).await.ok()?;
        let hit = parse_saavn_results(&body).into_iter().find(|r| is_same_song(song, r))?;
        let mut link = url_320(&decrypt_media_url(&hit.encrypted_url).ok()?)?;
        if let Some(cdn) = &self.cdn {
            let path = link.splitn(4, '/').nth(3).unwrap_or_default();
            link = format!("{cdn}/{path}");
        }
        // the 320 file's name is worked out, not given: without this a missing one fails the song on every play
        let probe = self
            .http
            .client()
            .get(&link)
            .header("User-Agent", BROWSER_AGENT)
            .header("Range", "bytes=0-0")
            .send()
            .await
            .ok()?;
        matches!(probe.status().as_u16(), 200 | 206).then(|| Stream {
            url: link,
            mime: "audio/mp4".into(),
            bitrate: Some(320),
            sample_rate: None,
            headers: vec![("User-Agent".into(), BROWSER_AGENT.into())],
            origin: "saavn".into(),
            expires_at: Some(now + LINK_LIFE_MS),
        })
    }
}

/// The performers of every result that has a `more_info`; anything else in the answer is skipped.
pub fn parse_saavn_results(json: &str) -> Vec<SaavnResult> {
    let Ok(v) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    let Some(results) = v["results"].as_array() else {
        return Vec::new();
    };
    let names = |list: &Value| -> Vec<String> {
        list.as_array()
            .into_iter()
            .flatten()
            .map(|a| plain_text(a["name"].as_str().unwrap_or_default()))
            .collect()
    };
    results
        .iter()
        .filter_map(|r| {
            let info = r["more_info"].as_object()?;
            let map = info.get("artistMap").unwrap_or(&Value::Null);
            let text = |k: &str| info.get(k).and_then(Value::as_str).unwrap_or_default();
            let mut artists = names(&map["primary_artists"]);
            artists.extend(names(&map["featured_artists"]));
            Some(SaavnResult {
                title: plain_text(r["title"].as_str().unwrap_or_default()),
                artists,
                album: plain_text(text("album")),
                duration_sec: text("duration").parse().unwrap_or(0),
                has_320: text("320kbps") == "true",
                encrypted_url: text("encrypted_media_url").to_string(),
            })
        })
        .collect()
}

/// base64 (line breaks ignored), DES-ECB, PKCS5 padding, UTF-8.
pub fn decrypt_media_url(encrypted: &str) -> Result<String> {
    let bad = |what: &str| SourceError::Parse(format!("saavn link: {what}"));
    let clean: String = encrypted.split_whitespace().collect();
    let mut data = base64::engine::general_purpose::STANDARD
        .decode(clean)
        .map_err(|_| bad("not base64"))?;
    let plain = ecb::Decryptor::<Des>::new(KEY.into())
        .decrypt_padded_mut::<Pkcs7>(&mut data)
        .map_err(|_| bad("not decryptable"))?;
    String::from_utf8(plain.to_vec()).map_err(|_| bad("not text"))
}

/// The search gives the 96 kbps file; the 320 kbps one sits next to it. None for a link that doesn't look as expected.
pub fn url_320(url: &str) -> Option<String> {
    (url.starts_with("https://") && url.contains("_96.mp4")).then(|| url.replace("_96.mp4", "_320.mp4"))
}

/// Only a sure match, because a wrong song is worse than a lower bitrate.
pub fn is_same_song(song: &Song, r: &SaavnResult) -> bool {
    r.has_320 && is_same_recording(song, &r.title, &r.artists, &r.album, r.duration_sec)
}
