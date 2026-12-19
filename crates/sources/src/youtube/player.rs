//! Player answers to a stream, and `resolve_direct` walking the client table.
//! Adapts core/src/youtube/innertube.rs (`player_with_retry`, `serves_whole_song`, `pick_stream`).

use super::{Json, PLAYER_CLIENTS, YouTube, YtClient};
use crate::{Result, SourceError, Stream};
use regex::Regex;
use serde_json::json;
use std::sync::LazyLock;
use std::time::Duration;

static EXPIRE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[?&/]expire[=/](\d+)").expect("valid regex"));

const FIVE_HOURS_MS: i64 = 5 * 3600 * 1000;

/// The best audio format of a player answer as a stream, plus its length in bytes when the answer says.
/// `Ok(None)`: nothing playable (HLS-only answers count as none). `Err(Refused)`: the answer refuses.
pub fn pick_stream(answer: &Json, client: &YtClient, low: bool, now: i64) -> Result<Option<(Stream, Option<u64>)>> {
    let status = answer.get("playabilityStatus");
    if let Some(s) = status.get("status").str().filter(|s| *s != "OK") {
        let reason = status.get("reason").str().unwrap_or("");
        return Err(SourceError::Refused(format!("{s}: {reason}")));
    }
    let data = answer.get("streamingData");
    let rate = |f: &Json| {
        f.get("averageBitrate")
            .int()
            .or_else(|| f.get("bitrate").int())
            .unwrap_or(0)
    };
    let candidates = data.get("adaptiveFormats").array().iter().filter(|f| {
        f.get("url").str().is_some()
            && f.get("mimeType")
                .str()
                .is_some_and(|m| m.starts_with("audio/mp4") || m.starts_with("audio/webm"))
    });
    let best = if low {
        candidates.min_by_key(|f| rate(f))
    } else {
        candidates.max_by_key(|f| rate(f))
    };
    let Some(f) = best else { return Ok(None) };
    let url = f.get("url").string().unwrap_or_default();
    let mime = f.get("mimeType").str().unwrap_or_default();
    let mime = mime.split(';').next().unwrap_or(mime).trim().to_string();
    let expires_at = EXPIRE
        .captures(&url)
        .and_then(|c| c[1].parse::<i64>().ok())
        .map(|s| s * 1000)
        .or_else(|| data.get("expiresInSeconds").int().map(|s| now + (s - 60) * 1000))
        .unwrap_or(now + FIVE_HOURS_MS);
    let stream = Stream {
        url,
        mime,
        bitrate: Some((rate(f) / 1000) as u32),
        sample_rate: f.get("audioSampleRate").int().and_then(|n| u32::try_from(n).ok()),
        headers: client
            .stream_headers()
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
        origin: "youtube".into(),
        expires_at: Some(expires_at),
    };
    let length = f.get("contentLength").int().and_then(|n| u64::try_from(n).ok());
    Ok(Some((stream, length)))
}

fn is_bot_check(e: &SourceError) -> bool {
    matches!(e, SourceError::Refused(m) if m.contains("not a bot") || m.contains("LOGIN_REQUIRED"))
}

pub(super) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

impl YouTube {
    /// Asks once for a visitor id when there is none; a failure is ignored.
    async fn ensure_visitor(&self) {
        if self.tube.visitor().is_none() {
            let _ = self.tube.post("visitor_id", &PLAYER_CLIENTS[0], json!({})).await;
        }
    }

    async fn player(&self, client: &YtClient, id: &str, low: bool) -> Result<Option<(Stream, Option<u64>)>> {
        let body = json!({"videoId": id, "contentCheckOk": true, "racyCheckOk": true});
        let answer = self.tube.post("player", client, body).await?;
        pick_stream(&answer, client, low, now_ms())
    }

    /// Some clients serve only the first megabyte; ask for the last byte to find out.
    pub(super) async fn serves_whole_song(&self, stream: &Stream, length: u64) -> bool {
        let last = length.saturating_sub(1);
        let mut req = self
            .tube
            .http()
            .client()
            .get(&stream.url)
            .header("Range", format!("bytes={last}-{last}"))
            .timeout(Duration::from_secs(8));
        for (k, v) in &stream.headers {
            req = req.header(k, v);
        }
        req.send().await.is_ok_and(|r| r.status().is_success())
    }

    pub async fn resolve_direct(&self, id: &str, low: bool) -> Result<Stream> {
        self.ensure_visitor().await;
        let mut last = String::from("no client answered");
        for client in PLAYER_CLIENTS {
            let mut got = self.player(client, id, low).await;
            if got.as_ref().is_err_and(is_bot_check) {
                self.tube.reset_visitor();
                self.ensure_visitor().await;
                got = self.player(client, id, low).await;
            }
            match got {
                Ok(Some((stream, length))) => {
                    if match length {
                        Some(n) => self.serves_whole_song(&stream, n).await,
                        None => true,
                    } {
                        return Ok(stream);
                    }
                    last = format!("{}: it serves only part of the song", client.name);
                }
                Ok(None) => last = format!("{}: no audio formats", client.name),
                Err(e) => last = format!("{}: {e}", client.name),
            }
        }
        Err(SourceError::NoAudio(format!("no audio for {id} ({last})")))
    }
}
