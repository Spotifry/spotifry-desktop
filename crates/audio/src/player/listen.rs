//! Turns what the player does into listens-table writes, and counts plays.

/// Heard this long, a listen is a play and the song counts as heard; the same mark `PlayCounter` uses.
pub const LISTEN_MS: i64 = 30_000;
/// How much of a playing song an app killed mid-song can lose.
const WRITE_EVERY_MS: i64 = 10_000;
/// A gap between ticks while sound never stopped is believed up to this: a longer one isn't music heard.
const LONGEST_GAP_MS: i64 = 5_000;
/// Sound that only started since the last tick played for at most the time between two ticks.
const ONE_TICK_MS: i64 = 1_000;

/// A write to the listens table.
#[derive(Debug, Clone, PartialEq)]
pub enum ListenWrite {
    New {
        started_at: i64,
        song_id: String,
        seconds: i32,
    },
    Heard {
        started_at: i64,
        seconds: i32,
        skipped: bool,
    },
}

/// A line starts when sound starts, so a song that fails or is passed in under a second leaves none.
/// Nothing here looks at the position: it counts real time.
pub struct ListenTracker {
    now: Box<dyn Fn() -> i64 + Send>,
    id: Option<String>,
    moved_at: i64,
    heard_ms: i64,
    started_at: i64,
    written: bool,
    written_ms: i64,
    was_sounding: bool,
}

impl ListenTracker {
    /// `now`: wall clock in ms.
    pub fn new(now: impl Fn() -> i64 + Send + 'static) -> Self {
        Self {
            now: Box::new(now),
            id: None,
            moved_at: 0,
            heard_ms: 0,
            started_at: 0,
            written: false,
            written_ms: 0,
            was_sounding: false,
        }
    }

    /// The player moved to `song_id`, also when that is the same song again. `by_listener`: moved by a hand, not by the
    /// song ending; only that, before `LISTEN_MS`, is a skip.
    pub fn moved(&mut self, song_id: Option<&str>, by_listener: bool) -> Option<ListenWrite> {
        let skipped = by_listener && song_id != self.id.as_deref() && self.heard_ms < LISTEN_MS;
        let last = self.written.then(|| ListenWrite::Heard {
            started_at: self.started_at,
            seconds: self.seconds(),
            skipped,
        });
        self.id = song_id.map(str::to_owned);
        self.moved_at = (self.now)();
        self.heard_ms = 0;
        self.written = false;
        self.written_ms = 0;
        last
    }

    /// About once a second. `song_id` is the song being heard (through a crossfade still the old one); `elapsed_ms` is the
    /// time since the last call. When it changes here, nothing was skipped: the old song played out.
    pub fn tick(&mut self, song_id: Option<&str>, sounding: bool, elapsed_ms: i64) -> Vec<ListenWrite> {
        let gap = if self.was_sounding { LONGEST_GAP_MS } else { ONE_TICK_MS };
        let credit = if sounding { elapsed_ms.min(gap) } else { 0 };
        self.was_sounding = sounding;
        if song_id != self.id.as_deref() {
            // what passed since the last tick belonged to the old song
            let last = self.id.clone().and_then(|id| self.add(&id, credit));
            return last.into_iter().chain(self.moved(song_id, false)).collect();
        }
        let Some(id) = song_id else { return vec![] };
        if !sounding {
            return if self.written && self.heard_ms != self.written_ms {
                vec![self.heard()]
            } else {
                vec![]
            };
        }
        // a clock set back mid-song says nothing about the time since the move, and must never subtract
        let since_move = (self.now)() - self.moved_at;
        let credit = if since_move < 0 { credit } else { credit.min(since_move) };
        self.add(id, credit).into_iter().collect()
    }

    fn add(&mut self, song: &str, ms: i64) -> Option<ListenWrite> {
        self.heard_ms += ms;
        if self.heard_ms < 1_000 {
            return None;
        }
        if !self.written {
            self.written = true;
            self.written_ms = self.heard_ms;
            self.started_at = (self.now)() - self.heard_ms;
            return Some(ListenWrite::New {
                started_at: self.started_at,
                song_id: song.to_owned(),
                seconds: self.seconds(),
            });
        }
        (self.heard_ms - self.written_ms >= WRITE_EVERY_MS).then(|| self.heard())
    }

    fn heard(&mut self) -> ListenWrite {
        self.written_ms = self.heard_ms;
        ListenWrite::Heard {
            started_at: self.started_at,
            seconds: self.seconds(),
            skipped: false,
        }
    }

    fn seconds(&self) -> i32 {
        (self.heard_ms / 1000) as i32
    }
}

/// Counts a play once a song has really been listened to: `threshold_ms` of playing time, paused time not included.
pub struct PlayCounter {
    threshold_ms: i64,
    id: Option<String>,
    listened_ms: i64,
    counted: bool,
}

impl PlayCounter {
    pub fn new(threshold_ms: i64) -> Self {
        Self {
            threshold_ms,
            id: None,
            listened_ms: 0,
            counted: false,
        }
    }

    pub fn restart(&mut self, song_id: Option<&str>) {
        self.id = song_id.map(str::to_owned);
        self.listened_ms = 0;
        self.counted = false;
    }

    /// True exactly once per play, at the tick that crosses the threshold.
    pub fn tick(&mut self, song_id: Option<&str>, playing: bool, elapsed_ms: i64) -> bool {
        if song_id != self.id.as_deref() {
            self.restart(song_id);
        }
        if song_id.is_none() || !playing || self.counted {
            return false;
        }
        self.listened_ms += elapsed_ms;
        self.counted = self.listened_ms >= self.threshold_ms;
        self.counted
    }
}

/// Stops the player from skipping forever when every song in the queue fails (for example offline).
#[derive(Default)]
pub struct FailureTracker {
    consecutive: usize,
}

impl FailureTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// True if the player should try the next song, false if it should stop.
    pub fn on_failure(&mut self, queue_len: usize) -> bool {
        self.consecutive += 1;
        self.consecutive < queue_len
    }

    pub fn on_success(&mut self) {
        self.consecutive = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicI64, Ordering},
    };

    struct FakeClock(Arc<AtomicI64>);
    impl FakeClock {
        fn new(t: i64) -> Self {
            Self(Arc::new(AtomicI64::new(t)))
        }
        fn f(&self) -> impl Fn() -> i64 + Send + 'static {
            let c = self.0.clone();
            move || c.load(Ordering::SeqCst)
        }
        fn add(&self, ms: i64) {
            self.0.fetch_add(ms, Ordering::SeqCst);
        }
    }

    #[test]
    fn a_listen_is_written_after_a_second_and_a_quick_skip_is_marked() {
        let clock = FakeClock::new(1_000_000);
        let mut t = ListenTracker::new(clock.f());
        assert_eq!(t.moved(Some("a"), true), None);
        assert!(t.tick(Some("a"), true, 500).is_empty());
        clock.add(1000);
        let w = t.tick(Some("a"), true, 1000);
        assert!(matches!(&w[..], [ListenWrite::New { song_id, seconds: 1, .. }] if song_id == "a"));
        clock.add(1000);
        assert_eq!(
            t.moved(Some("b"), true),
            Some(ListenWrite::Heard {
                started_at: 1_000_000,
                seconds: 1,
                skipped: true
            })
        );
    }

    #[test]
    fn a_clock_set_back_never_subtracts() {
        let clock = FakeClock::new(1_000_000);
        let mut t = ListenTracker::new(clock.f());
        t.moved(Some("a"), false);
        clock.add(-500_000);
        let w = t.tick(Some("a"), true, 1000);
        assert!(matches!(&w[..], [ListenWrite::New { seconds: 1, .. }]));
    }

    #[test]
    fn a_play_counts_once_at_thirty_seconds() {
        let mut c = PlayCounter::new(30_000);
        c.restart(Some("a"));
        assert!(!(0..29).any(|_| c.tick(Some("a"), true, 1_000)));
        assert!(c.tick(Some("a"), true, 1_000));
        assert!(!c.tick(Some("a"), true, 1_000));
        assert!(!c.tick(Some("a"), false, 60_000));
    }

    #[test]
    fn keeps_skipping_until_every_song_has_failed() {
        let mut t = FailureTracker::new();
        assert!(t.on_failure(3));
        assert!(t.on_failure(3));
        assert!(!t.on_failure(3));
    }

    #[test]
    fn success_resets_the_count() {
        let mut t = FailureTracker::new();
        t.on_failure(3);
        t.on_failure(3);
        t.on_success();
        assert!(t.on_failure(3));
    }

    #[test]
    fn a_single_song_that_fails_stops_immediately() {
        assert!(!FailureTracker::new().on_failure(1));
    }
}
