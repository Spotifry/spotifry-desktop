//! The player playing into the Discord bot: the bot pulls a 20 ms frame every 20 ms of real time.
use audio::fake::{FakeStreamSource, MemoryPrefs};
use audio::levels::LevelStore;
use audio::player::{PlayerDeps, spawn_player};
use audio::settings::SoundSettings;
use audio::stream::better::BetterCopies;
use audio::stream::http::http_client;
use audio::stream::replay::ReplayStore;
use audio::testutil::TempFolder;
use audio::testutil::wav_tone_then_silence;
use audio::trim::{SmartTrims, TrimStore};
use audio::{BoxFuture, ListenWrite, PlayEvent};
use audio::{Command, DiscordFeed, OutputMode, PlayerHandle, PlayerLibrary};
use model::{QueueSong, Song, SongId};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedReceiver;

struct NoLib;

impl PlayerLibrary for NoLib {
    fn local_file(&self, _: &Song) -> Option<PathBuf> {
        None
    }
    fn not_suggested(&self) -> HashSet<String> {
        HashSet::new()
    }
    fn recently_played<'a>(&'a self) -> BoxFuture<'a, HashSet<String>> {
        Box::pin(async { HashSet::new() })
    }
}

struct P {
    h: PlayerHandle,
    events: UnboundedReceiver<PlayEvent>,
    dir: TempFolder,
}

fn start(name: &str) -> P {
    let dir = TempFolder::new(&format!("discord-{name}"));
    let rt = tokio::runtime::Handle::current();
    let source = Arc::new(FakeStreamSource::new(&dir));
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
    let mut sound = SoundSettings::read(&MemoryPrefs::default());
    sound.same_loudness = false;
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
        output: OutputMode::Headless(48_000),
        sound,
    };
    let (h, events) = spawn_player(&rt, deps);
    P { h, events, dir }
}

fn song(id: &str) -> QueueSong {
    QueueSong::from(Song {
        id: SongId(id.into()),
        title: id.into(),
        artist: "A".into(),
        duration_sec: 8,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    })
}

impl P {
    fn tone(&self, id: &str, secs: u32, loud_for: u32) {
        std::fs::write(
            self.dir.join(format!("{id}.wav")),
            wav_tone_then_silence(secs, loud_for),
        )
        .unwrap();
    }

    /// Two 8 s tones, playing from the speakers.
    async fn start_tone(&self) {
        self.tone("tone", 8, 8);
        self.tone("tone2", 8, 8);
        self.h.send(Command::PlayList {
            songs: vec![song("tone"), song("tone2")],
            start: 0,
            from: None,
        });
        wait(|| self.h.state.borrow().playing).await;
    }

    fn pos(&self) -> u64 {
        self.h.state.borrow().position_ms
    }

    fn state(&self) -> model::PlayerState {
        self.h.state.borrow().clone()
    }

    fn wants(&self) -> bool {
        self.h.detail.borrow().wants_play
    }

    fn join_discord(&self) -> DiscordFeed {
        let feed = DiscordFeed::new();
        self.h.send(Command::PlayInto(Some(feed.clone())));
        feed
    }
}

async fn wait(f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(Instant::now() < end, "timed out");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn rest(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

/// Takes frames the way Discord does, one every 20 ms of real time, for `ms`; the loudest sample heard.
async fn pull(feed: &DiscordFeed, ms: u64) -> i32 {
    let (mut peak, start) = (0, Instant::now());
    let mut due = start;
    while start.elapsed() < Duration::from_millis(ms) {
        due += Duration::from_millis(20);
        tokio::time::sleep(due.saturating_duration_since(Instant::now())).await;
        if let Some(f) = feed.next_frame() {
            peak = f.iter().fold(peak, |p, s| p.max(i32::from(*s).abs()));
        }
    }
    peak
}

#[tokio::test(flavor = "multi_thread")]
async fn join_discord_keeps_song_and_position() {
    let p = start("keeps");
    p.start_tone().await;
    // the speakers' stage is pulled for a while so the song has a place
    let out = p.h.headless.clone().unwrap();
    tokio::task::spawn_blocking(move || out.pull_ms(600)).await.unwrap();
    rest(300).await;
    let before = p.pos();
    let feed = p.join_discord();
    rest(100).await;
    assert!(p.h.detail.borrow().in_discord);
    assert_eq!(p.state().index, 0);
    assert!(p.wants());
    pull(&feed, 300).await;
    assert!(p.pos() + 150 >= before, "restarted at {} after {before}", p.pos());
    pull(&feed, 1200).await;
    let p1 = p.pos();
    let peak = pull(&feed, 1000).await;
    let moved = p.pos() - p1;
    assert!((600..=1400).contains(&moved), "moved {moved} ms in 1 s");
    assert!(peak > 4000, "silent: {peak}");
    assert_eq!(p.state().index, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn no_pull_no_progress() {
    let p = start("nopull");
    p.start_tone().await;
    let feed = p.join_discord();
    pull(&feed, 300).await;
    rest(1500).await; // nobody takes the sound: the small buffer fills and waits
    let p0 = p.pos();
    rest(1500).await;
    assert!(p.pos() - p0 < 200, "moved {} ms with nobody listening", p.pos() - p0);
}

#[tokio::test(flavor = "multi_thread")]
async fn back_from_discord_is_paused() {
    let p = start("back");
    p.start_tone().await;
    let feed = p.join_discord();
    pull(&feed, 800).await;
    let at = p.pos();
    p.h.send(Command::PlayInto(None));
    rest(500).await;
    assert!(!p.h.detail.borrow().in_discord);
    assert!(!p.wants());
    assert_eq!(p.state().index, 0);
    assert!(p.pos().abs_diff(at) < 700, "jumped from {at} to {}", p.pos());
    assert!(feed.next_frame().is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn volume_slider_ignored_in_discord() {
    let p = start("volume");
    p.start_tone().await;
    p.h.send(Command::SetVolume(0.2));
    let feed = p.join_discord();
    pull(&feed, 300).await;
    assert!(pull(&feed, 500).await > 4000, "the slider's 20% reached Discord");
    // the slider moving in Discord stays out of it too
    p.h.send(Command::SetVolume(0.1));
    assert!(pull(&feed, 500).await > 4000);
    assert!((p.state().volume - 0.1).abs() < 1e-6);
}

#[tokio::test(flavor = "multi_thread")]
async fn switching_to_discord_is_no_new_play() {
    let mut p = start("noplay");
    p.start_tone().await;
    rest(200).await;
    while p.events.try_recv().is_ok() {}
    let feed = p.join_discord();
    pull(&feed, 500).await;
    assert_eq!(p.state().song.unwrap().id.0, "tone");
    assert_eq!(p.state().index, 0);
    while let Ok(e) = p.events.try_recv() {
        assert!(
            !matches!(e, PlayEvent::SongStarted(_) | PlayEvent::PlayCounted(_)),
            "a new play was counted"
        );
        let _: Option<ListenWrite> = match e {
            PlayEvent::Listen(w) => Some(w),
            _ => None,
        };
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn position_in_discord_follows_what_was_sent() {
    let p = start("follows");
    p.start_tone().await;
    let feed = p.join_discord();
    pull(&feed, 1500).await;
    // every 200 ms of sound sent, the position moves about 200 ms; the player's clock updates in steps of 250 ms
    let mut steps = vec![];
    for _ in 0..8 {
        let a = p.pos();
        pull(&feed, 200).await;
        steps.push(p.pos() as i64 - a as i64);
    }
    let sum: i64 = steps.iter().sum();
    assert!(
        steps.iter().all(|s| (0..=500).contains(s)) && (1000..=2200).contains(&sum),
        "steps {steps:?}"
    );
}

/// A skip in Discord starts the next song's time at 0:00, not where the last one was.
#[tokio::test(flavor = "multi_thread")]
async fn skip_in_discord_starts_at_zero() {
    let p = start("skip");
    p.start_tone().await;
    let feed = p.join_discord();
    pull(&feed, 3000).await;
    assert!(p.pos() > 2000, "first song moved: {}", p.pos());
    p.h.send(Command::Next);
    let mut seen = vec![];
    for _ in 0..10 {
        pull(&feed, 200).await;
        seen.push(p.pos());
    }
    assert!(seen.iter().all(|s| *s < 2500), "after the skip {seen:?}");
    assert_eq!(p.state().index, 1);
}

/// A jump in the app is heard in Discord within moments: the bot doesn't play on from where it was.
#[tokio::test(flavor = "multi_thread")]
async fn seek_in_discord_is_heard() {
    let p = start("seek");
    p.tone("tone", 30, 15);
    let mut s = song("tone");
    s.song.duration_sec = 30;
    p.h.send(Command::PlayList {
        songs: vec![s],
        start: 0,
        from: None,
    });
    wait(|| p.h.state.borrow().playing).await;
    let feed = p.join_discord();
    assert!(pull(&feed, 1500).await > 1000, "loud before the jump");
    p.h.send(Command::Seek(20_000));
    pull(&feed, 400).await;
    assert_eq!(pull(&feed, 600).await, 0, "silent part heard after the jump");
    assert!(
        (19_500..=22_500).contains(&p.pos()),
        "time follows the jump: {}",
        p.pos()
    );
}

/// The bot comes in while the song is still being looked up: once it's found, Discord hears it.
#[tokio::test(flavor = "multi_thread")]
async fn join_while_still_looking_up_is_heard() {
    let p = start("lookup");
    p.tone("slow", 8, 8);
    p.h.send(Command::PlayList {
        songs: vec![song("slow")],
        start: 0,
        from: None,
    });
    let feed = p.join_discord();
    assert!(pull(&feed, 4000).await > 1000, "heard in Discord");
}

/// The bot comes in just after the song started on the speakers: Discord hears it from there.
#[tokio::test(flavor = "multi_thread")]
async fn join_just_after_start_is_heard() {
    let p = start("justafter");
    p.tone("slow", 8, 8);
    p.h.send(Command::PlayList {
        songs: vec![song("slow")],
        start: 0,
        from: None,
    });
    wait(|| p.h.state.borrow().playing).await;
    let feed = p.join_discord();
    assert!(pull(&feed, 3000).await > 1000, "heard in Discord");
}

/// The bot comes in after the engine was handed the song but before it started: Discord still gets the song.
#[tokio::test(flavor = "multi_thread")]
async fn join_while_the_engine_starts_is_heard() {
    let p = start("starting");
    p.tone("slow", 8, 8);
    p.h.send(Command::PlayList {
        songs: vec![song("slow")],
        start: 0,
        from: None,
    });
    rest(1600).await; // the lookup (1.5 s) just finished: the engine is opening it
    let feed = p.join_discord();
    assert!(pull(&feed, 5000).await > 1000, "heard in Discord");
}
