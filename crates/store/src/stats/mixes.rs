use std::collections::HashMap;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use model::Song;

use crate::{LISTEN_SEC, ListenRow, hour_kind};

/// Under this many different songs in a part of the day, it has no mix.
pub const MIX_MIN_SONGS: usize = 8;
/// Under this many plays there, it has no mix either.
pub const MIX_MIN_PLAYS: usize = 12;
pub const MIX_MAX_SONGS: usize = 25;
/// Home shows no more than this many.
pub const MIX_SHOWN: usize = 2;

#[derive(Debug, Clone, PartialEq)]
pub struct TimeMix {
    /// `hour_kind`'s word.
    pub kind: &'static str,
    pub songs: Vec<Song>,
    pub plays: u32,
}

impl TimeMix {
    pub fn title(&self) -> String {
        if self.kind == "Night" {
            "Your late nights".into()
        } else {
            format!("Your {}s", self.kind.to_lowercase())
        }
    }

    pub fn line(&self) -> String {
        let when = if self.kind == "Night" {
            "late at night".into()
        } else {
            format!("in the {}", self.kind.to_lowercase())
        };
        format!("{} songs you play {when}", self.songs.len())
    }
}

/// Every part of the day with enough plays for a mix, the strongest first.
pub fn time_mixes(rows: &[ListenRow], tz: &TimeZone) -> Vec<TimeMix> {
    let mut parts: HashMap<&'static str, Vec<&ListenRow>> = HashMap::new();
    for r in rows
        .iter()
        .filter(|r| r.song.is_some() && r.seconds_heard >= LISTEN_SEC)
    {
        let ts = Timestamp::from_millisecond(r.started_at).unwrap_or(Timestamp::UNIX_EPOCH);
        parts
            .entry(hour_kind(ts.to_zoned(tz.clone()).hour() as usize))
            .or_default()
            .push(r);
    }
    let mut mixes: Vec<TimeMix> = parts
        .into_iter()
        .filter_map(|(kind, plays)| {
            let mut by_song: Vec<(&model::SongId, Vec<&ListenRow>)> = Vec::new();
            for r in &plays {
                match by_song.iter_mut().find(|(id, _)| *id == &r.song_id) {
                    Some((_, v)) => v.push(r),
                    None => by_song.push((&r.song_id, vec![r])),
                }
            }
            if by_song.len() < MIX_MIN_SONGS || plays.len() < MIX_MIN_PLAYS {
                return None;
            }
            let total = |v: &[&ListenRow]| v.iter().map(|r| u64::from(r.seconds_heard)).sum::<u64>();
            by_song.sort_by_key(|(_, v)| std::cmp::Reverse((v.len(), total(v))));
            let songs = by_song
                .iter()
                .take(MIX_MAX_SONGS)
                .filter_map(|(_, v)| v.last()?.song.clone())
                .collect();
            Some(TimeMix {
                kind,
                songs,
                plays: plays.len() as u32,
            })
        })
        .collect();
    // equal strength: day order, so the result doesn't depend on hash order
    mixes.sort_by_key(|m| {
        (
            std::cmp::Reverse(m.plays),
            ["Morning", "Afternoon", "Evening", "Night"]
                .iter()
                .position(|k| *k == m.kind),
        )
    });
    mixes
}

/// The part of the day it is at `hour` first when it has a mix, then the strongest others, at most `MIX_SHOWN`.
pub fn pick_time_mixes(mut mixes: Vec<TimeMix>, hour: usize) -> Vec<TimeMix> {
    let now = hour_kind(hour);
    mixes.sort_by_key(|m| m.kind != now); // stable
    mixes.truncate(MIX_SHOWN);
    mixes
}
