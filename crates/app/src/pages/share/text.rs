//! What is shared: the target, and the text a song's link copies.

use model::Song;

#[derive(Clone, Debug, PartialEq)]
pub struct ShareTarget {
    pub title: String,
    pub subtitle: String,
    pub songs: Vec<Song>,
    pub playlist: bool,
}

impl ShareTarget {
    pub fn song(s: &Song) -> Self {
        Self {
            title: s.title.clone(),
            subtitle: s.artist.clone(),
            songs: vec![s.clone()],
            playlist: false,
        }
    }

    pub fn playlist(name: &str, songs: Vec<Song>) -> Self {
        let n = songs.len();
        Self {
            title: name.to_owned(),
            subtitle: format!("{n} {}", if n == 1 { "song" } else { "songs" }),
            songs,
            playlist: true,
        }
    }
}

/// The text "Copy link" puts on the clipboard at once; `None` for a local song (no link) and for a
/// playlist, whose link is made online.
pub fn link_text(t: &ShareTarget) -> Option<String> {
    match t.songs.as_slice() {
        [s] if !t.playlist && !s.id.is_local() => Some(sources::share::song(s)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::song;

    #[test]
    fn song_link_text() {
        let s = song("dQw4w9WgXcQ");
        assert_eq!(link_text(&ShareTarget::song(&s)), Some(sources::share::song(&s)));
    }

    #[test]
    fn targets() {
        assert_eq!(ShareTarget::playlist("Gym", vec![song("a")]).subtitle, "1 song");
        assert_eq!(ShareTarget::playlist("Gym", vec![]).subtitle, "0 songs");
        let mut s = song("a");
        s.artist = "A".into();
        assert_eq!(ShareTarget::song(&s).subtitle, "A");
    }

    #[test]
    fn local_song_has_no_link() {
        assert!(link_text(&ShareTarget::song(&song("local:/m/a.mp3"))).is_none());
    }
}
