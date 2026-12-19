//! The sleep timer: fades the music out and pauses it after a while or at the end of the song.

/// Volume over the last `FADE_MS` before the music stops: full until then, down to silent at the end.
pub const FADE_MS: i64 = 10_000;

/// Where the sleep timer stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SleepState {
    #[default]
    Off,
    /// `ends_at` is on the timer's own clock.
    Minutes {
        minutes: u32,
        ends_at: i64,
    },
    EndOfSong,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SleepCommand {
    Minutes(u32),
    EndOfSong,
    Off,
}

/// What the player does after a tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SleepAction {
    None,
    /// Volume as a share of what the listener set, 0 to 1.
    Fade(f32),
    Pause,
}

pub fn fade_volume(left_ms: i64) -> f32 {
    (left_ms as f32 / FADE_MS as f32).clamp(0.0, 1.0)
}

/// "28:41", or "1:00:00" for an hour or more.
pub fn clock_text(ms: i64) -> String {
    let s = (ms.max(0) + 999) / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// A plain state struct the player ticks every 250 ms. It applies `Fade` as the sleep gain and `Pause` as a pause; for
/// `EndOfSong` it tells the engine to pause at the song's end (`pause_at_end`), then calls `on_song_end`.
pub struct SleepTimer {
    now: Box<dyn Fn() -> i64 + Send>,
    state: SleepState,
    song_left_ms: Option<i64>,
    gain: f32,
}

impl SleepTimer {
    /// `now`: a clock in ms that keeps counting while the computer sleeps.
    pub fn new(now: impl Fn() -> i64 + Send + 'static) -> Self {
        Self {
            now: Box::new(now),
            state: SleepState::Off,
            song_left_ms: None,
            gain: 1.0,
        }
    }

    pub fn state(&self) -> SleepState {
        self.state
    }

    /// The sleep gain last given out.
    pub fn gain(&self) -> f32 {
        self.gain
    }

    /// Starts over, so a new choice replaces the old one.
    pub fn start(&mut self, minutes: u32) {
        self.off();
        self.state = SleepState::Minutes {
            minutes,
            ends_at: (self.now)() + i64::from(minutes) * 60_000,
        };
    }

    pub fn start_end_of_song(&mut self) {
        self.off();
        self.state = SleepState::EndOfSong;
    }

    /// Time left, or None for "end of this song" and off.
    pub fn remaining_ms(&self) -> Option<i64> {
        match self.state {
            SleepState::Minutes { ends_at, .. } => Some(ends_at - (self.now)()),
            _ => None,
        }
    }

    /// Time left in the playing song, None when nothing plays; the player sets it before each tick.
    pub fn set_song_left(&mut self, ms: Option<i64>) {
        self.song_left_ms = ms;
    }

    /// Turns the timer off; the player applies the returned full volume.
    pub fn off(&mut self) -> SleepAction {
        self.state = SleepState::Off;
        self.gain = 1.0;
        SleepAction::Fade(1.0)
    }

    /// The engine pauses at the song's end instead of going on.
    pub fn pause_at_end(&self) -> bool {
        self.state == SleepState::EndOfSong
    }

    /// The playing song reached its end while `pause_at_end` was asked for.
    pub fn on_song_end(&mut self) {
        if self.pause_at_end() {
            self.off();
        }
    }

    pub fn tick(&mut self) -> SleepAction {
        let left = match self.state {
            SleepState::Off => return SleepAction::None,
            SleepState::Minutes { ends_at, .. } => ends_at - (self.now)(),
            SleepState::EndOfSong => self.song_left_ms.unwrap_or(i64::MAX),
        };
        if matches!(self.state, SleepState::Minutes { .. }) && left <= 0 {
            self.off();
            return SleepAction::Pause;
        }
        self.gain = fade_volume(left);
        SleepAction::Fade(self.gain)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicI64, Ordering},
    };

    fn timer() -> (SleepTimer, Arc<AtomicI64>) {
        let t = Arc::new(AtomicI64::new(0));
        let c = t.clone();
        (SleepTimer::new(move || c.load(Ordering::SeqCst)), t)
    }

    fn near(a: SleepAction, want: f32, tol: f32) -> bool {
        matches!(a, SleepAction::Fade(g) if (g - want).abs() <= tol)
    }

    #[test]
    fn minutes_fade_over_the_last_ten_seconds_then_pause() {
        let (mut s, c) = timer();
        s.start(1);
        assert_eq!(s.tick(), SleepAction::Fade(1.0));
        c.store(55_000, Ordering::SeqCst);
        assert!(near(s.tick(), 0.5, 0.05));
        assert!((s.remaining_ms().unwrap() - 5_000).abs() <= 300);
        c.store(60_300, Ordering::SeqCst);
        assert_eq!(s.tick(), SleepAction::Pause);
        assert_eq!(s.state(), SleepState::Off);
        assert_eq!(s.gain(), 1.0);
        assert_eq!(s.tick(), SleepAction::None);
    }

    #[test]
    fn end_of_song_fades_with_the_song_and_stops_when_it_ends() {
        let (mut s, _) = timer();
        s.start_end_of_song();
        assert!(s.pause_at_end());
        s.set_song_left(Some(2_500));
        assert!(near(s.tick(), 0.25, 0.01));
        s.on_song_end();
        assert_eq!(s.state(), SleepState::Off);
        assert!(!s.pause_at_end());
        assert_eq!(s.gain(), 1.0);
    }

    #[test]
    fn another_choice_starts_over_and_off_undoes_the_fade() {
        let (mut s, c) = timer();
        s.start_end_of_song();
        s.start(15);
        assert!(!s.pause_at_end());
        assert_eq!(s.remaining_ms(), Some(15 * 60_000));
        c.store(15 * 60_000 - 2_000, Ordering::SeqCst);
        assert!(matches!(s.tick(), SleepAction::Fade(g) if g < 0.3));
        assert_eq!(s.off(), SleepAction::Fade(1.0));
        c.store(15 * 60_000 + 10_000, Ordering::SeqCst);
        assert_eq!(s.tick(), SleepAction::None);
    }

    #[test]
    fn clock_text_rounds_up() {
        assert_eq!(clock_text(1_721_000), "28:41");
        assert_eq!(clock_text(3_600_000), "1:00:00");
        assert_eq!(clock_text(1), "0:01");
    }
}
