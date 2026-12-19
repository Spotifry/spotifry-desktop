//! Media controls shared parts: what to call the playback state, track ids and cover addresses.

use crate::NowPlaying;
use model::Song;

#[cfg(target_os = "linux")]
pub use crate::media_linux::MediaControls;
#[cfg(any(windows, target_os = "macos"))]
pub use crate::media_souvlaki::MediaControls;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Playback {
    Stopped,
    Playing,
    Paused,
}

pub fn playback_of(n: &NowPlaying) -> Playback {
    match (&n.song, n.wants_play) {
        (None, _) => Playback::Stopped,
        (Some(_), true) => Playback::Playing,
        (Some(_), false) => Playback::Paused,
    }
}

/// D-Bus object path for a song: every char outside `[A-Za-z0-9_]` becomes `_`.
pub fn track_path(id: &str) -> String {
    let tail: String = id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
        .collect();
    format!("/org/spotifry/track/{tail}")
}

/// The cover address a media widget can load: the web thumbnail as is, else the cached file.
pub fn art_url(song: &Song) -> Option<String> {
    match (&song.thumbnail_url, &song.thumb_path) {
        (Some(u), _) if u.starts_with("http://") || u.starts_with("https://") => Some(u.clone()),
        (_, Some(p)) => Some(format!("file://{}", p.display())),
        _ => None,
    }
}
