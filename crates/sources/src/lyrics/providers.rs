//! The eleven lyrics sources, one request chain each. Every answer that is not usable is a miss (None), so one dead
//! site never holds the others up.

use super::*;
use crate::youtube::links::is_youtube_id;
use crate::{Http, Result, SourceError};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};
use model::Song;
use serde_json::{Value, json};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::time::sleep;

const BUDGET: Duration = Duration::from_secs(4);
const KUGOU_BUDGET: Duration = Duration::from_secs(5);
const LRCLIB_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_ANSWER: u64 = 10_000_000;

const YTM_WEB: &str = r#"{"clientName":"WEB_REMIX","clientVersion":"1.20241127.01.00","hl":"en"}"#;
const YTM_ANDROID: &str =
    r#"{"clientName":"ANDROID_MUSIC","clientVersion":"7.27.52","androidSdkVersion":34,"hl":"en"}"#;
const YTM_ANDROID_UA: &str = "com.google.android.apps.youtube.music/7.27.52 (Linux; U; Android 14) gzip";

/// One base url per host; tests point them at a local server.
#[derive(Clone, Debug)]
pub struct ProviderBases {
    pub youtube_music: String,
    pub kugou_lyrics: String,
    pub kugou_songs: String,
    /// BetterLyrics and QQ Music's endpoint share this host.
    pub boidu: String,
    pub lrc_red: String,
    pub simpmusic: String,
    pub netease: String,
    pub deezer_api: String,
    pub deezer_auth: String,
    pub deezer_pipe: String,
    pub lastwave: String,
    pub unison: String,
    pub lrclib: String,
}

impl Default for ProviderBases {
    fn default() -> Self {
        let s = String::from;
        ProviderBases {
            youtube_music: s("https://music.youtube.com/youtubei/v1"),
            kugou_lyrics: s("https://lyrics.kugou.com"),
            kugou_songs: s("https://songsearch.kugou.com"),
            boidu: s("https://lyrics-api.boidu.dev"),
            lrc_red: s("https://lrc.red"),
            simpmusic: s("https://api-lyrics.simpmusic.org"),
            netease: s("https://music.163.com"),
            deezer_api: s("https://api.deezer.com"),
            deezer_auth: s("https://auth.deezer.com"),
            deezer_pipe: s("https://pipe.deezer.com"),
            lastwave: s("https://clashgram.org"),
            unison: s("https://unison.boidu.dev"),
            lrclib: s("https://lrclib.net"),
        }
    }
}

pub struct Providers {
    http: Http,
    base: ProviderBases,
    /// Deezer's guest pass and when it ends (Unix ms).
    deezer_pass: Mutex<Option<(String, i64)>>,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn text(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn timed(lines: Vec<LyricLine>, from: &str) -> Option<Lyrics> {
    (!lines.is_empty()).then(|| Lyrics::Timed {
        lines,
        from: from.to_string(),
    })
}

fn json_of(body: &str) -> Option<Value> {
    serde_json::from_str(body).ok()
}

impl Providers {
    pub fn new(http: Http, bases: ProviderBases) -> Self {
        let trim = |s: String| s.trim_end_matches('/').to_string();
        let b = bases;
        let base = ProviderBases {
            youtube_music: trim(b.youtube_music),
            kugou_lyrics: trim(b.kugou_lyrics),
            kugou_songs: trim(b.kugou_songs),
            boidu: trim(b.boidu),
            lrc_red: trim(b.lrc_red),
            simpmusic: trim(b.simpmusic),
            netease: trim(b.netease),
            deezer_api: trim(b.deezer_api),
            deezer_auth: trim(b.deezer_auth),
            deezer_pipe: trim(b.deezer_pipe),
            lastwave: trim(b.lastwave),
            unison: trim(b.unison),
            lrclib: trim(b.lrclib),
        };
        Providers {
            http,
            base,
            deezer_pass: Mutex::new(None),
        }
    }

    fn url(base: &str, path: &str, query: &[(&str, &str)]) -> String {
        let full = format!("{base}{path}");
        match reqwest::Url::parse_with_params(&full, query) {
            Ok(u) => u.to_string(),
            Err(_) => full,
        }
    }

    /// One request: its status and body (empty unless 2xx). Errors are the network failing or time running out.
    async fn send(
        &self,
        url: &str,
        timeout: Duration,
        post: Option<String>,
        headers: &[(&str, &str)],
    ) -> Result<(u16, String)> {
        let host = || {
            reqwest::Url::parse(url)
                .ok()
                .and_then(|u| u.host_str().map(String::from))
        };
        let host = host().unwrap_or_default();
        let agent = headers
            .iter()
            .find(|(k, _)| *k == "User-Agent")
            .map_or_else(|| self.http.app_agent(), |(_, v)| v.to_string());
        let mut req = match post {
            Some(body) => self
                .http
                .client()
                .post(url)
                .header("Content-Type", "application/json")
                .body(body),
            None => self.http.client().get(url),
        };
        req = req.header("User-Agent", agent).timeout(timeout);
        for (k, v) in headers.iter().filter(|(k, _)| *k != "User-Agent") {
            req = req.header(*k, *v);
        }
        let resp = req.send().await.map_err(|e| crate::http::net_error(&e, &host))?;
        let status = resp.status().as_u16();
        if !resp.status().is_success() {
            return Ok((status, String::new()));
        }
        // the time limit covers reading the body too
        let body = tokio::time::timeout(timeout, Http::text_capped(resp, MAX_ANSWER))
            .await
            .map_err(|_| SourceError::Network(host))??;
        Ok((status, body))
    }

    /// The body of a 2xx answer within what is left of `end`; other statuses are a miss, 401/403 a refusal.
    async fn fetch_strict(
        &self,
        url: &str,
        end: Instant,
        post: Option<String>,
        headers: &[(&str, &str)],
    ) -> Result<Option<String>> {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(None);
        }
        match self.send(url, left, post, headers).await? {
            (401 | 403, _) => Err(SourceError::Refused("HTTP 401/403".into())),
            (200..=299, body) => Ok(Some(body)),
            _ => Ok(None),
        }
    }

    async fn fetch(&self, url: &str, end: Instant, post: Option<String>, headers: &[(&str, &str)]) -> Option<String> {
        self.fetch_strict(url, end, post, headers).await.ok().flatten()
    }

    async fn fetch_json(&self, url: &str, end: Instant) -> Option<Value> {
        json_of(&self.fetch(url, end, None, &[]).await?)
    }

    /// YouTube Music's own lyrics, asked by the song's video id: timed lines from the Android app's answer, else the
    /// web player's plain text. Timing that runs past the end is for another cut, so the words are kept without it.
    pub async fn youtube_music(&self, song: &Song) -> Option<Lyrics> {
        if !is_youtube_id(&song.id.0) {
            return None;
        }
        let end = Instant::now() + BUDGET;
        let base = &self.base.youtube_music;
        let body = |client: &str, key: &str, value: &str| {
            let client: Value = serde_json::from_str(client).expect("client json");
            json!({"context": {"client": client}, key: value}).to_string()
        };
        let next = self
            .fetch(
                &Self::url(base, "/next", &[("prettyPrint", "false")]),
                end,
                Some(body(YTM_WEB, "videoId", &song.id.0)),
                &[],
            )
            .await?;
        let page = regex::Regex::new(r#""browseId":"(MPLY[^"]+)""#)
            .expect("page id pattern")
            .captures(&next)?[1]
            .to_string();
        let browse = Self::url(base, "/browse", &[("prettyPrint", "false")]);
        let android = self
            .fetch(
                &browse,
                end,
                Some(body(YTM_ANDROID, "browseId", &page)),
                &[("User-Agent", YTM_ANDROID_UA)],
            )
            .await;
        if let Some(lines) = android.as_deref().and_then(youtube_timed) {
            let past = song.duration_sec > 0 && lines.last()?.at_ms > i64::from(song.duration_sec) * 1000;
            return Some(if past {
                Lyrics::Plain(lines.into_iter().map(|l| l.text).collect())
            } else {
                Lyrics::Timed {
                    lines,
                    from: YOUTUBE_MUSIC.to_string(),
                }
            });
        }
        let web = self
            .fetch(&browse, end, Some(body(YTM_WEB, "browseId", &page)), &[])
            .await?;
        youtube_plain(&web).map(Lyrics::Plain)
    }

    /// SimpMusic Lyrics, asked by the YouTube video id; a song from anywhere else has none.
    pub async fn simp_music(&self, song: &Song) -> Option<Lyrics> {
        if !is_youtube_id(&song.id.0) {
            return None;
        }
        let url = format!("{}/v1/{}", self.base.simpmusic, song.id.0);
        let body = self
            .fetch(
                &url,
                Instant::now() + BUDGET,
                None,
                &[("User-Agent", "SimpMusicLyrics/1.0"), ("Accept", "application/json")],
            )
            .await?;
        let json = json_of(&body)?;
        if json["type"] != "success" {
            return None;
        }
        timed(simpmusic_lines(&json["data"], i64::from(song.duration_sec))?, SIMPMUSIC)
    }

    /// NetEase's word-timed lyrics: a search, then the lyric of the hit that is this recording.
    pub async fn netease(&self, song: &Song) -> Option<Lyrics> {
        let end = Instant::now() + BUDGET;
        let q = format!("{} {}", song.title, song.artist);
        let search = Self::url(
            &self.base.netease,
            "/api/search/get",
            &[("s", &q), ("type", "1"), ("limit", "25")],
        );
        let json = self.fetch_json(&search, end).await?;
        let id = netease_id(
            &json["result"]["songs"],
            &song.title,
            &song.artist,
            i64::from(song.duration_sec),
        )?;
        let url = format!("{}/api/song/lyric?id={id}&lv=1&yv=1&tv=-1", self.base.netease);
        let lyric = self.fetch_json(&url, end).await?;
        timed(parse_yrc(lyric["yrc"]["lyric"].as_str()?), NETEASE)
    }

    /// Deezer's guest pass, kept until 30 s before it ends.
    async fn deezer_jwt(&self, end: Instant) -> Option<String> {
        if let Some((jwt, exp)) = self.deezer_pass.lock().expect("deezer pass").clone()
            && now_ms() < exp - 30_000
        {
            return Some(jwt);
        }
        let url = format!("{}/login/anonymous?jo=p&rto=c", self.base.deezer_auth);
        let jwt = text(&self.fetch_json(&url, end).await?, "jwt");
        let payload = URL_SAFE_NO_PAD
            .decode(jwt.split('.').nth(1)?.trim_end_matches('='))
            .ok()?;
        let exp = json_of(&String::from_utf8(payload).ok()?)?["exp"].as_i64()? * 1000;
        *self.deezer_pass.lock().expect("deezer pass") = Some((jwt.clone(), exp));
        Some(jwt)
    }

    fn forget_deezer_pass(&self) {
        *self.deezer_pass.lock().expect("deezer pass") = None;
    }

    /// Deezer's word-timed lyrics. A refused or stale pass is forgotten so the next song logs in again.
    pub async fn deezer(&self, song: &Song) -> Option<Lyrics> {
        let end = Instant::now() + BUDGET;
        let q = format!("{} {}", song.title, song.artist);
        let search = Self::url(&self.base.deezer_api, "/search", &[("q", &q), ("limit", "10")]);
        let json = self.fetch_json(&search, end).await?;
        let id = deezer_id(&json["data"], &song.title, &song.artist, i64::from(song.duration_sec))?;
        let query = format!(
            "query {{ track(trackId: \"{id}\") {{ lyrics {{ synchronizedWordByWordLines {{ start end words {{ start end word }} }} }} }} }}"
        );
        let auth = format!("Bearer {}", self.deezer_jwt(end).await?);
        let url = format!("{}/api", self.base.deezer_pipe);
        let answer = match self
            .fetch_strict(
                &url,
                end,
                Some(json!({ "query": query }).to_string()),
                &[("Authorization", &auth)],
            )
            .await
        {
            Ok(a) => a?,
            Err(_) => {
                self.forget_deezer_pass();
                return None;
            }
        };
        let json = json_of(&answer)?;
        if json.get("errors").is_some() {
            self.forget_deezer_pass();
            return None;
        }
        let lines = deezer_lines(
            &json["data"]["track"]["lyrics"]["synchronizedWordByWordLines"],
            i64::from(song.duration_sec),
        );
        timed(lines, DEEZER)
    }

    /// QQ Music's karaoke lyrics through BetterLyrics' endpoint.
    pub async fn qq(&self, song: &Song) -> Option<Lyrics> {
        let d = song.duration_sec.to_string();
        let url = Self::url(
            &self.base.boidu,
            "/qq/getLyrics",
            &[("s", &song.title), ("a", &song.artist), ("d", &d)],
        );
        let json = self.fetch_json(&url, Instant::now() + BUDGET).await?;
        timed(parse_qrc(json["lyrics"].as_str()?), PORTATO)
    }

    /// Lastwave's best guess, accepted only when it is the same recording.
    pub async fn lastwave(&self, song: &Song) -> Option<Lyrics> {
        let d = song.duration_sec.to_string();
        let mut q = vec![("title", song.title.as_str()), ("artist", song.artist.as_str())];
        if song.duration_sec > 0 {
            q.push(("duration", &d));
        }
        let url = Self::url(&self.base.lastwave, "/v1/lyrics", &q);
        let json = self.fetch_json(&url, Instant::now() + BUDGET).await?;
        let sec = json["durationMs"].as_f64().filter(|&ms| ms > 0.0).map(|ms| ms / 1000.0);
        if !same_recording(
            &text(&json, "title"),
            &text(&json, "artist"),
            sec,
            &song.title,
            &song.artist,
            i64::from(song.duration_sec),
        ) {
            return None;
        }
        timed(lastwave_lines(&json["lines"]), LASTWAVE)
    }

    /// Unison: listener-contributed, answers with TTML, LRC or plain text (plain is left to LRCLIB).
    pub async fn unison(&self, song: &Song) -> Option<Lyrics> {
        let d = song.duration_sec.to_string();
        let url = Self::url(
            &self.base.unison,
            "/lyrics",
            &[("song", &song.title), ("artist", &song.artist), ("duration", &d)],
        );
        let json = self.fetch_json(&url, Instant::now() + BUDGET).await?;
        if json["success"] != true {
            return None;
        }
        let data = &json["data"];
        timed(
            unison_lines(&text(data, "lyrics"), &text(data, "format"), &text(data, "syncType"))?,
            UNISON,
        )
    }

    /// BetterLyrics only answers for songs someone has looked up before.
    pub async fn better_lyrics(&self, song: &Song) -> Option<Lyrics> {
        let d = song.duration_sec.to_string();
        let url = Self::url(
            &self.base.boidu,
            "/getLyrics",
            &[("s", &song.title), ("a", &song.artist), ("d", &d)],
        );
        let json = self.fetch_json(&url, Instant::now() + BUDGET).await?;
        timed(parse_ttml(json["ttml"].as_str()?), BETTER_LYRICS)
    }

    /// lrc.red's search is free text, so a hit counts only when `best_hit` is sure it is this recording.
    pub async fn lrc_red(&self, song: &Song) -> Option<Lyrics> {
        let end = Instant::now() + BUDGET;
        let q = format!("{} {}", song.title, song.artist);
        let url = Self::url(&self.base.lrc_red, "/search.json", &[("q", &q)]);
        let json = self.fetch_json(&url, end).await?;
        let isrc = best_hit(&json["hits"], &song.title, &song.artist, i64::from(song.duration_sec))?;
        let ttml = self
            .fetch(&format!("{}/s/{isrc}.ttml", self.base.lrc_red), end, None, &[])
            .await?;
        timed(parse_ttml(&ttml), LRC_RED)
    }

    /// KuGou's karaoke lyrics, with its line-timed file as the fallback. The lyric search is by "Artist - Title"; when
    /// that finds nothing, the song search gives file hashes and the lyric search is asked by hash.
    pub async fn kugou(&self, song: &Song) -> Option<Lyrics> {
        let end = Instant::now() + KUGOU_BUDGET;
        let sec = i64::from(song.duration_sec);
        let ms = (sec * 1000).to_string();
        let search = |keyword: String, hash: String| {
            let url = Self::url(
                &self.base.kugou_lyrics,
                "/search",
                &[
                    ("ver", "1"),
                    ("man", "yes"),
                    ("client", "pc"),
                    ("keyword", &keyword),
                    ("duration", &ms),
                    ("hash", &hash),
                ],
            );
            async move {
                let json = self.fetch_json(&url, end).await?;
                Some(json["candidates"].clone()).filter(|c| c.as_array().is_some_and(|a| !a.is_empty()))
            }
        };
        let mut candidates = search(format!("{} - {}", song.artist, song.title), String::new()).await;
        if candidates.is_none() {
            let q = format!("{} {}", song.artist, song.title);
            let url = Self::url(
                &self.base.kugou_songs,
                "/song_search_v2",
                &[
                    ("keyword", &q),
                    ("page", "1"),
                    ("pagesize", "10"),
                    ("platform", "WebFilter"),
                ],
            );
            let lists = self.fetch_json(&url, end).await?;
            for hash in kugou_hashes(&lists["data"]["lists"], &song.title, &song.artist, sec) {
                candidates = search(String::new(), hash).await;
                if candidates.is_some() {
                    break;
                }
            }
        }
        for hit in kugou_pick(&candidates?, &song.title, &song.artist, sec) {
            let (id, key) = (text(&hit, "id"), text(&hit, "accesskey"));
            let download = |fmt: &'static str| {
                let url = Self::url(
                    &self.base.kugou_lyrics,
                    "/download",
                    &[
                        ("fmt", fmt),
                        ("charset", "utf8"),
                        ("client", "pc"),
                        ("ver", "1"),
                        ("id", &id),
                        ("accesskey", &key),
                    ],
                );
                async move { Some(text(&self.fetch_json(&url, end).await?, "content")) }
            };
            let karaoke = download("krc").await.and_then(|c| decode_krc(&c));
            let text = match &karaoke {
                Some(t) => t.clone(),
                None => {
                    let Some(raw) = download("lrc").await else { continue };
                    let clean: String = raw
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/'))
                        .collect();
                    let Some(t) = STANDARD_NO_PAD
                        .decode(clean)
                        .ok()
                        .and_then(|b| String::from_utf8(b).ok())
                    else {
                        continue;
                    };
                    t
                }
            };
            if other_edition(&text, &song.title) {
                continue;
            }
            let lines = if karaoke.is_some() {
                parse_krc(&text)
            } else {
                kugou_lines(&text)
            };
            if let Some(l) = lines {
                return timed(l, KUGOU);
            }
        }
        None
    }

    /// One LRCLIB request: 404 is no answer, any other failure an error to retry.
    async fn lrclib_call(&self, url: &str) -> Result<Option<Value>> {
        let (status, body) = self.send(url, LRCLIB_TIMEOUT, None, &[]).await?;
        match status {
            404 => Ok(None),
            200..=299 => serde_json::from_str(&body)
                .map(Some)
                .map_err(|e| SourceError::Parse(e.to_string())),
            code => Err(crate::http::status_error(code, "lrclib")),
        }
    }

    /// The site is often briefly busy (503): three tries, a second then two seconds apart.
    async fn tries(&self, url: &str) -> Result<Option<Value>> {
        for n in 1..=2u64 {
            if let Ok(v) = self.lrclib_call(url).await {
                return Ok(v);
            }
            sleep(Duration::from_secs(n)).await;
        }
        self.lrclib_call(url).await
    }

    /// LRCLIB: the exact record, else the closest search hit, else a title-only search. An error means it could not be
    /// asked (offline, busy); an instrumental record is the answer, no lyrics.
    pub async fn lrclib(&self, song: &Song) -> Result<Option<Lyrics>> {
        let base = &self.base.lrclib;
        let sec = i64::from(song.duration_sec);
        let d = song.duration_sec.to_string();
        let exact = Self::url(
            base,
            "/api/get",
            &[
                ("track_name", &song.title),
                ("artist_name", &song.artist),
                ("duration", &d),
            ],
        );
        let record = self.tries(&exact).await?;
        if record.as_ref().is_some_and(|r| r["instrumental"] == true) {
            return Ok(None);
        }
        if let Some(l) = record.as_ref().and_then(from_entry) {
            return Ok(Some(l));
        }
        let near = Self::url(
            base,
            "/api/search",
            &[("track_name", &song.title), ("artist_name", &song.artist)],
        );
        if let Some(l) = self
            .tries(&near)
            .await?
            .and_then(|r| pick_closest(&r, sec, &song.title))
        {
            return Ok(Some(l));
        }
        // the last try, for an artist the channel name kept hidden; any failure is a miss
        if song.duration_sec == 0 {
            return Ok(None);
        }
        let by_title = Self::url(base, "/api/search", &[("track_name", &song.title)]);
        Ok(self
            .lrclib_call(&by_title)
            .await
            .ok()
            .flatten()
            .and_then(|r| pick_same_title(&r, &song.title, &song.artist, sec)))
    }
}
