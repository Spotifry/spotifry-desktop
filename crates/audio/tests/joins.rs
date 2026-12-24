//! Crossfades and beat joins in the player, headless: pulling sound drives time, as a sound device would.
use audio::fake::{FakeStreamSource, MemoryPrefs};
use audio::levels::LevelStore;
use audio::player::{PlayerDeps, spawn_player};
use audio::settings::SoundSettings;
use audio::stream::better::BetterCopies;
use audio::stream::http::http_client;
use audio::stream::replay::ReplayStore;
use audio::testutil::TempFolder;
use audio::testutil::{wav_clicks, wav_sine};
use audio::trim::{SmartTrims, TrimStore};
use audio::{
    BoxFuture, Command, OutputMode, PlayEvent, PlayerDetail, PlayerHandle, PlayerLibrary, SleepCommand, TransitionStyle,
};
use model::{PlayerState, QueueSong, RepeatMode, Song, SongId};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;

const RATE: u32 = 48_000;
const PIECE_MS: u64 = 20;

struct NoLib;

impl PlayerLibrary for NoLib {
    fn local_file(&self, _song: &Song) -> Option<PathBuf> {
        None
    }
    fn not_suggested(&self) -> HashSet<String> {
        HashSet::new()
    }
    fn recently_played<'a>(&'a self) -> BoxFuture<'a, HashSet<String>> {
        Box::pin(async { HashSet::new() })
    }
}

/// A 2 s crossfade; `beats` off means skip silence on, which plays plain fades only.
fn sound(beats: bool, style: TransitionStyle) -> SoundSettings {
    let mut s = SoundSettings::read(&MemoryPrefs::default());
    s.same_loudness = false;
    s.fade_seconds = 2;
    s.skip_silence = !beats;
    s.transition = style;
    s
}

fn dir(name: &str) -> TempFolder {
    TempFolder::new(&format!("joins-{name}"))
}

/// Two quiet 8 s tones, `<id>0` and `<id>1`.
fn tones(dir: &Path, id: &str) -> Vec<QueueSong> {
    (0..2)
        .map(|i| {
            let name = format!("{id}{i}");
            std::fs::write(
                dir.join(format!("{name}.wav")),
                wav_sine(440.0 * (i + 1) as f32, 8.0, 8_000, 1, 0.1),
            )
            .unwrap();
            song(&name, 8)
        })
        .collect()
}

fn song(id: &str, secs: u32) -> QueueSong {
    QueueSong::from(Song {
        id: SongId(id.into()),
        title: id.into(),
        artist: "A".into(),
        duration_sec: secs,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    })
}

struct P {
    h: PlayerHandle,
    events: UnboundedReceiver<PlayEvent>,
    started: usize,
    pulled_ms: f64,
    /// When the first song's sound was first heard, in pulled ms.
    sound_at: Option<f64>,
    /// The real time each piece waits, giving the player's own work time to run.
    pace: Duration,
}

fn start(dir: &Path, sound: SoundSettings) -> P {
    let rt = tokio::runtime::Handle::current();
    let source = Arc::new(FakeStreamSource::new(dir));
    let replay = Arc::new(ReplayStore::new(
        http_client(),
        rt.clone(),
        dir.join("replay"),
        Arc::new(|| 0),
    ));
    let ahead = Arc::new(AtomicU64::new(0));
    let better = Arc::new(BetterCopies::new(
        http_client(),
        source.clone(),
        replay.clone(),
        ahead.clone(),
        rt.clone(),
        Arc::new(|| 0),
    ));
    let deps = PlayerDeps {
        source,
        library: Arc::new(NoLib),
        trims: TrimStore::new(Box::new(MemoryPrefs::default())),
        smart_trims: SmartTrims::new(Box::new(MemoryPrefs::default())),
        levels: LevelStore::new(Box::new(MemoryPrefs::default())),
        replay,
        better,
        buffered_ahead_ms: ahead,
        last_queue_file: None,
        output: OutputMode::Headless(RATE),
        sound,
    };
    let (h, events) = spawn_player(&rt, deps);
    P {
        h,
        events,
        started: 0,
        pulled_ms: 0.0,
        sound_at: None,
        pace: Duration::from_millis(4),
    }
}

impl P {
    fn state(&self) -> PlayerState {
        self.h.state.borrow().clone()
    }

    fn detail(&self) -> PlayerDetail {
        self.h.detail.borrow().clone()
    }

    /// How far into the first song the listener is, by the sound pulled since it began.
    fn heard(&self) -> f64 {
        self.sound_at.map_or(0.0, |s| self.pulled_ms - s)
    }

    async fn piece(&mut self) {
        let o = self.h.headless.clone().unwrap();
        let x = tokio::task::spawn_blocking(move || o.pull_ms(PIECE_MS)).await.unwrap();
        if self.sound_at.is_none()
            && let Some(i) = x.iter().position(|v| v.abs() > 1e-4)
        {
            self.sound_at = Some(self.pulled_ms + (i / 2) as f64 * 1000.0 / f64::from(RATE));
        }
        self.pulled_ms += PIECE_MS as f64;
        tokio::time::sleep(self.pace).await;
        while let Ok(e) = self.events.try_recv() {
            self.started += usize::from(matches!(e, PlayEvent::SongStarted(_)));
        }
    }

    async fn until(&mut self, what: &str, f: impl Fn(&P) -> bool) {
        let limit = self.pulled_ms + 40_000.0;
        while !f(self) {
            assert!(
                self.pulled_ms < limit,
                "timed out waiting for {what}: {:?} {:?}",
                self.state(),
                self.detail()
            );
            self.piece().await;
        }
    }

    /// Plays `songs` and returns how far into the first one the second came in.
    async fn joined_at(&mut self, songs: Vec<QueueSong>) -> f64 {
        self.h.send(Command::PlayList {
            songs,
            start: 0,
            from: None,
        });
        self.until("the next song", |p| p.state().index == 1).await;
        self.heard()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn crossfade_brings_the_next_song_in_under_the_end_of_this_one() {
    let d = dir("fade");
    let mut p = start(&d, sound(false, TransitionStyle::Silk));
    let at = p.joined_at(tones(&d, "j")).await;
    assert!((at - 6_000.0).abs() <= 300.0, "the next song came in {at} ms in");
    p.until("the next song to play", |p| p.state().playing).await;
    p.until("the end", |p| p.detail().ended).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn every_transition_style_joins_and_ends() {
    for style in 1..=3 {
        let d = dir(&format!("style{style}"));
        let mut p = start(&d, sound(false, TransitionStyle::of(style)));
        let at = p.joined_at(tones(&d, "s")).await;
        assert!((at - 6_000.0).abs() <= 300.0, "style {style} came in {at} ms in");
        p.until("the end", |p| p.detail().ended).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn two_songs_with_the_same_beat_join_over_whole_bars() {
    let d = dir("beats");
    let songs = (0..2u32)
        .map(|i| {
            std::fs::write(d.join(format!("b{i}.wav")), wav_clicks(20, 120, 130 * i)).unwrap();
            song(&format!("b{i}"), 20)
        })
        .collect();
    let mut p = start(&d, sound(true, TransitionStyle::Silk));
    // reading both songs' beats takes a few seconds on a busy machine; at the usual 5x speed the join point could pass
    // before the plan is ready, so this one plays in about real time, as a sound device would pull it
    p.pace = Duration::from_millis(PIECE_MS);
    let at = p.joined_at(songs).await;
    // three bars at 120 BPM: 6 s of overlap, not the 2 s of a plain one
    assert!((12_500.0..=14_600.0).contains(&at), "the overlap began {at} ms in");
    assert!(p.state().playing);
}

#[tokio::test(flavor = "multi_thread")]
async fn no_join_on_repeat_one_the_sleep_timer_or_the_same_song() {
    for case in ["repeat", "sleep", "same"] {
        let d = dir(&format!("no-{case}"));
        let mut p = start(&d, sound(false, TransitionStyle::Silk));
        let mut songs = tones(&d, case);
        match case {
            "repeat" => p.h.send(Command::SetRepeat(RepeatMode::One)),
            "sleep" => p.h.send(Command::Sleep(SleepCommand::EndOfSong)),
            _ => songs[1] = songs[0].clone(),
        }
        p.h.send(Command::PlayList {
            songs,
            start: 0,
            from: None,
        });
        p.until("the song to start again or the next one", |p| p.started >= 2)
            .await;
        let at = p.heard();
        assert!(at >= 7_500.0, "{case}: the song was cut at {at} ms by a join");
        if case == "sleep" {
            p.until("the pause", |p| !p.detail().wants_play).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_jump_lets_the_join_go() {
    let d = dir("jump");
    let mut p = start(&d, sound(false, TransitionStyle::Silk));
    p.h.send(Command::PlayList {
        songs: tones(&d, "k"),
        start: 0,
        from: None,
    });
    // by now the join waits in the engine for 6 s
    p.until("3 s of the first song", |p| p.heard() >= 3_000.0).await;
    p.h.send(Command::Seek(7_000));
    let jumped = p.pulled_ms;
    p.until("the next song", |p| p.state().index == 1).await;
    // a join kept would start at once, past its point; let go, the song plays its last second out
    let after = p.pulled_ms - jumped;
    assert!(after >= 600.0, "the next song came {after} ms after the jump");
    p.until("the end", |p| p.detail().ended).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_song_reached_without_a_join_still_joins_the_one_after() {
    let d = dir("after-late");
    let mut songs = tones(&d, "l");
    std::fs::write(d.join("l2.wav"), wav_sine(1_320.0, 8.0, 8_000, 1, 0.1)).unwrap();
    songs.push(song("l2", 8));
    let mut off = sound(false, TransitionStyle::Silk);
    off.fade_seconds = 0;
    // opened without a fade, the first song has the second queued to follow it gaplessly
    let mut p = start(&d, off);
    p.h.send(Command::PlayList {
        songs,
        start: 0,
        from: None,
    });
    // the fade comes on 5 s from the end, too late for a join: the first song ends into the queued second one
    p.until("3 s of the first song", |p| p.heard() >= 3_000.0).await;
    p.h.send(Command::SetSound(sound(false, TransitionStyle::Silk)));
    p.until("the second song", |p| p.state().index == 1).await;
    let began = p.pulled_ms;
    p.until("the third song", |p| p.state().index == 2).await;
    let at = p.pulled_ms - began;
    assert!(at < 7_000.0, "the third song came {at} ms into the second, not joined");
}
