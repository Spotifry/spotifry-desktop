//! Reads a public YouTube or YouTube Music playlist. Its songs are YouTube songs already, so nothing has to be matched.

use super::WEB_REMIX;
use super::YouTube;
use super::links::album_kind;
use super::parse::queue_song;
use crate::{Result, Song, SourceError};
use regex::Regex;
use serde_json::json;
use std::collections::HashSet;
use std::sync::LazyLock;

pub const MIX_LIMIT: usize = 500;
const SIGN_IN: [&str; 3] = ["LL", "WL", "LM"];

/// `skipped`: entries that were deleted, private, live or too long. `capped`: a mix cut at `MIX_LIMIT`.
#[derive(Clone, Debug, PartialEq)]
pub struct YouTubePlaylist {
    pub name: String,
    pub songs: Vec<Song>,
    pub skipped: usize,
    pub capped: bool,
}

/// The playlist's YouTube address from a pasted link or a bare list id; `None` if it is neither.
pub fn youtube_playlist_url(link: &str) -> Option<String> {
    static ID: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?:(?:PL|OLAK5uy_|RD|UU|FL)[A-Za-z0-9_-]{10,}|LL|WL|LM)$").unwrap());
    static LIST: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:youtube\.com|youtu\.be)/\S*?[?&]list=([A-Za-z0-9_-]+)").unwrap());
    static VIDEO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:[?&]v=|youtu\.be/)([A-Za-z0-9_-]{11})").unwrap());
    let text = link.trim();
    let id = if ID.is_match(text) {
        text
    } else {
        LIST.captures(text)?.get(1)?.as_str()
    };
    // a mix is built around a song, so its link keeps that song
    match VIDEO.captures(text) {
        Some(v) if id.starts_with("RD") => Some(format!("https://www.youtube.com/watch?v={}&list={id}", &v[1])),
        _ => Some(format!("https://www.youtube.com/playlist?list={id}")),
    }
}

fn query_value<'a>(url: &'a str, key: &str) -> Option<&'a str> {
    let q = url.split_once('?')?.1;
    q.split('&').find_map(|p| p.strip_prefix(key)?.strip_prefix('='))
}

impl YouTube {
    /// `url` comes from `youtube_playlist_url`. Liked songs and watch later need their owner: `Refused`.
    pub async fn import_playlist(&self, url: &str) -> Result<YouTubePlaylist> {
        let id = query_value(url, "list").ok_or(SourceError::NotFound)?;
        if SIGN_IN.contains(&id) {
            return Err(SourceError::Refused("needs sign-in".into()));
        }
        if id.starts_with("RD") {
            return self.import_mix(id, query_value(url, "v")).await;
        }
        let (title, tracks, dropped, _) = self.playlist_all(id, usize::MAX, usize::MAX).await?;
        let songs: Vec<Song> = tracks.into_iter().map(|t| t.song).collect();
        Ok(finish(&title, songs, dropped, false))
    }

    /// A mix goes on for ever: its pages are read until `MIX_LIMIT` entries or a page with nothing on it.
    async fn import_mix(&self, list: &str, video: Option<&str>) -> Result<YouTubePlaylist> {
        let mut body = json!({"playlistId": list, "isAudioOnly": true});
        if let Some(v) = video {
            body["videoId"] = json!(v);
        }
        let (mut rows, mut title) = (Vec::<Option<Song>>::new(), String::new());
        let mut token: Option<String>;
        let mut first = true;
        loop {
            let root = self.tube.post("next", &WEB_REMIX, body.clone()).await?;
            let panel = if first {
                root.find_key("playlistPanelRenderer")
            } else {
                root.get("continuationContents").get("playlistPanelContinuation")
            };
            if first {
                title = panel.get("title").text().unwrap_or_default();
            }
            let items: Vec<_> = panel
                .get("contents")
                .array()
                .iter()
                .map(|c| c.get("playlistPanelVideoRenderer"))
                .filter(|r| r.exists())
                .collect();
            token = ["nextRadioContinuationData", "nextContinuationData"]
                .into_iter()
                .find_map(|k| panel.get("continuations").at(0).get(k).get("continuation").string());
            first = false;
            if items.is_empty() {
                token = None;
            }
            rows.extend(items.into_iter().map(queue_song));
            match token.clone().filter(|_| rows.len() < MIX_LIMIT) {
                Some(t) => body = json!({"continuation": t, "isAudioOnly": true}),
                None => break,
            }
        }
        let capped = rows.len() > MIX_LIMIT || (rows.len() == MIX_LIMIT && token.is_some());
        rows.truncate(MIX_LIMIT);
        let total = rows.len();
        let songs: Vec<Song> = rows.into_iter().flatten().collect();
        let skipped = total - songs.len();
        Ok(finish(&title, songs, skipped, capped))
    }
}

/// Repeats (a mix plays the same songs again and again) are dropped but not counted as skipped.
fn finish(title: &str, songs: Vec<Song>, skipped: usize, capped: bool) -> YouTubePlaylist {
    let mut seen = HashSet::new();
    let name = album_kind(title.trim()).1;
    YouTubePlaylist {
        name: if name.is_empty() {
            "YouTube playlist".into()
        } else {
            name
        },
        songs: songs.into_iter().filter(|s| seen.insert(s.id.clone())).collect(),
        skipped,
        capped,
    }
}
