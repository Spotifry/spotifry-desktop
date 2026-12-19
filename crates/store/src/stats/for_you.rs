use std::collections::{BTreeMap, HashMap, HashSet};

use jiff::Timestamp;
use jiff::tz::TimeZone;
use model::{Song, artist_key, spread_shuffle};
use rand::{Rng, RngExt};

use crate::{LISTEN_SEC, ListenRow};

/// A play counts about half after this many days (e^-1 after exactly this many).
pub const FADE_DAYS: f64 = 14.0;
/// Plays older than this say nothing about taste now.
pub const WINDOW_DAYS: i64 = 90;
/// Plays within `HOUR_WINDOW` hours of the time it is now count this much more.
pub const HOUR_BOOST: f64 = 1.5;
pub const HOUR_WINDOW: i8 = 2;
pub const SAVED_BONUS: f64 = 1.5;
pub const PLAYLIST_BONUS: f64 = 1.0;
/// A skip keeps the song out for this many days; `ARTIST_SKIPS` skips in that time keep the artist out.
pub const SKIP_DAYS: i64 = 14;
pub const ARTIST_SKIPS: usize = 3;
/// Length assumed for a song whose length isn't known.
pub const UNKNOWN_LENGTH_SEC: u32 = 180;
/// Seeds are drawn from the best this many songs, one per artist, and this many are drawn.
pub const TOP_SEEDS: usize = 14;
pub const SEEDS: usize = 8;
/// Under this many songs with a score, the history is too thin to seed from it alone.
pub const MIN_SCORED: usize = 10;
/// Under this many seeds there is no shelf.
pub const MIN_SEEDS: usize = 3;
/// The list: this many songs, this many of them new, at most `PER_ARTIST` per artist.
pub const LIST_SIZE: usize = 24;
pub const NEW_SONGS: usize = 18;
pub const PER_ARTIST: usize = 2;
/// Under this many songs there is no shelf.
pub const MIN_LIST: usize = 8;
/// Known songs played this recently are left out of the list.
pub const RECENT_MS: i64 = 86_400_000;

const DAY_MS: i64 = 86_400_000;

fn hour_of(ms: i64, tz: &TimeZone) -> i8 {
    Timestamp::from_millisecond(ms)
        .map(|t| t.to_zoned(tz.clone()).hour())
        .unwrap_or(0)
}

/// Each song's taste score: every play in the last `WINDOW_DAYS` days that wasn't a skip adds how much of the song was
/// heard, faded by age and lifted near this hour. Saved and playlist songs get a bonus, but only when they were played.
pub fn taste_scores(
    listens: &[ListenRow],
    saved: &HashSet<String>,
    in_playlist: &HashSet<String>,
    now: i64,
    tz: &TimeZone,
) -> HashMap<String, f64> {
    let hour_now = hour_of(now, tz);
    let mut out: HashMap<String, f64> = HashMap::new();
    for l in listens {
        let age_days = (now - l.started_at) as f64 / DAY_MS as f64;
        if l.skipped || age_days > WINDOW_DAYS as f64 || age_days < 0.0 {
            continue;
        }
        let len = l
            .song
            .as_ref()
            .map(|s| s.duration_sec)
            .filter(|d| *d > 0)
            .unwrap_or(UNKNOWN_LENGTH_SEC);
        let heard = (l.seconds_heard as f64 / len as f64).min(1.0);
        let d = (hour_of(l.started_at, tz) - hour_now).abs();
        let hour = if d.min(24 - d) <= HOUR_WINDOW { HOUR_BOOST } else { 1.0 };
        *out.entry(l.song_id.0.clone()).or_insert(0.0) += heard * (-age_days / FADE_DAYS).exp() * hour;
    }
    for (id, v) in out.iter_mut() {
        if saved.contains(id) {
            *v += SAVED_BONUS;
        }
        if in_playlist.contains(id) {
            *v += PLAYLIST_BONUS;
        }
    }
    out
}

/// Songs and artists (by `artist_key`) that must not be suggested.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Blocked {
    pub songs: HashSet<String>,
    pub artists: HashSet<String>,
}

impl Blocked {
    pub fn blocks(&self, song: &Song) -> bool {
        self.songs.contains(&song.id.0) || self.artists.contains(&artist_key(&song.artist))
    }
}

/// "Don't suggest" songs, songs skipped in the last `SKIP_DAYS` days, artists skipped `ARTIST_SKIPS` times in that time.
pub fn blocked(listens: &[ListenRow], not_suggested: &HashSet<String>, now: i64) -> Blocked {
    let skips: Vec<&ListenRow> = listens
        .iter()
        .filter(|l| l.skipped && now - l.started_at <= SKIP_DAYS * DAY_MS && l.seconds_heard < LISTEN_SEC)
        .collect();
    let mut counts: HashMap<String, usize> = HashMap::new();
    for s in skips.iter().filter_map(|l| l.song.as_ref()) {
        *counts.entry(artist_key(&s.artist)).or_insert(0) += 1;
    }
    let mut songs = not_suggested.clone();
    songs.extend(skips.iter().map(|l| l.song_id.0.clone()));
    Blocked {
        songs,
        artists: counts
            .into_iter()
            .filter(|(_, n)| *n >= ARTIST_SKIPS)
            .map(|(a, _)| a)
            .collect(),
    }
}

/// `items` in a weighted random order: heavier ones tend to come first, never always (Efraimidis-Spirakis: each item's
/// key is ln(U)/weight, largest first). Items weighing nothing come last.
pub fn weighted_order<T: Clone>(items: &[T], weight: impl Fn(&T) -> f64, rng: &mut impl Rng) -> Vec<T> {
    let mut keyed: Vec<(f64, &T)> = items
        .iter()
        .map(|item| {
            let w = weight(item);
            let key = if w > 0.0 {
                rng.random::<f64>().max(f64::MIN_POSITIVE).ln() / w
            } else {
                f64::NEG_INFINITY
            };
            (key, item)
        })
        .collect();
    keyed.sort_by(|a, b| b.0.total_cmp(&a.0));
    keyed.into_iter().map(|(_, t)| t.clone()).collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Weighted {
    pub song: Song,
    pub weight: f64,
}

/// Each artist's taste (by `artist_key`): the sum of its songs' scores. Songs with no known artist are left out.
pub fn artist_taste(scores: &HashMap<String, f64>, artist_of: impl Fn(&str) -> Option<String>) -> HashMap<String, f64> {
    let mut out = HashMap::new();
    for (id, v) in scores {
        if let Some(a) = artist_of(id) {
            *out.entry(artist_key(&a)).or_insert(0.0) += v;
        }
    }
    out
}

/// The best `TOP_SEEDS` songs, one per artist, then `SEEDS` of them drawn by weight.
pub fn pick_seeds(scored: &[Weighted], rng: &mut impl Rng) -> Vec<Song> {
    let mut sorted: Vec<&Weighted> = scored.iter().collect();
    sorted.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    let mut seen = HashSet::new();
    let top: Vec<Weighted> = sorted
        .into_iter()
        .filter(|w| seen.insert(artist_key(&w.song.artist)))
        .take(TOP_SEEDS)
        .cloned()
        .collect();
    weighted_order(&top, |w| w.weight, rng)
        .into_iter()
        .take(SEEDS)
        .map(|w| w.song)
        .collect()
}

/// Songs never heard from the seeds' similar songs (`related`, keyed by seed id). Weight: how many seeds list it, plus up
/// to 0.5 for how much its artist is liked, plus up to 0.3 for how early it sits in a list (its best place).
pub fn new_candidates(
    related: &BTreeMap<String, Vec<Song>>,
    heard: &HashSet<String>,
    known: &HashSet<String>,
    blocked: &Blocked,
    taste: &HashMap<String, f64>,
) -> Vec<Weighted> {
    let max_taste = taste.values().copied().fold(0.0_f64, f64::max);
    let mut order: Vec<&Song> = Vec::new();
    let mut stats: HashMap<&str, (u32, f64)> = HashMap::new();
    for list in related.values() {
        let mut in_list = HashSet::new();
        for (i, song) in list.iter().filter(|s| in_list.insert(&s.id)).enumerate() {
            let id = song.id.0.as_str();
            if related.contains_key(id) || heard.contains(id) || known.contains(id) || blocked.blocks(song) {
                continue;
            }
            let pos = 1.0 - i as f64 / list.len() as f64;
            let e = stats.entry(id).or_insert_with(|| {
                order.push(song);
                (0, 0.0)
            });
            e.0 += 1;
            e.1 = e.1.max(pos);
        }
    }
    order
        .into_iter()
        .map(|song| {
            let (count, best) = stats[song.id.0.as_str()];
            let t = if max_taste > 0.0 {
                taste.get(&artist_key(&song.artist)).copied().unwrap_or(0.0) / max_taste
            } else {
                0.0
            };
            Weighted {
                song: song.clone(),
                weight: count as f64 + 0.5 * t + 0.3 * best,
            }
        })
        .collect()
}

/// Songs the listener knows: scored, saved or in a playlist, not played since `played_since` and not blocked. Weight is
/// the score; a song without one (not played lately) weighs its saved and playlist bonus.
pub fn known_songs(
    scores: &HashMap<String, f64>,
    entities: &[Song],
    saved: &HashSet<String>,
    in_playlist: &HashSet<String>,
    played_since: &HashSet<String>,
    blocked: &Blocked,
) -> Vec<Weighted> {
    let mut seen = HashSet::new();
    entities
        .iter()
        .filter(|s| seen.insert(&s.id))
        .filter_map(|s| {
            let id = &s.id.0;
            if played_since.contains(id) || blocked.blocks(s) {
                return None;
            }
            let w = scores.get(id).copied().unwrap_or_else(|| {
                (if saved.contains(id) { SAVED_BONUS } else { 0.0 })
                    + (if in_playlist.contains(id) { PLAYLIST_BONUS } else { 0.0 })
            });
            (w > 0.0).then(|| Weighted {
                song: s.clone(),
                weight: w,
            })
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct ForYouList {
    pub songs: Vec<Song>,
    pub new_count: usize,
}

/// `NEW_SONGS` new and the rest known, each drawn by weight, at most `PER_ARTIST` per artist; a short side is filled from
/// the other. Ordered so one artist is never back to back when that can be avoided. Empty under `MIN_LIST` songs.
pub fn build_list(fresh: &[Weighted], known: &[Weighted], rng: &mut impl Rng) -> ForYouList {
    let mut per_artist: HashMap<String, usize> = HashMap::new();
    let mut taken: HashSet<String> = HashSet::new();
    let mut take = |from: &mut std::vec::IntoIter<Weighted>, n: usize| {
        let mut out = Vec::new();
        while out.len() < n {
            let Some(w) = from.next() else { break };
            let a = artist_key(&w.song.artist);
            if taken.contains(&w.song.id.0) || per_artist.get(&a).copied().unwrap_or(0) >= PER_ARTIST {
                continue;
            }
            *per_artist.entry(a).or_insert(0) += 1;
            taken.insert(w.song.id.0.clone());
            out.push(w.song);
        }
        out
    };
    let mut new_order = weighted_order(fresh, |w| w.weight, rng).into_iter();
    let first = take(&mut new_order, NEW_SONGS);
    let old = take(
        &mut weighted_order(known, |w| w.weight, rng).into_iter(),
        LIST_SIZE - first.len(),
    );
    let more = take(&mut new_order, LIST_SIZE - first.len() - old.len());
    let new_count = first.len() + more.len();
    let all: Vec<Song> = first.into_iter().chain(old).chain(more).collect();
    if all.len() < MIN_LIST {
        return ForYouList {
            songs: vec![],
            new_count: 0,
        };
    }
    ForYouList {
        songs: spread_shuffle(&all, |s| artist_key(&s.artist), |_| false, rng),
        new_count,
    }
}
