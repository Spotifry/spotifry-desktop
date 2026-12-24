//! Sleep timer and the queue commands in the player, headless: pulling sound drives time.
use audio::fake::{FakeStreamSource, MemoryPrefs};
use audio::levels::LevelStore;
use audio::player::{PlayerDeps, spawn_player};
use audio::settings::SoundSettings;
use audio::stream::better::BetterCopies;
use audio::stream::http::http_client;
use audio::stream::replay::ReplayStore;
use audio::testutil::TempFolder;
use audio::testutil::wav_sine;
use audio::trim::{SmartTrims, TrimStore};
use audio::{
    BoxFuture, Command, OutputMode, PlayEvent, PlayerDetail, PlayerHandle, PlayerLibrary, SleepCommand, SleepState,
};
use model::{PlayerState, QueueSong, Song, SongId};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant};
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

fn dir(name: &str) -> TempFolder {
    TempFolder::new(&format!("cmds-{name}"))
}

fn tone(dir: &Path, id: &str, secs: u32) {
    std::fs::write(
        dir.join(format!("{id}.wav")),
        wav_sine(440.0, secs as f32, 8_000, 1, 0.1),
    )
    .unwrap();
}

fn plain(id: &str, secs: u32) -> Song {
    Song {
        id: SongId(id.into()),
        title: id.into(),
        artist: "A".into(),
        duration_sec: secs,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

fn song(id: &str, secs: u32) -> QueueSong {
    QueueSong::from(plain(id, secs))
}

struct P {
    h: PlayerHandle,
    _events: UnboundedReceiver<PlayEvent>,
    pulled_ms: u64,
    /// The loudest sample of the last `piece`.
    peak: f32,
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
        source: source.clone(),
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
    let (h, _events) = spawn_player(&rt, deps);
    P {
        h,
        _events,
        pulled_ms: 0,
        peak: 0.0,
    }
}

fn sound() -> SoundSettings {
    let mut s = SoundSettings::read(&MemoryPrefs::default());
    s.same_loudness = false;
    s.fade_seconds = 0;
    s
}

impl P {
    fn state(&self) -> PlayerState {
        self.h.state.borrow().clone()
    }

    fn detail(&self) -> PlayerDetail {
        self.h.detail.borrow().clone()
    }

    fn play(&self, songs: Vec<QueueSong>) {
        self.h.send(Command::PlayList {
            songs,
            start: 0,
            from: None,
        });
    }

    async fn piece(&mut self) {
        let o = self.h.headless.clone().unwrap();
        let x = tokio::task::spawn_blocking(move || o.pull_ms(PIECE_MS)).await.unwrap();
        self.peak = x.iter().fold(0.0, |m, v| v.abs().max(m));
        self.pulled_ms += PIECE_MS;
        tokio::time::sleep(Duration::from_millis(4)).await;
    }

    async fn drive(&mut self, ms: u64) {
        for _ in 0..ms / PIECE_MS {
            self.piece().await;
        }
    }

    async fn until(&mut self, what: &str, f: impl Fn(&PlayerState, &PlayerDetail) -> bool) {
        let t = Instant::now();
        while !f(&self.state(), &self.detail()) {
            assert!(
                t.elapsed() < Duration::from_secs(20),
                "timed out waiting for {what}: {:?} {:?}",
                self.state(),
                self.detail()
            );
            self.piece().await;
        }
    }
}

fn two(d: &Path, secs: u32) -> Vec<QueueSong> {
    tone(d, "a", secs);
    tone(d, "b", secs);
    vec![song("a", secs), song("b", secs)]
}

#[tokio::test(start_paused = true)]
async fn sleep_minutes_fade_then_pause_and_show_time_left() {
    let d = dir("minutes");
    let mut p = start(&d, sound());
    p.play(two(&d, 200));
    p.until("sound", |s, _| s.playing).await;
    p.drive(100).await;
    let full = p.peak;
    assert!(full > 0.01);
    p.h.send(Command::Sleep(SleepCommand::Minutes(1)));
    tokio::time::sleep(Duration::from_millis(500)).await;
    let det = p.detail();
    assert!(matches!(det.sleep, SleepState::Minutes { minutes: 1, .. }));
    let left = det.sleep_left_ms.unwrap();
    assert!((58_000..=60_000).contains(&left), "{left}");
    tokio::time::sleep(Duration::from_millis(54_500)).await;
    // the gain eases in over a few pieces
    p.drive(200).await;
    // real time spent in the test is not on tokio's paused clock, so "about 5 s left" is checked against the gain
    let left = p.detail().sleep_left_ms.unwrap() as f32;
    assert!((4_000.0..=6_500.0).contains(&left), "{left}");
    assert!((p.peak / full - left / 10_000.0).abs() < 0.05, "gain {}", p.peak / full);
    tokio::time::sleep(Duration::from_millis(7_000)).await;
    let det = p.detail();
    assert!(!det.wants_play, "paused");
    assert_eq!(det.sleep, SleepState::Off);
    p.h.send(Command::Resume);
    tokio::time::sleep(Duration::from_millis(300)).await;
    p.drive(100).await;
    assert!((p.peak / full - 1.0).abs() < 0.05, "gain back {}", p.peak / full);
}

#[tokio::test(flavor = "multi_thread")]
async fn sleep_end_of_song_pauses_at_the_next_songs_start() {
    let d = dir("eos");
    let mut p = start(&d, sound());
    p.play(two(&d, 2));
    p.until("sound", |s, _| s.playing).await;
    p.h.send(Command::Sleep(SleepCommand::EndOfSong));
    p.until("the pause", |s, d| !d.wants_play && !s.playing).await;
    let s = p.state();
    assert_eq!(s.index, 1);
    assert!(s.position_ms < 300, "{}", s.position_ms);
    assert_eq!(p.detail().sleep, SleepState::Off);
}

#[tokio::test(flavor = "multi_thread")]
async fn play_next_and_add_to_queue_on_an_empty_queue_start_playing() {
    for add in [false, true] {
        let d = dir(&format!("empty{add}"));
        let mut p = start(&d, sound());
        let songs = two(&d, 5);
        p.h.send(if add {
            Command::AddToQueue(songs)
        } else {
            Command::PlayNext(songs)
        });
        p.until("sound", |s, _| s.playing).await;
        let s = p.state();
        assert_eq!((s.queue.len(), s.index), (2, 0));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_the_playing_song_plays_the_one_after() {
    let d = dir("remove");
    let mut p = start(&d, sound());
    let mut songs = two(&d, 5);
    tone(&d, "c", 5);
    songs.push(song("c", 5));
    p.play(songs);
    p.until("sound", |s, _| s.playing).await;
    p.h.send(Command::Remove {
        index: 0,
        id: SongId("a".into()),
    });
    p.until("b", |s, _| {
        s.playing && s.queue.len() == 2 && s.song.as_ref().is_some_and(|x| x.id.0 == "b")
    })
    .await;
    assert_eq!(p.state().index, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn listen_plays_from_a_point_for_a_while() {
    let d = dir("listen");
    let mut p = start(&d, sound());
    p.play(two(&d, 10));
    p.until("sound", |s, _| s.playing).await;
    p.h.send(Command::Listen {
        at_ms: 2_000,
        for_ms: Some(500),
    });
    p.until("playing from 2 s", |s, d| {
        s.playing && s.position_ms >= 1_900 && d.wants_play
    })
    .await;
    p.until("the stop", |s, d| !d.wants_play && !s.playing).await;
    p.drive(300).await;
    // the shown place follows on the player's slow tick (every 250 ms of real time), which the fast pulls outrun
    tokio::time::sleep(Duration::from_millis(600)).await;
    let at = p.state().position_ms;
    assert!((2_300..2_900).contains(&at), "{at}");
}

#[tokio::test(flavor = "multi_thread")]
async fn send_on_a_clone_reaches_the_player() {
    let d = dir("clone");
    let mut p = start(&d, sound());
    p.play(two(&d, 10));
    p.until("sound", |s, _| s.playing).await;
    p.h.clone().send(Command::Pause);
    p.until("the pause", |_, d| !d.wants_play).await;
    // a player that stopped: the send neither panics nor blocks
    let h = p.h.clone();
    drop(p);
    tokio::time::sleep(Duration::from_millis(200)).await;
    h.send(Command::Pause);
}
