//! What Library's Songs view lists for each filter (pure; the page does the drawing).

use crate::{RestoreOp, RestoreView};
use model::{Song, SongId};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SavedFilter {
    #[default]
    All,
    Saved,
    OnComputer,
    Lately,
    NotCopied,
}

impl SavedFilter {
    pub const EVERY: [SavedFilter; 5] = [Self::All, Self::Saved, Self::OnComputer, Self::Lately, Self::NotCopied];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Saved => "Saved",
            Self::OnComputer => "On this computer",
            Self::Lately => "Played lately",
            Self::NotCopied => "Not copied",
        }
    }
}

/// The name a list played from this filter shows.
pub fn queue_name(f: SavedFilter) -> &'static str {
    match f {
        SavedFilter::All => "Your music",
        SavedFilter::Saved => "Saved",
        SavedFilter::OnComputer => "On this computer",
        SavedFilter::Lately => "Played lately",
        SavedFilter::NotCopied => "Not copied yet",
    }
}

/// "Artist - Title", the name a copy in the Music folder has before its extension.
pub fn export_stem(title: &str, artist: &str) -> String {
    let by = artist.strip_suffix(" - Topic").unwrap_or(artist).trim();
    let whole = if by.is_empty() {
        title.to_string()
    } else {
        format!("{by} - {title}")
    };
    let clean: String = whole
        .chars()
        .map(|c| {
            if "\\/:*?\"<>|".contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    clean.trim().to_string()
}

fn single<I: Iterator<Item = char>>(mut it: I, same: char) -> char {
    match (it.next(), it.next()) {
        (Some(c), None) => c,
        _ => same,
    }
}

/// Case folded one letter at a time, so i and I, or the two Greek sigmas, count as the same.
fn fold(s: &str) -> String {
    s.trim()
        .chars()
        .map(|c| {
            let up = single(c.to_uppercase(), c);
            single(up.to_lowercase(), up)
        })
        .collect()
}

fn name_key(s: &Song) -> String {
    format!("{}\0{}", fold(&s.title), fold(&s.artist))
}

fn stem_of(s: &Song) -> Option<String> {
    let p = s.id.local_path()?;
    Some(p.file_stem()?.to_string_lossy().into_owned())
}

/// `copied`: whether each saved song has a copy in the Music folder; `None` while that is being looked at.
/// `None` back means "wait": only Not copied needs the answer.
pub fn filter_saved(
    f: SavedFilter,
    saved: &[Song],
    folder: &[Song],
    recent: &[Song],
    copied: Option<&HashMap<SongId, bool>>,
) -> Option<Vec<Song>> {
    Some(match f {
        SavedFilter::Saved => saved.to_vec(),
        SavedFilter::OnComputer => folder.to_vec(),
        SavedFilter::NotCopied => {
            let copied = copied?;
            saved
                .iter()
                .filter(|s| copied.get(&s.id) == Some(&false))
                .cloned()
                .collect()
        }
        SavedFilter::All => {
            let mut lengths: HashMap<String, Vec<u32>> = HashMap::new();
            let mut stems: HashMap<String, Vec<u32>> = HashMap::new();
            for s in saved {
                lengths.entry(name_key(s)).or_default().push(s.duration_sec);
                stems
                    .entry(fold(&export_stem(&s.title, &s.artist)))
                    .or_default()
                    .push(s.duration_sec);
            }
            let near = |l: Option<&Vec<u32>>, sec: u32| l.is_some_and(|l| l.iter().any(|d| d.abs_diff(sec) <= 3));
            let mut seen = HashSet::new();
            saved
                .iter()
                .chain(folder.iter().filter(|p| {
                    let copy = near(lengths.get(&name_key(p)), p.duration_sec)
                        || near(stems.get(&fold(&p.title)), p.duration_sec)
                        || stem_of(p).is_some_and(|st| near(stems.get(&fold(&st)), p.duration_sec));
                    !copy
                }))
                .filter(|s| seen.insert(s.id.clone()))
                .cloned()
                .collect()
        }
        SavedFilter::Lately => {
            let known: HashMap<&SongId, &Song> = folder.iter().chain(saved).map(|s| (&s.id, s)).collect();
            recent
                .iter()
                .filter_map(|r| known.get(&r.id).map(|s| (*s).clone()))
                .collect()
        }
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct RestoreButton {
    pub label: String,
    pub primary: bool,
    pub op: RestoreOp,
}

fn songs(n: u32) -> String {
    format!("{n} {}", if n == 1 { "song" } else { "songs" })
}

/// The card above the list after a backup was restored or a sync brought saved songs: title, line and buttons; `None` when nothing waits.
pub fn restore_card(v: &RestoreView) -> Option<(String, String, Vec<RestoreButton>)> {
    use store::RestoreStatus as S;
    let n = v.ids.len() as u32;
    if n == 0 {
        return None;
    }
    let btn = |label: &str, primary, op| RestoreButton {
        label: label.into(),
        primary,
        op,
    };
    let (title, line) = match v.status.unwrap_or(S::Idle) {
        S::Running => {
            return Some((
                "Downloading your saved songs".into(),
                format!("{n} left. You can keep listening."),
                vec![btn("Stop", false, RestoreOp::Stop)],
            ));
        }
        S::NeedsWifi => (
            format!("{n} waiting for Wi-Fi"),
            "Connect to Wi-Fi, then try again.".to_string(),
        ),
        S::Failed(c) => (
            format!("{} didn't download", songs(c)),
            "Check your connection, then try again.".to_string(),
        ),
        S::Idle => (
            format!("{} {} waiting to download", songs(n), if n == 1 { "is" } else { "are" }),
            if n == 1 {
                "Its music file isn't on this computer. Download it to play without internet."
            } else {
                "Their music files aren't on this computer. Download them to play without internet."
            }
            .to_string(),
        ),
    };
    Some((
        title,
        line,
        vec![
            btn("Forget them", false, RestoreOp::Forget),
            btn(&format!("Download {}", songs(n)), true, RestoreOp::Run),
        ],
    ))
}

/// The path with `~` for the home folder.
pub fn with_tilde(path: &std::path::Path, home: Option<&std::path::Path>) -> String {
    match home.and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}
