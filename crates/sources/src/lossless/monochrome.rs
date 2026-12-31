//! Lossless FLAC copies from Monochrome's track server. Unofficial and not ours: it can go away any day,
//! so a failure is remembered for a few minutes instead of costing every song a wait.

use crate::text::{is_same_recording, search_title};
use crate::{BROWSER_AGENT, Http, Result, Song, SourceError, Stream};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::sync::{Mutex, Semaphore};

pub const MONOCHROME_BASE: &str = "https://apiv2.monochrome.st/default";
const LINK_LIFE_MS: i64 = 60 * 60 * 1000;
const DOWN_MS: i64 = 5 * 60 * 1000;
const RATE_LIMITED_MS: i64 = 60 * 1000;
const NOT_FOUND_MS: i64 = 10 * 60 * 1000;
/// A found link is used again until this long before it expires.
const LINK_SPARE_MS: i64 = 5 * 60 * 1000;

pub type Log = Arc<dyn Fn(String) + Send + Sync>;

/// A song in Monochrome's search results. `duration_ms` is as Tidal gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct MonochromeResult {
    pub id: String,
    pub title: String,
    pub artists: Vec<String>,
    pub duration_ms: i64,
    pub playable: bool,
}

/// What was found (or not) for a song, so a tap, the lookups ahead and the upgrade check do not each ask again.
struct Seen {
    at: i64,
    stream: Option<Stream>,
}

enum Fail {
    Rate,
    Refused,
    Other(String),
}

pub struct Monochrome {
    http: Http,
    base: String,
    log: Log,
    timeout: Duration,
    down_until: AtomicI64,
    seen: StdMutex<HashMap<String, Seen>>,
    locks: StdMutex<HashMap<String, Arc<Mutex<()>>>>,
    /// The server refuses when asked too much at once, so only a couple of lookups run together.
    gate: Semaphore,
}

impl Monochrome {
    pub fn new(http: Http, base: &str, log: Log) -> Self {
        Monochrome {
            http,
            base: base.trim_end_matches('/').to_string(),
            log,
            timeout: Duration::from_secs(20),
            down_until: AtomicI64::new(0),
            seen: StdMutex::new(HashMap::new()),
            locks: StdMutex::new(HashMap::new()),
            gate: Semaphore::new(2),
        }
    }

    /// Test hook: how long a request may take before it counts as failed.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    fn log(&self, s: String) {
        (self.log)(s)
    }

    fn pause(&self, now: i64, ms: i64) -> i64 {
        self.down_until.store(now + ms, Ordering::SeqCst);
        ms / 1000
    }

    fn remember(&self, id: &str, at: i64, stream: Option<Stream>) {
        self.seen.lock().unwrap().insert(id.to_string(), Seen { at, stream });
    }

    /// `Some(answer)` when the song was looked up recently: the stream, or None for a remembered miss.
    fn recall(&self, id: &str, now: i64) -> Option<Option<Stream>> {
        let seen = self.seen.lock().unwrap();
        let s = seen.get(id)?;
        match &s.stream {
            Some(st) if st.expires_at.is_none_or(|e| e - LINK_SPARE_MS > now) => Some(Some(st.clone())),
            Some(_) => None,
            None => (now - s.at < NOT_FOUND_MS).then_some(None),
        }
    }

    fn left_alone(&self, now: i64) -> Option<i64> {
        let until = self.down_until.load(Ordering::SeqCst);
        (now < until).then_some((until - now) / 1000)
    }

    /// The song as FLAC, or None without a sure match, a refusal or a server that is left alone for now.
    pub async fn find(&self, song: &Song, now: i64) -> Option<Stream> {
        let id = song.id.0.clone();
        if let Some(r) = self.recall(&id, now) {
            if r.is_none() {
                self.log(format!("{id}: not found a moment ago, not asked again yet"));
            }
            return r;
        }
        if let Some(s) = self.left_alone(now) {
            self.log(format!("{id}: not asked, the server is left alone for {s} s more"));
            return None;
        }
        // the same song asked by several callers at once is looked up once; the others read what it found
        let lock = self.locks.lock().unwrap().entry(id.clone()).or_default().clone();
        let _held = lock.lock().await;
        if let Some(r) = self.recall(&id, now) {
            return r;
        }
        if self.left_alone(now).is_some() {
            return None;
        }
        let _permit = self.gate.acquire().await.ok()?;
        self.lookup(song, now).await
    }

    async fn lookup(&self, song: &Song, now: i64) -> Option<Stream> {
        let id = song.id.0.as_str();
        let q = format!(
            "{} {}",
            search_title(song),
            song.artist.strip_suffix(" - Topic").unwrap_or(&song.artist)
        );
        let search_url = format!("{}/search/tracks", self.base);
        let body = match self.search_once(&search_url, &q).await {
            Ok(b) => b,
            Err(Fail::Other(e)) => {
                self.log(format!("search failed ({e}), asking once more"));
                match self.search_once(&search_url, &q).await {
                    Ok(b) => b,
                    Err(f) => return self.search_failed(id, now, f),
                }
            }
            Err(f) => return self.search_failed(id, now, f),
        };
        let results = match parse_monochrome_results(&body) {
            Ok(r) => r,
            Err(e) => {
                // an error page or a new format: without the pause every song, look-ahead and upgrade check would ask again
                let s = self.pause(now, DOWN_MS);
                self.log(format!(
                    "{id}: server left alone for {s} s after an unreadable answer: {e}"
                ));
                return None;
            }
        };
        let Some(hit) = results
            .iter()
            .find(|r| r.playable && is_same_recording(song, &r.title, &r.artists, "", r.duration_ms / 1000))
        else {
            self.remember(id, now, None);
            let among: Vec<String> = results
                .iter()
                .map(|r| format!("\"{}\" {}s", r.title, r.duration_ms / 1000))
                .collect();
            self.log(format!(
                "no match for {id} \"{}\" {}s among {}",
                song.title,
                song.duration_sec,
                among.join(", ")
            ));
            return None;
        };
        let link = format!("{}/track/{}", self.base, hit.id);
        // the first bytes say whether it really is FLAC; the range's total says how big, which gives the bitrate for the label
        let resp = match self
            .http
            .client()
            .get(&link)
            .header("User-Agent", BROWSER_AGENT)
            .header("Range", "bytes=0-3")
            .timeout(self.timeout)
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => return self.network_down(id, now, &e.to_string()),
        };
        let code = resp.status().as_u16();
        if code != 200 && code != 206 {
            match code {
                429 => {
                    self.pause(now, RATE_LIMITED_MS);
                }
                401 => {
                    self.pause(now, DOWN_MS);
                }
                _ => {}
            }
            self.log(format!("{id}: the file check got answer {code}, asked again next time"));
            return None;
        }
        let total: i64 = resp
            .headers()
            .get("Content-Range")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit_once('/'))
            .and_then(|(_, t)| t.trim().parse().ok())
            .unwrap_or(0);
        let mut resp = resp;
        let mut head = Vec::new();
        while head.len() < 4 {
            match resp.chunk().await {
                Ok(Some(c)) => head.extend_from_slice(&c),
                Ok(None) => break,
                Err(e) => return self.network_down(id, now, &e.to_string()),
            }
        }
        if !head.starts_with(b"fLaC") {
            self.remember(id, now, None);
            self.log(format!("{id}: the found copy isn't FLAC"));
            return None;
        }
        let kbps = (total > 0 && hit.duration_ms > 0).then(|| (total * 8 / hit.duration_ms) as u32);
        let stream = Stream {
            url: link,
            mime: "audio/flac".into(),
            bitrate: kbps,
            sample_rate: None,
            headers: vec![("User-Agent".into(), BROWSER_AGENT.into())],
            origin: "monochrome".into(),
            expires_at: Some(now + LINK_LIFE_MS),
        };
        self.remember(id, now, Some(stream.clone()));
        Some(stream)
    }

    fn search_failed(&self, id: &str, now: i64, f: Fail) -> Option<Stream> {
        match f {
            Fail::Rate => self.network_down_for(id, now, RATE_LIMITED_MS, "HTTP 429"),
            // the desktop never has a pass to renew, so every song would be refused: the server is left alone
            Fail::Refused => {
                self.pause(now, DOWN_MS);
                self.log(format!(
                    "{id}: the search was refused and no new pass came, server left alone"
                ));
                None
            }
            Fail::Other(e) => self.network_down(id, now, &e),
        }
    }

    fn network_down(&self, id: &str, now: i64, why: &str) -> Option<Stream> {
        self.network_down_for(id, now, DOWN_MS, why)
    }

    fn network_down_for(&self, id: &str, now: i64, ms: i64, why: &str) -> Option<Stream> {
        let s = self.pause(now, ms);
        self.log(format!("{id}: server left alone for {s} s after {why}"));
        None
    }

    /// One search; a refusal and asking too often are not retried.
    async fn search_once(&self, url: &str, q: &str) -> std::result::Result<String, Fail> {
        let resp = self
            .http
            .client()
            .get(url)
            .query(&[("q", q), ("limit", "8")])
            .header("User-Agent", BROWSER_AGENT)
            .timeout(self.timeout)
            .send()
            .await
            .map_err(|e| Fail::Other(e.to_string()))?;
        match resp.status().as_u16() {
            200..=299 => Http::text_capped(resp, 2_000_000)
                .await
                .map_err(|e| Fail::Other(e.to_string())),
            401 => Err(Fail::Refused),
            429 => Err(Fail::Rate),
            c => Err(Fail::Other(format!("HTTP {c}"))),
        }
    }
}

/// Every result with a `trackId`; anything else in the answer is skipped.
pub fn parse_monochrome_results(json: &str) -> Result<Vec<MonochromeResult>> {
    let v: Value = serde_json::from_str(json).map_err(|e| SourceError::Parse(format!("monochrome: {e}")))?;
    Ok(v["tracks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let id = match &t["trackId"] {
                Value::String(s) if !s.is_empty() => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => return None,
            };
            Some(MonochromeResult {
                id,
                title: t["title"].as_str().unwrap_or_default().to_string(),
                artists: t["artistNames"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|a| a.as_str().map(String::from))
                    .collect(),
                duration_ms: t["duration"].as_i64().unwrap_or(0),
                playable: t["playable"].as_bool().unwrap_or(true),
            })
        })
        .collect())
}
