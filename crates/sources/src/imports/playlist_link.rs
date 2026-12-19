//! Short playlist links: a playlist is stored on the share server and sent as one link with a 7-character code.

use super::share::{Shared, shared_song};
use crate::http::net_error;
use crate::youtube::links::is_youtube_id;
use crate::{Http, Result, Song, SourceError};
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

pub const BASE: &str = "https://spotifry.alnyz-co.workers.dev";

// Limits of the share server.
const MAX_SONGS: usize = 2000;
const MAX_NAME: usize = 100;
const MAX_TEXT: usize = 200;
const MAX_ANSWER: u64 = 4_000_000;

static IN_TEXT: LazyLock<Regex> = LazyLock::new(|| {
    let host = regex::escape(BASE.trim_start_matches("https://"));
    Regex::new(&format!("(?:https?://)?{host}/([0-9a-zA-Z]{{7}})")).unwrap()
});
static VALID_CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9a-zA-Z]{7}$").unwrap());

/// `left` is how many songs were left out of the link (phone files and anything past the limit).
#[derive(Clone, Debug, PartialEq)]
pub struct Made {
    pub link: String,
    pub left: usize,
}

/// The code in a link, bare or inside a message. A longer run of letters after it is not a code.
pub fn code_in(text: &str) -> Option<String> {
    IN_TEXT.captures_iter(text).find_map(|c| {
        let m = c.get(1)?;
        let next = text[m.end()..].chars().next();
        (!next.is_some_and(|n| n.is_ascii_alphanumeric())).then(|| m.as_str().to_string())
    })
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

pub async fn make(http: &Http, base: &str, name: &str, songs: &[Song]) -> Result<Made> {
    let all: Vec<&Song> = songs.iter().filter(|s| !s.id.is_local()).collect();
    if all.is_empty() {
        return Err(SourceError::Parse("None of these songs have a link.".into()));
    }
    let linkable = &all[..all.len().min(MAX_SONGS)];
    let left = songs.len() - linkable.len();
    let name = cut(cut(name.trim(), MAX_NAME).trim(), MAX_NAME);
    let body = json!({
        "name": if name.is_empty() { "Playlist" } else { &name },
        "songs": linkable.iter().map(|s| json!({
            "id": s.id.0, "title": cut(&s.title, MAX_TEXT), "artist": cut(&s.artist, MAX_TEXT),
        })).collect::<Vec<_>>(),
    });
    let host = "the share server";
    let resp = http
        .client()
        .post(format!("{base}/api/lists"))
        .header("User-Agent", http.app_agent())
        .json(&body)
        .send()
        .await
        .map_err(|e| net_error(&e, host))?;
    if !resp.status().is_success() {
        return Err(SourceError::Network(format!(
            "The share server answered {}.",
            resp.status().as_u16()
        )));
    }
    // Anything but a well-formed answer (e.g. a Wi-Fi login page) reads as a server failure.
    let unexpected = || SourceError::Network("The share server sent an unexpected answer.".into());
    let text = Http::text_capped(resp, MAX_ANSWER).await.map_err(|_| unexpected())?;
    let code = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v["code"].as_str().map(str::to_string))
        .filter(|c| VALID_CODE.is_match(c))
        .ok_or_else(unexpected)?;
    Ok(Made {
        link: format!("{base}/{code}"),
        left,
    })
}

/// Any failure (network, bad body, a bad id) reads as "no such playlist".
pub async fn open(http: &Http, base: &str, code: &str) -> Option<Shared> {
    let resp = http
        .client()
        .get(format!("{base}/api/lists/{code}"))
        .header("User-Agent", http.app_agent())
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let json: Value = serde_json::from_str(&Http::text_capped(resp, MAX_ANSWER).await.ok()?).ok()?;
    // Checked again, as the server does: an id like `local:/…` or `../x` would read or write files here.
    let songs = json["songs"]
        .as_array()?
        .iter()
        .take(MAX_SONGS)
        .map(|s| {
            let id = s["id"].as_str().filter(|i| is_youtube_id(i))?;
            Some(shared_song(
                id,
                &cut(s["title"].as_str()?, MAX_TEXT),
                &cut(s["artist"].as_str()?, MAX_TEXT),
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Shared {
        name: Some(cut(json["name"].as_str()?, MAX_NAME)),
        songs,
        phone_files: 0,
    })
}

pub fn message(name: &str, count: usize, made: &Made) -> String {
    let mut out = format!(
        "{name} · {count} {}\n{}",
        if count == 1 { "song" } else { "songs" },
        made.link
    );
    match made.left {
        0 => {}
        1 => out.push_str("\n1 song on your phone isn't in the link."),
        n => out.push_str(&format!("\n{n} songs on your phone aren't in the link.")),
    }
    out
}

pub fn is_playlist_link(text: &str) -> bool {
    code_in(text).is_some()
}
