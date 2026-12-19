//! Page urls, video ids, album kinds and cover sizes. The url forms are what `picked_artists` in settings.json stores.

use regex::Regex;
use std::sync::LazyLock;

/// A YouTube video id: the only song id a share link carries.
pub fn is_youtube_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub fn artist_url(channel_id: &str) -> String {
    format!("https://www.youtube.com/channel/{channel_id}")
}

pub fn playlist_url(list_id: &str) -> String {
    format!("https://www.youtube.com/playlist?list={list_id}")
}

/// "UC…" is an artist channel; "VL<id>" a playlist page; anything else is taken as a playlist id.
pub fn browse_to_url(browse_id: &str) -> String {
    if browse_id.starts_with("UC") {
        artist_url(browse_id)
    } else {
        playlist_url(browse_id.strip_prefix("VL").unwrap_or(browse_id))
    }
}

/// The reverse of `browse_to_url`; `None` for a url that is neither a channel nor a playlist.
pub fn url_to_browse(url: &str) -> Option<String> {
    if let Some(id) = url.split("/channel/").nth(1) {
        return Some(id.split(['?', '/']).next().unwrap_or(id).to_string());
    }
    let list = url.split_once("list=")?.1.split('&').next()?;
    (!list.is_empty()).then(|| format!("VL{list}"))
}

/// YouTube names an album page "Album – Kid A" (or Single, EP): the kind and the bare name.
pub fn album_kind(title: &str) -> (String, String) {
    static KIND: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(Album|Single|EP) – (.+)$").unwrap());
    match KIND.captures(title) {
        Some(c) => (c[1].to_string(), c[2].to_string()),
        None => ("Album".into(), title.into()),
    }
}

/// A cover at the size it is shown, without black bars: video covers go to the 16:9 frames, music covers take the size
/// in the url (160 px rows, 544 px big). Other urls pass through.
pub fn art_at(url: &str, large: bool) -> String {
    static VIDEO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^https://i\.ytimg\.com/vi/([^/]+)/").unwrap());
    static SIZE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"=w\d+-h\d+").unwrap());
    if let Some(c) = VIDEO.captures(url) {
        return format!(
            "https://i.ytimg.com/vi/{}/{}.jpg",
            &c[1],
            if large { "hq720" } else { "mqdefault" }
        );
    }
    SIZE.replace_all(url, if large { "=w544-h544" } else { "=w160-h160" })
        .into_owned()
}
