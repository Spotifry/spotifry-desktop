//! One add-on's lookups: a lossless copy of a song, or nothing. Only a sure match is used: the same recording, a FLAC
//! file (its first bytes, through a Range request) or a DASH playlist whose track is FLAC, not encrypted.
//! A request carries the search words, the track id and the quality, with the app's User-Agent; nothing about the listener.

use super::addon::{is_home_host, is_safe_add_on_link};
use super::dash::parse_dash;
use super::monochrome::Log;
use crate::text::{is_same_recording, search_title};
use crate::{Http, Song, SourceError, Stream};
use model::AddOn;
use reqwest::{RequestBuilder, Url};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::sync::{Mutex, watch};

pub const DASH_MIME: &str = "application/dash+xml";
const LINK_LIFE_MS: i64 = 30 * 60 * 1000;
const NOT_FOUND_MS: i64 = 3 * 60 * 1000;
const SKIP_MS: i64 = 3 * 60 * 1000;
const MAX_JSON_BYTES: u64 = 2_000_000;
const MAX_PLAYLIST_BYTES: u64 = 4_000_000;

/// How an add-on did lately, for its row. Kept in memory only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddOnStatus {
    Unknown,
    Working,
    NoMatch,
    /// Three songs in a row failed: not asked until `retry_at_ms`.
    NotAnswering {
        retry_at_ms: i64,
    },
}

/// Why a call stopped: too slow (not the add-on's fault) or failed (counts toward the rest).
enum Stop {
    Slow(String),
    Failed(String),
}

type Step<T> = std::result::Result<T, Stop>;

fn stop(e: &reqwest::Error) -> Stop {
    if e.is_timeout() {
        Stop::Slow(e.to_string())
    } else {
        Stop::Failed(e.to_string())
    }
}

fn read_stop(e: SourceError) -> Stop {
    Stop::Failed(e.to_string())
}

#[derive(Default)]
struct Failures {
    count: u32,
    /// Songs that already counted a failure since the last answer: one song asked again and again is one failure.
    songs: HashSet<String>,
}

struct Seen {
    at: i64,
    stream: Option<Stream>,
}

enum Probe {
    Dash,
    NotFlac,
    Flac(i64),
}

/// A link the add-on handed back: https, or plain http only when the add-on itself sits on the home network.
fn link_ok(base: &Url, link: &Url) -> bool {
    link.host_str().is_some_and(|h| !h.is_empty())
        && is_safe_add_on_link(
            Some(link.scheme()),
            link.host_str(),
            is_home_host(base.host_str().unwrap_or("")),
        )
}

pub struct AddOnSource {
    http: Http,
    add_on: AddOn,
    log: Log,
    /// Per call, and for the reply to start: some add-ons take 15 s.
    timeout: Duration,
    status: watch::Sender<AddOnStatus>,
    failures: StdMutex<Failures>,
    seen: StdMutex<HashMap<String, Seen>>,
    locks: StdMutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl AddOnSource {
    pub fn new(http: Http, add_on: AddOn, log: Log) -> Self {
        AddOnSource {
            http,
            add_on,
            log,
            timeout: Duration::from_secs(20),
            status: watch::channel(AddOnStatus::Unknown).0,
            failures: StdMutex::new(Failures::default()),
            seen: StdMutex::new(HashMap::new()),
            locks: StdMutex::new(HashMap::new()),
        }
    }

    /// Test hook: how long a call may take before it counts as too slow.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn status(&self) -> watch::Receiver<AddOnStatus> {
        self.status.subscribe()
    }

    /// True while it is left alone after three songs in a row failed.
    pub fn skipped(&self, now: i64) -> bool {
        matches!(*self.status.borrow(), AddOnStatus::NotAnswering { retry_at_ms } if now < retry_at_ms)
    }

    fn log(&self, s: String) {
        (self.log)(format!("{}: {s}", self.add_on.key))
    }

    fn recall(&self, id: &str, now: i64) -> Option<Option<Stream>> {
        let seen = self.seen.lock().unwrap();
        let s = seen.get(id)?;
        match &s.stream {
            Some(st) if st.expires_at.is_some_and(|e| e > now) => Some(Some(st.clone())),
            Some(_) => None,
            None => (now - s.at < NOT_FOUND_MS).then_some(None),
        }
    }

    pub async fn find(&self, song: &Song, now: i64) -> Option<Stream> {
        let id = song.id.0.as_str();
        if let Some(r) = self.recall(id, now) {
            return r;
        }
        if self.skipped(now) {
            return None;
        }
        // the same song asked by several callers at once is looked up once
        let lock = self.locks.lock().unwrap().entry(id.to_string()).or_default().clone();
        let _held = lock.lock().await;
        if let Some(r) = self.recall(id, now) {
            return r;
        }
        if self.skipped(now) {
            return None;
        }
        match self.lookup(song, now).await {
            Ok(found) => found,
            // slow is not broken: some add-ons take 15 s a call and answer the next time
            Err(Stop::Slow(e)) => {
                self.log(format!("{id} too slow ({e})"));
                None
            }
            // unreachable or answering with errors; three songs in a row and it is left alone for a while
            Err(Stop::Failed(e)) => {
                let mut f = self.failures.lock().unwrap();
                if f.songs.insert(id.to_string()) {
                    f.count += 1;
                    if f.count >= 3 {
                        *f = Failures::default();
                        self.status.send_replace(AddOnStatus::NotAnswering {
                            retry_at_ms: now + SKIP_MS,
                        });
                    }
                }
                drop(f);
                self.log(format!("{id} failed ({e})"));
                None
            }
        }
    }

    fn request(&self, url: Url) -> RequestBuilder {
        self.http
            .client()
            .get(url)
            .header("User-Agent", self.http.app_agent())
            .timeout(self.timeout)
    }

    async fn lookup(&self, song: &Song, now: i64) -> Step<Option<Stream>> {
        let id = song.id.0.as_str();
        let title = search_title(song);
        if title.is_empty() {
            return Ok(self.miss(song, now, "no title to search with"));
        }
        let Ok(base) = Url::parse(&self.add_on.base) else {
            return Ok(self.miss(song, now, "the add-on's address isn't a link"));
        };
        let artist = song.artist.strip_suffix(" - Topic").unwrap_or(&song.artist);
        let mut search = self.endpoint(&base, &["search"]);
        search.query_pairs_mut().append_pair("q", &format!("{title} {artist}"));
        let Some(found) = self.json(search).await? else {
            return Ok(self.answered(self.miss(song, now, "the search answer isn't JSON")));
        };
        let tracks = found["tracks"].as_array().cloned().unwrap_or_default();
        let hit = tracks.iter().find(|t| {
            let artists: Vec<String> = match t["artists"].as_array() {
                Some(a) => a.iter().map(|x| x.as_str().unwrap_or_default().to_string()).collect(),
                None => vec![t["artist"].as_str().unwrap_or_default().to_string()],
            };
            !t["id"].as_str().unwrap_or_default().is_empty()
                && is_same_recording(
                    song,
                    t["title"].as_str().unwrap_or_default(),
                    &artists,
                    t["album"].as_str().unwrap_or_default(),
                    t["duration"].as_f64().unwrap_or(0.0) as i64,
                )
        });
        let Some(hit) = hit else {
            let why = format!("no match among {} results", tracks.len());
            return Ok(self.answered(self.miss(song, now, &why)));
        };
        let mut stream_url = self.endpoint(&base, &["stream", hit["id"].as_str().unwrap_or_default()]);
        stream_url.query_pairs_mut().append_pair("quality", "LOSSLESS");
        let Some(stream) = self.json(stream_url).await? else {
            return Ok(self.answered(self.miss(song, now, "the stream answer isn't JSON")));
        };
        if stream["encrypted"].as_bool() == Some(true) {
            return Ok(self.answered(self.miss(song, now, "the stream is encrypted")));
        }
        let url = stream["url"]
            .as_str()
            .filter(|u| !u.is_empty())
            .and_then(|u| base.join(u).ok());
        let Some(url) = url else {
            return Ok(self.answered(self.miss(song, now, "no stream link")));
        };
        if !link_ok(&base, &url) {
            let why = "the stream link isn't https, or points at the home network";
            return Ok(self.answered(self.miss(song, now, why)));
        }
        // the first bytes say whether it really is FLAC; the range's total gives the bitrate for the label.
        // An HLS playlist, a lossy file or a server that ignores Range is no match; a DASH playlist is read below
        let probe = if stream["format"].as_str() == Some("dash") || stream["manifest"].as_str() == Some("dash") {
            Probe::Dash
        } else {
            self.probe(url.clone()).await?
        };
        let found = match probe {
            Probe::Dash => return self.dash(song, now, url).await.map(|s| self.answered(s)),
            Probe::NotFlac => return Ok(self.answered(self.miss(song, now, "the copy isn't FLAC"))),
            Probe::Flac(total) => total,
        };
        let sec = hit["duration"].as_f64().unwrap_or(0.0);
        let kbps = if found > 0 && sec > 0.0 {
            (found as f64 * 8.0 / (sec * 1000.0)) as u32
        } else {
            0
        };
        let stream = Stream {
            url: url.to_string(),
            mime: "audio/flac".into(),
            bitrate: (kbps > 0).then_some(kbps),
            sample_rate: None,
            headers: vec![("User-Agent".into(), self.http.app_agent())],
            origin: self.add_on.origin(),
            expires_at: Some(now + LINK_LIFE_MS),
        };
        self.remember(id, now, Some(stream.clone()));
        Ok(self.answered(Some(stream)))
    }

    fn endpoint(&self, base: &Url, segments: &[&str]) -> Url {
        let mut u = base.clone();
        if let Ok(mut s) = u.path_segments_mut() {
            s.pop_if_empty().extend(segments);
        }
        u
    }

    /// The first four bytes of the file: FLAC, a DASH playlist, or something else.
    async fn probe(&self, url: Url) -> Step<Probe> {
        let mut r = self
            .request(url)
            .header("Range", "bytes=0-3")
            .send()
            .await
            .map_err(|e| stop(&e))?;
        let code = r.status().as_u16();
        if code >= 500 {
            return Err(Stop::Failed(format!("HTTP {code}")));
        }
        let mut head = Vec::new();
        while head.len() < 4 {
            match r.chunk().await.map_err(|e| stop(&e))? {
                Some(c) => head.extend_from_slice(&c),
                None => break,
            }
        }
        head.truncate(4);
        Ok(if r.status().is_success() && (head == b"<?xm" || head == b"<MPD") {
            Probe::Dash
        } else if code != 206 || head != b"fLaC" {
            Probe::NotFlac
        } else {
            let total = r
                .headers()
                .get("Content-Range")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.rsplit_once('/'))
                .and_then(|(_, t)| t.trim().parse().ok())
                .unwrap_or(0);
            Probe::Flac(total)
        })
    }

    /// The DASH playlist at `url`, when its track is FLAC; the bitrate is the playlist's own.
    async fn dash(&self, song: &Song, now: i64, url: Url) -> Step<Option<Stream>> {
        let r = self.request(url.clone()).send().await.map_err(|e| stop(&e))?;
        let code = r.status().as_u16();
        if code >= 500 {
            return Err(Stop::Failed(format!("HTTP {code}")));
        }
        let track = if r.status().is_success() {
            match Http::text_capped(r, MAX_PLAYLIST_BYTES).await {
                Ok(t) => parse_dash(&t, url.as_str()),
                Err(SourceError::Parse(_)) => None,
                Err(e) => return Err(read_stop(e)),
            }
        } else {
            None
        };
        let Some(track) = track else {
            return Ok(self.miss(song, now, "a DASH playlist this can't read"));
        };
        if !track.is_flac() {
            let codec = if track.codecs.is_empty() {
                "of no codec said"
            } else {
                &track.codecs
            };
            return Ok(self.miss(song, now, &format!("the DASH copy is {codec}, not FLAC")));
        }
        let stream = Stream {
            url: url.to_string(),
            mime: DASH_MIME.into(),
            bitrate: Some((track.bandwidth / 1000) as u32),
            sample_rate: None,
            headers: vec![("User-Agent".into(), self.http.app_agent())],
            origin: self.add_on.origin(),
            expires_at: Some(now + LINK_LIFE_MS),
        };
        self.remember(&song.id.0, now, Some(stream.clone()));
        Ok(Some(stream))
    }

    /// None for an answer that isn't a JSON object (an error page, a Wi-Fi login page); a 5xx is a failure.
    async fn json(&self, url: Url) -> Step<Option<Value>> {
        let r = self.request(url).send().await.map_err(|e| stop(&e))?;
        let code = r.status().as_u16();
        if code >= 500 {
            return Err(Stop::Failed(format!("HTTP {code}")));
        }
        if !r.status().is_success() {
            return Ok(None);
        }
        match Http::text_capped(r, MAX_JSON_BYTES).await {
            Ok(t) => Ok(serde_json::from_str::<Value>(&t).ok().filter(Value::is_object)),
            Err(SourceError::Parse(_)) => Ok(None),
            Err(e) => Err(read_stop(e)),
        }
    }

    fn remember(&self, id: &str, at: i64, stream: Option<Stream>) {
        self.seen.lock().unwrap().insert(id.to_string(), Seen { at, stream });
    }

    fn answered(&self, found: Option<Stream>) -> Option<Stream> {
        *self.failures.lock().unwrap() = Failures::default();
        self.status.send_replace(if found.is_some() {
            AddOnStatus::Working
        } else {
            AddOnStatus::NoMatch
        });
        found
    }

    fn miss(&self, song: &Song, now: i64, why: &str) -> Option<Stream> {
        self.remember(&song.id.0, now, None);
        self.log(format!("{} \"{}\": {why}", song.id.0, song.title));
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link_ok_for(base: &str, link: &str) -> bool {
        link_ok(&Url::parse(base).unwrap(), &Url::parse(link).unwrap())
    }

    #[test]
    fn http_link_from_internet_add_on_refused() {
        assert!(!link_ok_for("https://addon.example", "http://cdn.example/t1"));
        assert!(!link_ok_for("https://addon.example", "https://192.168.1.5/t1"));
        assert!(link_ok_for("https://addon.example", "https://cdn.example/t1"));
    }

    #[test]
    fn home_add_on_may_use_http_unit() {
        assert!(link_ok_for("http://192.168.1.5:8080", "http://192.168.1.5:8080/t1"));
    }
}
