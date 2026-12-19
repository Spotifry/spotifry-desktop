//! Lyrics types and the readers for each site's format; the providers and the service land with their own tasks.

mod formats;
mod matching;
mod providers;
mod service;
mod shift;

pub use formats::*;
pub use matching::*;
pub use providers::*;
pub use service::*;
pub use shift::*;

pub const LRCLIB: &str = "LRCLIB";
pub const BETTER_LYRICS: &str = "BetterLyrics";
pub const LRC_RED: &str = "lrc.red";
pub const UNISON: &str = "Unison";
pub const PORTATO: &str = "QQ Music";
pub const SIMPMUSIC: &str = "SimpMusic";
pub const NETEASE: &str = "NetEase";
pub const DEEZER: &str = "Deezer";
pub const KUGOU: &str = "KuGou";
pub const LASTWAVE: &str = "Lastwave";
pub const YOUTUBE_MUSIC: &str = "YouTube Music";

/// Every source in the order asked until the listener moves them: word by word first. The first timed answer in the
/// order wins. LRCLIB stays last and is asked only when the rest have no timed lyrics.
pub const LYRICS_SOURCES: [&str; 11] = [
    BETTER_LYRICS,
    LRC_RED,
    PORTATO,
    LASTWAVE,
    YOUTUBE_MUSIC,
    UNISON,
    SIMPMUSIC,
    NETEASE,
    DEEZER,
    KUGOU,
    LRCLIB,
];

/// The listener's saved order made whole: known names as saved, then any missing ones in the default order, LRCLIB last.
pub fn lyrics_order(saved: &[String]) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = saved
        .iter()
        .filter_map(|n| LYRICS_SOURCES.into_iter().find(|s| s == n && *s != LRCLIB))
        .collect();
    out.dedup();
    for s in LYRICS_SOURCES {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// One word as it is sung; `text` keeps the space after it, if any, so the words join back into the line.
#[derive(Clone, Debug, PartialEq)]
pub struct LyricWord {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
}

/// A line and when it starts; `words` has each word's timing when the lyrics site knows it, else empty.
#[derive(Clone, Debug, PartialEq)]
pub struct LyricLine {
    pub at_ms: i64,
    pub text: String,
    pub words: Vec<LyricWord>,
}

impl LyricLine {
    pub fn line(at_ms: i64, text: impl Into<String>) -> Self {
        LyricLine {
            at_ms,
            text: text.into(),
            words: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Lyrics {
    /// Lines with the time each is sung, so the one being sung can be shown.
    Timed {
        lines: Vec<LyricLine>,
        from: String,
    },
    Plain(Vec<String>),
}

/// How a source's lyrics are timed, for grouping them in the lyrics source sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LyricsKind {
    Word,
    Line,
    Plain,
}

impl Lyrics {
    pub fn kind(&self) -> LyricsKind {
        match self {
            Lyrics::Timed { lines, .. } if lines.iter().any(|l| !l.words.is_empty()) => LyricsKind::Word,
            Lyrics::Timed { .. } => LyricsKind::Line,
            Lyrics::Plain(_) => LyricsKind::Plain,
        }
    }

    /// The words only, for a version whose timing would not line up.
    pub fn untimed(self) -> Lyrics {
        match self {
            Lyrics::Timed { lines, .. } => Lyrics::Plain(lines.into_iter().map(|l| l.text).collect()),
            plain => plain,
        }
    }

    /// The same lyrics with web codes decoded, whichever site they came from.
    pub fn cleaned(self) -> Lyrics {
        use crate::text::decode_entities as d;
        match self {
            Lyrics::Plain(lines) => Lyrics::Plain(lines.iter().map(|l| d(l)).collect()),
            Lyrics::Timed { lines, from } => Lyrics::Timed {
                from,
                lines: lines
                    .into_iter()
                    .map(|l| LyricLine {
                        at_ms: l.at_ms,
                        text: d(&l.text),
                        words: l
                            .words
                            .into_iter()
                            .map(|w| LyricWord {
                                start_ms: w.start_ms,
                                end_ms: w.end_ms,
                                text: d(&w.text),
                            })
                            .collect(),
                    })
                    .collect(),
            },
        }
    }
}

/// The line being sung at `position_ms`: the last one that has started. -1 before the first.
pub fn index_at(lines: &[LyricLine], position_ms: i64) -> isize {
    lines
        .iter()
        .rposition(|l| l.at_ms <= position_ms)
        .map_or(-1, |i| i as isize)
}
