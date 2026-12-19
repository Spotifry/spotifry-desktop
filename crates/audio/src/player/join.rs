//! Joins: near a song's end the next one is looked up, both are read for beats, and the engine is told how to overlap them.

use super::queue::Queue;
use crate::beats::{BeatGrid, JoinPlan, plain_join, plan_join};
use crate::decode::{read_beats, read_beats_from};
use crate::engine::VoiceSource;
use crate::source::is_radio_id;
use crate::stream::replay::Copy;
use model::RepeatMode;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// The next song is looked up once this much of the song is left (times the speed).
pub const LOOK_BEFORE_END_MS: f64 = 45_000.0;
/// How much of each song's edge is read for beats.
pub const STRETCH_MS: u64 = 30_000;
/// With less than this left there is no time to plan a join.
pub const MIN_LEFT_MS: f64 = 6_000.0;
/// A beat join's next song starts this early, so it is in step by the overlap.
pub const JOIN_LEAD_MS: f64 = 2_500.0;
/// Beat grids kept, by "{id} {from}".
const GRIDS_KEPT: usize = 16;

/// Where the join for the playing song and the one after it stands. Each stage but `Watching` holds the pair's key.
#[derive(Debug, Clone, PartialEq)]
pub enum JoinStage {
    Watching,
    /// The next song and the beats are being read.
    Looking(String),
    /// The engine has the join and starts it on its own.
    Waiting(String, JoinPlan),
    /// Nothing more for this pair: it ends as it would without joins.
    Done(String),
}

impl JoinStage {
    pub fn key(&self) -> Option<&str> {
        match self {
            JoinStage::Watching => None,
            JoinStage::Looking(k) | JoinStage::Waiting(k, _) | JoinStage::Done(k) => Some(k),
        }
    }
}

/// The playing song and the one that follows it on its own, or None when none will join (repeat one, the sleep timer's
/// end of song, not loaded or ended, the same song again, a station).
pub fn pair_key(q: &Queue, pause_at_end: bool, loaded: bool, ended: bool) -> Option<String> {
    if q.repeat == RepeatMode::One || pause_at_end || !loaded || ended {
        return None;
    }
    let n = q.next_index(true)?;
    let (a, b) = (&q.songs.get(q.index)?.song.id.0, &q.songs.get(n)?.song.id.0);
    (a != b && !is_radio_id(a) && !is_radio_id(b)).then(|| format!("{} {a} {n} {b}", q.index))
}

/// A song's sound that can be read again for its beats, beside the voice playing it.
#[derive(Clone)]
pub(crate) enum Readable {
    File(PathBuf),
    Copy(Arc<Copy>, Option<String>),
}

impl Readable {
    pub(crate) fn of(source: &VoiceSource, hint: &Option<String>) -> Option<Self> {
        match source {
            VoiceSource::File(p) => Some(Readable::File(p.clone())),
            VoiceSource::Copy(c) => Some(Readable::Copy(c.clone(), hint.clone())),
            VoiceSource::Live(_) => None,
        }
    }

    fn beats(&self, from_ms: u64, to_ms: u64) -> Option<BeatGrid> {
        match self {
            Readable::File(p) => read_beats(p, from_ms, to_ms),
            Readable::Copy(c, hint) => read_beats_from(Box::new(c.reader()), hint.as_deref(), from_ms, Some(to_ms)),
        }
    }
}

/// Beat grids already read, so a song read for one join isn't read again for the next.
#[derive(Default)]
pub(crate) struct Grids(Mutex<HashMap<String, BeatGrid>>);

impl Grids {
    fn look(&self, id: &str, r: &Readable, from_ms: u64, to_ms: u64) -> Option<BeatGrid> {
        let key = format!("{id} {from_ms}");
        if let Some(g) = self.0.lock().unwrap().get(&key) {
            return Some(*g);
        }
        let g = r.beats(from_ms, to_ms)?;
        // a read cut short isn't kept: a stream that timed out may read fine next time
        if g.whole {
            let mut m = self.0.lock().unwrap();
            if m.len() >= GRIDS_KEPT {
                m.clear();
            }
            m.insert(key, g);
        }
        Some(g)
    }
}

/// What a join is planned from. Times in ms; `*_start` are trim starts, `*_ms` kept lengths.
pub(crate) struct Ask {
    pub out: Option<(String, Readable)>,
    pub out_start: u64,
    pub out_ms: u64,
    pub in_id: String,
    pub in_start: u64,
    pub in_ms: u64,
    pub fade_ms: u64,
    pub lead_ms: u64,
    pub beats: bool,
}

/// The join in kept-part time of each song, or None when the songs can't join. Reads files: run it off the runtime.
pub(crate) fn plan(grids: &Grids, a: &Ask, inn: Option<&Readable>) -> Option<JoinPlan> {
    let (out_ms, in_ms, fade) = (a.out_ms as i64, a.in_ms as i64, a.fade_ms as i64);
    if !a.beats {
        return plain_join(out_ms, out_ms, in_ms, fade, 0);
    }
    // a read cut short can't say where the song's sound ends, and its beats would be guessed far ahead: not used
    let out_from = (a.out_start + a.out_ms).saturating_sub(STRETCH_MS).max(a.out_start);
    let out = a
        .out
        .as_ref()
        .and_then(|(id, r)| grids.look(id, r, out_from, a.out_start + a.out_ms))
        .filter(|g| g.whole)
        .map(|g| g.shifted(-(a.out_start as i64)));
    let inn = inn
        .and_then(|r| grids.look(&a.in_id, r, a.in_start, a.in_start + STRETCH_MS))
        .map(|g| g.shifted(-(a.in_start as i64)));
    plan_join(out.as_ref(), inn.as_ref(), out_ms, in_ms, fade, a.lead_ms as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{QueueSong, Song, SongId};

    fn q(ids: &[&str]) -> Queue {
        let songs = ids
            .iter()
            .map(|id| {
                QueueSong::from(Song {
                    id: SongId((*id).into()),
                    title: (*id).into(),
                    artist: "A".into(),
                    duration_sec: 8,
                    thumbnail_url: None,
                    saved_at: None,
                    file_path: None,
                    thumb_path: None,
                    album: None,
                })
            })
            .collect();
        Queue {
            songs,
            ..Queue::default()
        }
    }

    #[test]
    fn a_pair_has_a_key_unless_it_cant_join() {
        assert_eq!(
            pair_key(&q(&["a", "b"]), false, true, false).as_deref(),
            Some("0 a 1 b")
        );
        assert_eq!(pair_key(&q(&["a", "b"]), true, true, false), None);
        assert_eq!(pair_key(&q(&["a", "b"]), false, false, false), None);
        assert_eq!(pair_key(&q(&["a", "b"]), false, true, true), None);
        assert_eq!(pair_key(&q(&["a"]), false, true, false), None);
        assert_eq!(pair_key(&q(&["a", "a"]), false, true, false), None);
        assert_eq!(pair_key(&q(&["a", "radio:x"]), false, true, false), None);
        let mut one = q(&["a", "b"]);
        one.repeat = RepeatMode::One;
        assert_eq!(pair_key(&one, false, true, false), None);
    }
}
