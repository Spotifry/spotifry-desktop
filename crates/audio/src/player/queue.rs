//! The queue, its shuffle order and the rules around them, as plain data. The player acts on what these return.

use super::order::{interleave, with_upcoming};
use crate::source::is_radio_id;
use model::{QueueSong, RepeatMode, Song, SongId};
use rand::seq::SliceRandom;
use std::collections::HashSet;

/// Most songs one "similar songs" fill adds.
const SIMILAR_MAX: usize = 20;
/// Smart shuffle looks for more suggestions once the last one is nearer than this.
const SUGGEST_WITHIN: usize = 8;

/// What one press of the shuffle button did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShuffleChange {
    Shuffle,
    Smart,
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoveResult {
    /// A song that wasn't playing left.
    Gone,
    NotFound,
    /// The last song left; the queue is empty.
    Empty,
    /// The playing song left; load `next` (already an index of the shortened list), then call `move_to(next)`.
    PlayingRemoved {
        next: usize,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Queue {
    pub songs: Vec<QueueSong>,
    pub index: usize,
    /// Shuffle: every queue index in play order, the playing one first.
    pub order: Option<Vec<usize>>,
    pub shuffle: bool,
    pub smart: bool,
    pub repeat: RepeatMode,
    pub from: Option<String>,
    /// The last song similar songs were already asked for.
    pub appended_for: Option<String>,
}

impl Default for Queue {
    fn default() -> Self {
        Self {
            songs: Vec::new(),
            index: 0,
            order: None,
            shuffle: false,
            smart: false,
            repeat: RepeatMode::Off,
            from: None,
            appended_for: None,
        }
    }
}

impl Queue {
    pub fn current(&self) -> Option<&QueueSong> {
        self.songs.get(self.index)
    }

    fn position_in_order(&self) -> Option<usize> {
        self.order.as_ref()?.iter().position(|&i| i == self.index)
    }

    /// A fresh shuffle order for the queue as it is: the playing song first, the rest spread by artist.
    pub fn new_order(&self, rng: &mut impl rand::Rng) -> Option<Vec<usize>> {
        if !self.shuffle || self.songs.is_empty() {
            return None;
        }
        let rest: Vec<usize> = (0..self.songs.len()).filter(|&i| i != self.index).collect();
        let rest = model::spread_shuffle(&rest, |&i| self.songs[i].song.artist.clone(), |_| false, rng);
        Some(std::iter::once(self.index).chain(rest).collect())
    }

    /// `automatic`: the song ended by itself. Repeat one then plays it again; pressing Next wraps like Repeat all.
    pub fn next_index(&self, automatic: bool) -> Option<usize> {
        if self.songs.is_empty() {
            return None;
        }
        if automatic && self.repeat == RepeatMode::One {
            return Some(self.index);
        }
        let after = match &self.order {
            Some(o) => o
                .iter()
                .position(|&i| i == self.index)
                .and_then(|p| o.get(p + 1).copied()),
            None => (self.index + 1 < self.songs.len()).then_some(self.index + 1),
        };
        if after.is_some() || self.repeat == RepeatMode::Off {
            return after;
        }
        // a shuffled round is used up (the order only keeps what is still to come): start the next round on another
        // song, picked from this one so every ask agrees, and `move_to` shuffles the rest anew
        if self.order.is_some() && self.songs.len() > 1 {
            use std::hash::{Hash, Hasher};
            let mut h = std::hash::DefaultHasher::new();
            self.songs[self.index].song.id.0.hash(&mut h);
            let step = 1 + (h.finish() % (self.songs.len() as u64 - 1)) as usize;
            return Some((self.index + step) % self.songs.len());
        }
        Some(0)
    }

    pub fn previous_index(&self) -> Option<usize> {
        match &self.order {
            Some(o) => o.iter().position(|&i| i == self.index)?.checked_sub(1).map(|p| o[p]),
            None => self.index.checked_sub(1),
        }
    }

    /// A new list replaces the queue. Shuffle stays on and gets its own order; Smart shuffle starts plain.
    pub fn play_list(&mut self, songs: Vec<QueueSong>, start: usize, from: Option<String>) {
        if songs.is_empty() {
            return;
        }
        self.index = start.min(songs.len() - 1);
        self.songs = songs;
        self.from = from;
        self.smart = false;
        self.appended_for = None;
        self.order = self.new_order(&mut rand::rng());
    }

    /// Song `i` starts playing: the shuffle order is cut to what is still to come.
    pub fn move_to(&mut self, i: usize) {
        if i >= self.songs.len() {
            return;
        }
        self.index = i;
        if !self.shuffle {
            self.order = None;
            return;
        }
        let cut = self
            .order
            .as_ref()
            .and_then(|o| o.iter().position(|&x| x == i).map(|p| o[p..].to_vec()));
        self.order = cut.or_else(|| self.new_order(&mut rand::rng()));
    }

    /// Off, Shuffle, Smart shuffle, off. The caller then asks `suggestion_seeds` for Smart shuffle.
    pub fn cycle_shuffle(&mut self, rng: &mut impl rand::Rng) -> ShuffleChange {
        if !self.shuffle {
            self.shuffle = true;
            self.order = self.new_order(rng);
            ShuffleChange::Shuffle
        } else if !self.smart {
            self.smart = true;
            ShuffleChange::Smart
        } else {
            self.shuffle = false;
            self.smart = false;
            self.drop_suggestions();
            self.order = None;
            ShuffleChange::Off
        }
    }

    pub fn cycle_repeat(&mut self) {
        self.repeat = match self.repeat {
            RepeatMode::Off => RepeatMode::All,
            RepeatMode::All => RepeatMode::One,
            RepeatMode::One => RepeatMode::Off,
        };
    }

    /// Shuffle off: suggestions leave the queue, except the one playing now, which finishes.
    pub fn drop_suggestions(&mut self) {
        let keep: Vec<bool> = self
            .songs
            .iter()
            .enumerate()
            .map(|(i, s)| !s.suggested || i == self.index)
            .collect();
        let new_index = keep[..self.index.min(keep.len())].iter().filter(|k| **k).count();
        let mut k = keep.into_iter();
        self.songs.retain(|_| k.next().unwrap_or(true));
        self.index = if self.songs.is_empty() { 0 } else { new_index };
        self.order = None;
    }

    /// The playing song and the next two after the last suggestion still to come, when Smart shuffle wants more
    /// suggestions: ask for songs like these, then `add_suggestions`.
    pub fn suggestion_seeds(&self) -> Option<Vec<usize>> {
        if !self.smart || !self.shuffle || is_radio_id(&self.current()?.song.id.0) {
            return None;
        }
        let (ahead, tip) = self.ahead_and_tip()?;
        if tip.is_some_and(|t| t >= SUGGEST_WITHIN) || ahead.len() - tip.map_or(0, |t| t + 1) < 3 {
            return None;
        }
        let from = tip.map_or(0, |t| t + 1);
        Some(
            std::iter::once(self.index)
                .chain(ahead[from..].iter().take(2).copied())
                .collect(),
        )
    }

    /// The order after the playing song, and where its last suggestion sits.
    fn ahead_and_tip(&self) -> Option<(&[usize], Option<usize>)> {
        let o = self.order.as_ref()?;
        let ahead = &o[self.position_in_order()? + 1..];
        let tip = ahead.iter().rposition(|&i| self.songs[i].suggested);
        Some((ahead, tip))
    }

    /// One similar song after every three of yours, a third as many as the stretch is long; never one already queued
    /// or marked "not this". True when any were added.
    pub fn add_suggestions(
        &mut self,
        found: Vec<Song>,
        not_suggested: &HashSet<String>,
        rng: &mut impl rand::Rng,
    ) -> bool {
        if !self.smart || !self.shuffle {
            return false;
        }
        let Some((ahead, tip)) = self.ahead_and_tip() else {
            return false;
        };
        let stretch: Vec<usize> = ahead[tip.map_or(0, |t| t + 1)..].to_vec();
        let mut seen: HashSet<String> = self.songs.iter().map(|s| s.song.id.0.clone()).collect();
        let mut tips: Vec<Song> = found
            .into_iter()
            .filter(|s| !not_suggested.contains(&s.id.0) && seen.insert(s.id.0.clone()))
            .collect();
        tips.shuffle(rng);
        tips.truncate(stretch.len() / 3);
        if tips.is_empty() {
            return false;
        }
        let start = self.songs.len();
        let new_idx: Vec<usize> = (start..start + tips.len()).collect();
        self.songs.extend(tips.into_iter().map(|song| QueueSong {
            song,
            stream_url: None,
            suggested: true,
        }));
        let o = self.order.as_mut().expect("order checked above");
        let keep = o.len() - stretch.len();
        o.truncate(keep);
        o.extend(interleave(&stretch, &new_idx, 3));
        true
    }
}

impl Queue {
    /// With one song or none left to play, similar songs to the last one are wanted: its id, once per last song. Not on
    /// Repeat one, on Repeat all only for a single song, never for radio.
    pub fn needs_similar(&mut self) -> Option<SongId> {
        if self.songs.is_empty() {
            return None;
        }
        let ahead = match (&self.order, self.position_in_order()) {
            (Some(o), Some(p)) => o.len() - 1 - p,
            _ => self.songs.len().saturating_sub(self.index + 1),
        };
        let last = &self.songs[self
            .order
            .as_ref()
            .and_then(|o| o.last().copied())
            .unwrap_or(self.songs.len() - 1)];
        let repeats = self.repeat == RepeatMode::One || (self.repeat == RepeatMode::All && self.songs.len() > 1);
        if is_radio_id(&last.song.id.0) || repeats || ahead > 1 || self.appended_for.as_ref() == Some(&last.song.id.0) {
            return None;
        }
        self.appended_for = Some(last.song.id.0.clone());
        Some(last.song.id.clone())
    }

    /// Adds up to 20 of the songs found, none already queued. True when any were added.
    pub fn append_similar(&mut self, found: Vec<Song>) -> bool {
        let mut seen: HashSet<String> = self.songs.iter().map(|s| s.song.id.0.clone()).collect();
        let add: Vec<QueueSong> = found
            .into_iter()
            .filter(|s| seen.insert(s.id.0.clone()))
            .take(SIMILAR_MAX)
            .map(QueueSong::from)
            .collect();
        if add.is_empty() {
            return false;
        }
        let start = self.songs.len();
        if let Some(o) = &mut self.order {
            o.extend(start..start + add.len());
        }
        self.songs.extend(add);
        true
    }

    /// Takes the song at `at` out, fixing the index and the order. Not for the playing song.
    fn take(&mut self, at: usize) {
        self.songs.remove(at);
        if at < self.index {
            self.index -= 1;
        }
        if let Some(o) = &mut self.order {
            o.retain(|&i| i != at);
            o.iter_mut().for_each(|i| *i -= usize::from(*i > at));
        }
    }

    /// `id` guards against a stale index: when it doesn't match, the song is looked up by id.
    pub fn remove(&mut self, index: usize, id: &SongId) -> RemoveResult {
        let at = if self.songs.get(index).is_some_and(|s| &s.song.id == id) {
            index
        } else if let Some(i) = self.songs.iter().position(|s| &s.song.id == id) {
            i
        } else {
            return RemoveResult::NotFound;
        };
        if at != self.index {
            self.take(at);
            return RemoveResult::Gone;
        }
        let following = self.next_index(true).map(|n| n - usize::from(n > at));
        self.take(at);
        if self.songs.is_empty() {
            self.index = 0;
            self.order = None;
            return RemoveResult::Empty;
        }
        let next = following.unwrap_or(0).min(self.songs.len() - 1);
        self.index = next;
        RemoveResult::PlayingRemoved { next }
    }

    /// Puts `song` at `index`; with shuffle it plays last, unless `upcoming` (queue positions) lays out what follows.
    pub fn insert(&mut self, index: usize, song: QueueSong, upcoming: Option<Vec<usize>>) {
        let at = index.min(self.songs.len());
        self.insert_at(at, song, None);
        if let (Some(up), Some(o)) = (upcoming, &self.order)
            && let Some(laid) = with_upcoming(o, self.index, &up)
        {
            self.order = Some(laid);
        }
    }

    /// `order_at`: where in the shuffle order it goes; the end when None.
    fn insert_at(&mut self, at: usize, song: QueueSong, order_at: Option<usize>) {
        self.songs.insert(at, song);
        if at <= self.index && self.songs.len() > 1 {
            self.index += 1;
        }
        if let Some(o) = &mut self.order {
            o.iter_mut().for_each(|i| *i += usize::from(*i >= at));
            o.insert(order_at.unwrap_or(o.len()).min(o.len()), at);
        }
    }

    /// Plays these right after the playing song, in this order; one already waiting moves up. True when the queue was
    /// empty and they became the queue (the caller loads song 0).
    pub fn play_next(&mut self, songs: Vec<QueueSong>) -> bool {
        if self.songs.is_empty() {
            self.play_list(songs, 0, None);
            return !self.songs.is_empty();
        }
        let mut k = 0;
        for s in songs {
            if s.song.id == self.songs[self.index].song.id {
                continue;
            }
            // a waiting copy goes first, so the song is never listed twice
            if let Some(w) = (self.index + 1..self.songs.len()).find(|&i| self.songs[i].song.id == s.song.id) {
                self.take(w);
            }
            let order_at = self.position_in_order().map(|p| p + 1 + k);
            self.insert_at(self.index + 1 + k, s, order_at);
            k += 1;
        }
        false
    }

    /// Adds to the end; the playing song and ones already waiting aren't added twice.
    pub fn add_to_queue(&mut self, songs: Vec<QueueSong>) -> bool {
        if self.songs.is_empty() {
            self.play_list(songs, 0, None);
            return !self.songs.is_empty();
        }
        for s in songs {
            let queued = (self.index..self.songs.len()).any(|i| self.songs[i].song.id == s.song.id);
            if !queued {
                self.insert_at(self.songs.len(), s, None);
            }
        }
        false
    }

    /// Moves the song `from` places after the playing one to `to` (1 = next), in the shuffle order when shuffled.
    pub fn move_up_next(&mut self, from: usize, to: usize) {
        if from < 1 || to < 1 || from == to {
            return;
        }
        match &mut self.order {
            Some(o) => {
                let Some(p) = o.iter().position(|&i| i == self.index) else {
                    return;
                };
                if from.max(to) > o.len() - 1 - p {
                    return;
                }
                let moved = o.remove(p + from);
                o.insert(p + to, moved);
            }
            None => {
                if from.max(to) > self.songs.len().saturating_sub(self.index + 1) {
                    return;
                }
                let moved = self.songs.remove(self.index + from);
                self.songs.insert(self.index + to, moved);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{SeedableRng, rngs::StdRng};
    use std::collections::BTreeSet;

    fn rng(seed: u64) -> StdRng {
        StdRng::seed_from_u64(seed)
    }
    fn id(s: &str) -> SongId {
        SongId(s.to_string())
    }
    fn song(name: &str, artist: u32) -> Song {
        Song {
            id: id(name),
            title: name.to_string(),
            artist: format!("artist {artist}"),
            duration_sec: 100,
            thumbnail_url: None,
            saved_at: None,
            file_path: None,
            thumb_path: None,
            album: None,
        }
    }
    fn songs(n: usize) -> Vec<QueueSong> {
        (0..n).map(|i| song(&format!("t{i}"), i as u32 % 3).into()).collect()
    }
    fn queue_of(n: usize) -> Queue {
        Queue {
            songs: songs(n),
            ..Queue::default()
        }
    }
    fn similar(n: usize) -> Vec<Song> {
        (0..n).map(|i| song(&format!("s{i}"), 7 + i as u32)).collect()
    }
    fn ids(q: &Queue) -> Vec<String> {
        q.songs.iter().map(|s| s.song.id.0.clone()).collect()
    }

    #[test]
    fn next_and_previous_follow_repeat() {
        let mut q = queue_of(3);
        q.index = 2;
        assert_eq!(q.next_index(false), None);
        q.repeat = RepeatMode::All;
        assert_eq!(q.next_index(false), Some(0));
        q.repeat = RepeatMode::One;
        assert_eq!(q.next_index(true), Some(2));
        assert_eq!(q.next_index(false), Some(0));
        q.index = 0;
        assert_eq!(q.previous_index(), None);
    }

    #[test]
    fn shuffle_on_repeat_all_plays_every_song_each_round() {
        let mut q = queue_of(5);
        q.shuffle = true;
        q.repeat = RepeatMode::All;
        q.order = q.new_order(&mut rand::rng());
        let mut played = vec![q.index];
        for _ in 0..14 {
            let n = q.next_index(true).unwrap();
            assert_eq!(n, q.next_index(true).unwrap(), "every ask agrees");
            q.move_to(n);
            played.push(n);
        }
        for round in played.chunks(5) {
            let mut r = round.to_vec();
            r.sort();
            assert_eq!(r, vec![0, 1, 2, 3, 4]);
        }
        assert!(played.windows(2).all(|w| w[0] != w[1]));
    }

    #[test]
    fn shuffle_cycles_off_shuffle_smart_off_and_keeps_the_playing_song_first() {
        let mut q = queue_of(3);
        q.index = 1;
        q.cycle_shuffle(&mut rng(1));
        let o = q.order.clone().unwrap();
        assert_eq!(o[0], 1);
        assert_eq!(o.iter().copied().collect::<BTreeSet<_>>(), BTreeSet::from([0, 1, 2]));
        q.cycle_shuffle(&mut rng(1));
        assert!(q.smart);
        q.cycle_shuffle(&mut rng(1));
        assert!(q.order.is_none() && !q.shuffle && !q.smart);
    }

    #[test]
    fn a_new_list_with_shuffle_on_gets_its_own_order() {
        let mut q = queue_of(3);
        q.index = 2;
        q.cycle_shuffle(&mut rng(1));
        q.play_list(songs(1), 0, None);
        assert_eq!(q.order, Some(vec![0]));
        assert!(!q.smart);
    }

    #[test]
    fn smart_shuffle_adds_one_after_every_three_and_never_a_song_marked_not_this() {
        let mut q = queue_of(9);
        q.cycle_shuffle(&mut rng(1));
        q.cycle_shuffle(&mut rng(1));
        let seeds = q.suggestion_seeds().unwrap();
        assert_eq!(seeds.len(), 3);
        assert!(q.add_suggestions(similar(10), &HashSet::from(["s0".to_string()]), &mut rng(2)));
        let next: Vec<bool> = q.order.as_ref().unwrap()[1..]
            .iter()
            .map(|&i| q.songs[i].suggested)
            .collect();
        for (i, s) in next.iter().enumerate() {
            assert_eq!(*s, i % 4 == 3, "place {i}");
        }
        assert!(!q.songs.iter().any(|s| s.song.id.0 == "s0"));
        q.cycle_shuffle(&mut rng(1));
        assert_eq!(q.songs.len(), 9);
    }

    #[test]
    fn similar_songs_fill_the_end_but_not_on_repeat_one() {
        let mut q = queue_of(2);
        q.repeat = RepeatMode::One;
        assert_eq!(q.needs_similar(), None);
        q.repeat = RepeatMode::Off;
        assert_eq!(q.needs_similar(), Some(id("t1")));
        assert!(q.append_similar(similar(25).into_iter().chain([song("t0", 1)]).collect()));
        assert_eq!(q.songs.len(), 22);
        assert_eq!(q.needs_similar(), None); // asked once for the same end
    }

    #[test]
    fn remove_insert_move() {
        let mut q = queue_of(4);
        q.index = 2;
        assert!(matches!(q.remove(0, &id("t0")), RemoveResult::Gone));
        assert_eq!(q.index, 1);
        q.insert(0, song("n", 1).into(), None);
        assert_eq!(q.index, 2);
        q.move_up_next(1, 1); // no change
        let mut r = queue_of(5);
        r.index = 0;
        r.move_up_next(3, 1);
        assert_eq!(ids(&r), ["t0", "t3", "t1", "t2", "t4"]);
        let mut p = queue_of(3);
        p.index = 0;
        p.play_next(vec![song("x", 1).into()]);
        assert_eq!(ids(&p)[1], "x");
    }

    #[test]
    fn removing_the_playing_song_names_the_one_that_follows() {
        let mut q = queue_of(3);
        q.index = 1;
        assert_eq!(q.remove(1, &id("t1")), RemoveResult::PlayingRemoved { next: 1 });
        assert_eq!(ids(&q), ["t0", "t2"]);
        assert_eq!(q.remove(9, &id("zz")), RemoveResult::NotFound);
        let mut one = queue_of(1);
        assert_eq!(one.remove(0, &id("t0")), RemoveResult::Empty);
    }

    #[test]
    fn play_next_with_shuffle_goes_right_after_the_playing_song_and_never_twice() {
        let mut q = queue_of(5);
        q.cycle_shuffle(&mut rng(3));
        q.play_next(vec![song("t4", 1).into(), song("x", 1).into()]);
        let o = q.order.clone().unwrap();
        assert_eq!(q.songs[o[1]].song.id.0, "t4");
        assert_eq!(q.songs[o[2]].song.id.0, "x");
        assert_eq!(o.len(), 6);
        assert_eq!(q.songs.iter().filter(|s| s.song.id.0 == "t4").count(), 1);
        q.add_to_queue(vec![song("t4", 1).into(), song("y", 1).into()]);
        assert_eq!(ids(&q).iter().filter(|s| *s == "y").count(), 1);
        assert_eq!(q.songs[*q.order.as_ref().unwrap().last().unwrap()].song.id.0, "y");
    }
}
