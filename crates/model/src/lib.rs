//! Shared types used by every crate.

mod add_on;
mod radio;

pub use add_on::{add_on_base, is_home_host, parse_http};
pub use radio::station_basics;

use rand::seq::SliceRandom;
use rand::{Rng, RngExt};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::PathBuf;

/// A YouTube id, `local:<path>`, or a lossless source's id, as stored today.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SongId(pub String);

impl SongId {
    pub fn is_local(&self) -> bool {
        self.0.starts_with("local:")
    }

    pub fn local_path(&self) -> Option<PathBuf> {
        self.0.strip_prefix("local:").map(PathBuf::from)
    }

    pub fn youtube_url(&self) -> Option<String> {
        let ok = self.0.len() == 11
            && self
                .0
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        ok.then(|| format!("https://music.youtube.com/watch?v={}", self.0))
    }
}

/// One row of the `songs` table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Song {
    pub id: SongId,
    pub title: String,
    pub artist: String,
    pub duration_sec: u32,
    pub thumbnail_url: Option<String>,
    pub saved_at: Option<i64>,
    pub file_path: Option<PathBuf>,
    pub thumb_path: Option<PathBuf>,
    /// From sources only, never stored in music.db.
    #[serde(default)]
    pub album: Option<String>,
}

impl Song {
    pub fn display_duration(&self) -> String {
        let s = self.duration_sec;
        if s >= 3600 {
            format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
        } else {
            format!("{}:{:02}", s / 60, s % 60)
        }
    }
}

/// An entry of `last_queue.json`. `stream_url` is for radio only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueueSong {
    pub song: Song,
    pub stream_url: Option<String>,
    pub suggested: bool,
}

impl From<Song> for QueueSong {
    fn from(song: Song) -> Self {
        Self {
            song,
            stream_url: None,
            suggested: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PlaylistId(pub i64);

/// One row of the `playlists` table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Playlist {
    pub id: PlaylistId,
    pub name: String,
    pub created_at: i64,
    pub cover: Option<String>,
    pub name_style: Option<String>,
    pub name_logo: Option<String>,
    pub logo_tint: bool,
    pub name_show: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Quality {
    Low,
    High,
    Lossless,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stream {
    pub url: String,
    pub mime: String,
    /// kbps
    pub bitrate: Option<u32>,
    pub sample_rate: Option<u32>,
    pub headers: Vec<(String, String)>,
    pub origin: String,
    pub expires_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Trim {
    pub start_ms: u32,
    pub end_ms: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RepeatMode {
    Off,
    All,
    One,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerState {
    /// Mirror of `queue[index]` kept in step by the player; read `current()` instead.
    pub song: Option<Song>,
    pub playing: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub buffering: bool,
    pub volume: f32,
    pub repeat: RepeatMode,
    pub shuffle: bool,
    pub queue: Vec<Song>,
    pub index: usize,
    pub error: Option<String>,
}

impl Default for PlayerState {
    fn default() -> Self {
        Self {
            song: None,
            playing: false,
            position_ms: 0,
            duration_ms: 0,
            buffering: false,
            volume: 1.0,
            repeat: RepeatMode::Off,
            shuffle: false,
            queue: Vec::new(),
            index: 0,
            error: None,
        }
    }
}

impl PlayerState {
    pub fn current(&self) -> Option<&Song> {
        self.queue.get(self.index)
    }

    pub fn has_next(&self) -> bool {
        self.index + 1 < self.queue.len() || (self.repeat == RepeatMode::All && !self.queue.is_empty())
    }

    pub fn has_previous(&self) -> bool {
        self.index > 0 || (self.repeat == RepeatMode::All && !self.queue.is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AddOn {
    pub key: String,
    pub base: String,
    pub name: String,
    pub version: String,
    pub on: bool,
    pub wifi_only: bool,
}

impl AddOn {
    pub fn origin(&self) -> String {
        format!("addon-{}", self.key)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RadioStation {
    pub uuid: String,
    pub name: String,
    pub url: String,
    pub logo: Option<String>,
    pub country: String,
    pub tags: String,
    pub codec: String,
    pub bitrate: u32,
}

/// "Juno Reyes - Topic" and "juno reyes" are the same artist.
pub fn artist_key(artist: &str) -> String {
    let l = artist.to_lowercase();
    l.strip_suffix(" - topic").unwrap_or(&l).trim().to_string()
}

/// Random, but feels more random: songs by one artist are spread as far apart as the list allows (never back to back
/// when that can be avoided), and songs heard in the last day only come in the second half, still mixed in. That second
/// rule is skipped when more than half the list was heard today.
pub fn spread_shuffle<T: Clone>(
    items: &[T],
    artist_of: impl Fn(&T) -> String,
    is_recent: impl Fn(&T) -> bool,
    rng: &mut impl Rng,
) -> Vec<T> {
    let n = items.len();
    if n < 2 {
        return items.to_vec();
    }
    let recent: Vec<bool> = items.iter().map(&is_recent).collect();
    let recent_count = recent.iter().filter(|r| **r).count();
    let hold_back = (1..=n / 2).contains(&recent_count);

    // Each artist's songs sit evenly over 0..1 from a random start, with a little wiggle.
    // Groups keep first-seen order (the Kotlin groupBy is a LinkedHashMap).
    let mut order: Vec<(String, Vec<usize>)> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let k = artist_key(&artist_of(item));
        match order.iter_mut().find(|(key, _)| *key == k) {
            Some((_, g)) => g.push(i),
            None => order.push((k, vec![i])),
        }
    }
    let mut score = vec![0.0f64; n];
    let mut groups: Vec<VecDeque<usize>> = order
        .into_iter()
        .map(|(_, mut group)| {
            let k = group.len() as f64;
            let start = rng.random::<f64>() / k;
            group.shuffle(rng);
            for (i, &idx) in group.iter().enumerate() {
                let v = start + i as f64 / k + (rng.random::<f64>() - 0.5) * 0.2 / k;
                // heard today: moved into the second half of the scale
                score[idx] = if hold_back && recent[idx] { 0.5 + v / 2.0 } else { v };
            }
            // within one artist the songs not heard today go first, so the first half never runs out of them
            group.sort_by(|&a, &b| {
                (hold_back && recent[a])
                    .cmp(&(hold_back && recent[b]))
                    .then(score[a].total_cmp(&score[b]))
            });
            group.into()
        })
        .collect();

    let mut out = Vec::with_capacity(n);
    let mut last: Option<usize> = None;
    for step in 0..n {
        let left = n - step - 1;
        let open = !hold_back || step >= n / 2;
        // the two biggest artists left, to tell in one step whether a pick still lets the rest avoid back to back
        let (mut top, mut second): (Option<usize>, Option<usize>) = (None, None);
        for g in 0..groups.len() {
            if top.is_none_or(|t| groups[g].len() > groups[t].len()) {
                second = top;
                top = Some(g);
            } else if second.is_none_or(|s| groups[g].len() > groups[s].len()) {
                second = Some(g);
            }
        }
        let feasible = |g: usize| {
            let other = if Some(g) == top { second } else { top };
            groups[g].len() - 1 <= left / 2 && other.is_none_or(|o| groups[o].len() <= left.div_ceil(2))
        };
        // best = lowest score, from the strictest rule that anything meets
        let mut best: [Option<usize>; 4] = [None; 4];
        for (g, group) in groups.iter().enumerate() {
            let Some(&head) = group.front() else { continue };
            let allowed = open || !recent[head];
            let not_last = Some(g) != last;
            let tier = if allowed && not_last && feasible(g) {
                0
            } else if allowed && not_last {
                1
            } else if allowed {
                2
            } else {
                3
            };
            if best[tier].is_none_or(|b| score[head] < score[groups[b][0]]) {
                best[tier] = Some(g);
            }
        }
        let g = best
            .iter()
            .flatten()
            .next()
            .copied()
            .expect("an item is left at every step");
        out.push(items[groups[g].pop_front().unwrap()].clone());
        last = Some(g);
    }
    out
}
