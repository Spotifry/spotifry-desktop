//! The words used when a song or playlist is sent as text, and reading them back.
//! The no-link line stays word for word so phones read desktop messages.

use crate::{Song, SongId};
use regex::Regex;
use std::sync::LazyLock;

const NO_LINK: &str = "(a file on my phone, no link)";

static HEADER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(.+) · \d+ songs?, shared from Spotifry$").unwrap());
static ID_IN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:youtu\.be/|[?&]v=|/shorts/)([A-Za-z0-9_-]{11})").unwrap());
static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+\.\s*").unwrap());

pub fn link(s: &Song) -> String {
    format!("https://youtu.be/{}", s.id.0)
}

fn line(s: &Song) -> String {
    if s.artist.trim().is_empty() {
        s.title.clone()
    } else {
        format!("{} – {}", s.title, s.artist)
    }
}

pub fn song(s: &Song) -> String {
    format!("{}\n{}", line(s), link(s))
}

pub fn playlist(name: &str, songs: &[Song]) -> String {
    let n = songs.len();
    let mut out = format!(
        "{name} · {n} {}, shared from Spotifry\n",
        if n == 1 { "song" } else { "songs" }
    );
    // Numbered so a message WhatsApp cuts short shows how far it got; no "https://" to fit more.
    for (i, s) in songs.iter().enumerate() {
        let target = if s.id.is_local() {
            NO_LINK.to_string()
        } else {
            link(s).trim_start_matches("https://").to_string()
        };
        out.push_str(&format!("\n{}. {}\n{target}", i + 1, line(s)));
    }
    out
}

/// What a shared message holds: the playlist name if it had one, the songs, and how many were files on a phone.
#[derive(Clone, Debug, PartialEq)]
pub struct Shared {
    pub name: Option<String>,
    pub songs: Vec<Song>,
    pub phone_files: usize,
}

impl Shared {
    /// The name the import starts with: the playlist's, else the song's when it is one song.
    pub fn title(&self) -> String {
        match (&self.name, self.songs.as_slice()) {
            (Some(n), _) => n.clone(),
            (None, [one]) => one.title.clone(),
            _ => "Shared songs".into(),
        }
    }
}

pub(crate) fn shared_song(id: &str, title: &str, artist: &str) -> Song {
    Song {
        id: SongId(id.into()),
        title: title.into(),
        artist: artist.into(),
        duration_sec: 0,
        thumbnail_url: Some(format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg")),
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

/// Reads a message made by [`song`] or [`playlist`]: each link with the song name on the line above it.
/// Links with no name above them (a bare YouTube link) are skipped; None when nothing was found.
pub fn read(text: &str) -> Option<Shared> {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let name = lines.first().and_then(|l| HEADER.captures(l)).map(|c| c[1].to_string());
    let mut songs: Vec<Song> = Vec::new();
    let mut files = 0;
    for (i, l) in lines.iter().enumerate() {
        let above = i
            .checked_sub(1)
            .map(|p| lines[p])
            .filter(|a| !ID_IN.is_match(a) && *a != NO_LINK && !HEADER.is_match(a));
        if *l == NO_LINK {
            if above.is_some() {
                files += 1;
            }
            continue;
        }
        let Some(id) = ID_IN.captures(l).map(|c| c[1].to_string()) else {
            continue;
        };
        let Some(above) = above else { continue };
        if songs.iter().any(|s| s.id.0 == id) {
            continue;
        }
        let named = NUMBER.replace(above, "");
        let (title, artist) = match named.rfind(" – ") {
            Some(cut) if cut > 0 => (&named[..cut], &named[cut + " – ".len()..]),
            _ => (&*named, ""),
        };
        songs.push(shared_song(&id, title, artist));
    }
    (!songs.is_empty()).then_some(Shared {
        name,
        songs,
        phone_files: files,
    })
}

/// `name`, or "name (2)", "name (3)"… if a playlist already has it.
pub fn free_name(name: &str, taken: &[String]) -> String {
    let has = |n: &str| taken.iter().any(|t| t == n);
    if !has(name) {
        return name.into();
    }
    (2..).map(|n| format!("{name} ({n})")).find(|c| !has(c)).unwrap()
}
