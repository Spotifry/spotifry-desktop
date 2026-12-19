//! Smart trims from SponsorBlock: a public list where viewers mark the parts of videos that are not music.

use crate::{Http, Result, SourceError};
use model::{Song, Trim};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const SPONSORBLOCK: &str = "https://sponsor.ajay.app";
const CATEGORY: &str = "music_offtopic";
/// Times on the list are a little loose, and a song's length is in whole seconds.
const SLACK_MS: i64 = 2_000;
/// Shorter than this and a stray tap could make a song all but vanish.
const MIN_KEPT_MS: i64 = 10_000;
const MAX_BYTES: u64 = 2_000_000;

/// A part of a video marked as not music, in ms; `video_ms` is the video's length when it was marked, 0 if unknown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub start_ms: i64,
    pub end_ms: i64,
    pub video_ms: i64,
}

/// What the list said about a song: a trim, or nothing worth skipping.
#[derive(Clone, Debug, PartialEq)]
pub enum SmartAnswer {
    Trim(Trim),
    Nothing,
}

/// The trim that skips talking at the start and end of a song `length_ms` long, or None when there is nothing
/// worth skipping. Only parts touching the start or the end count, and at least 10 s must be left.
// shortcut: parts in the middle are ignored, as a trim has one start and one end
pub fn smart_trim_of(segments: &[Segment], length_ms: i64) -> Option<Trim> {
    if length_ms <= 0 {
        return None;
    }
    // marked on another cut of the video: its times would be off for this one
    let fit = || {
        segments
            .iter()
            .filter(|s| s.video_ms <= 0 || (s.video_ms - length_ms).abs() <= SLACK_MS)
    };
    let start = fit()
        .filter(|s| s.start_ms <= SLACK_MS)
        .map(|s| s.end_ms)
        .max()
        .unwrap_or(0);
    let end = fit()
        .filter(|s| s.end_ms >= length_ms - SLACK_MS)
        .map(|s| s.start_ms)
        .min()
        .filter(|&e| e < length_ms - SLACK_MS);
    if start <= 0 && end.is_none() {
        return None;
    }
    if end.unwrap_or(length_ms) - start < MIN_KEPT_MS {
        return None;
    }
    Some(Trim {
        start_ms: u32::try_from(start.max(0)).ok()?,
        end_ms: match end {
            Some(e) => Some(u32::try_from(e).ok()?),
            None => None,
        },
    })
}

/// The "non-music" parts of `video_id` in the list's answer, which may hold other videos with the same hash start.
pub fn parse_segments(json: &str, video_id: &str) -> Result<Vec<Segment>> {
    let all: Value = serde_json::from_str(json).map_err(|e| SourceError::Parse(e.to_string()))?;
    let all = all.as_array().ok_or_else(|| SourceError::Parse("not a list".into()))?;
    let Some(list) = all
        .iter()
        .find(|v| v["videoID"].as_str() == Some(video_id))
        .and_then(|v| v["segments"].as_array())
    else {
        return Ok(vec![]);
    };
    let ms = |v: &Value| (v.as_f64().unwrap_or(0.0) * 1000.0) as i64;
    Ok(list
        .iter()
        .filter(|o| o["category"].as_str() == Some(CATEGORY))
        .filter(|o| o["actionType"].as_str().unwrap_or("skip") == "skip")
        .filter_map(|o| {
            let at = o["segment"].as_array()?;
            Some(Segment {
                start_ms: ms(at.first()?),
                end_ms: ms(at.get(1)?),
                video_ms: ms(&o["videoDuration"]),
            })
        })
        .collect())
}

/// Asks the list about `song` at `base`. None: not asked (local or no length) or failed, so ask again next play.
pub async fn look_up_smart_trim(http: &Http, base: &str, song: &Song) -> Option<SmartAnswer> {
    if song.id.is_local() || song.duration_sec == 0 {
        return None;
    }
    // only the start of the id's hash goes out, so the list can't tell which song is playing
    let hash: String = Sha256::digest(song.id.0.as_bytes())
        .iter()
        .take(2)
        .map(|b| format!("{b:02x}"))
        .collect();
    let url = format!("{}/api/skipSegments/{hash}", base.trim_end_matches('/'));
    let resp = http
        .client()
        .get(url)
        .query(&[("categories", format!("[\"{CATEGORY}\"]"))])
        .header("User-Agent", "Spotifry (personal music player)")
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .ok()?;
    let status = resp.status();
    if status.as_u16() == 404 {
        return Some(SmartAnswer::Nothing); // nothing marked for any video with this hash start
    }
    if !status.is_success() {
        return None;
    }
    let body = Http::text_capped(resp, MAX_BYTES).await.ok()?;
    let segments = parse_segments(&body, &song.id.0).ok()?;
    Some(match smart_trim_of(&segments, i64::from(song.duration_sec) * 1000) {
        Some(t) => SmartAnswer::Trim(t),
        None => SmartAnswer::Nothing,
    })
}
