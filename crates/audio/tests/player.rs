//! The player, headless: pulling sound from the output drives time, as a sound device would.
use audio::fake::{FakeStreamSource, MemoryPrefs};
use audio::levels::LevelStore;
use audio::player::{PlayerDeps, spawn_player};
use audio::settings::SoundSettings;
use audio::stream::better::BetterCopies;
use audio::stream::http::http_client;
use audio::stream::replay::ReplayStore;
use audio::testutil::TempFolder;
use audio::testutil::{TestServer, wav_silence};
use audio::trim::{SmartTrims, TrimStore};
use audio::{BoxFuture, Command, ListenWrite, OutputMode, PlayEvent, PlayerDetail, PlayerHandle, PlayerLibrary, Prefs};
use model::{PlayerState, QueueSong, RepeatMode, Song, SongId, Trim};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;

const RATE: u32 = 48_000;
/// One pull: 20 ms of sound, then a short rest so the player keeps up (about five times real time).
const PIECE_MS: u64 = 20;

/// Files the library has on disk, by song id.
struct Lib(HashMap<String, PathBuf>);

impl PlayerLibrary for Lib {
    fn local_file(&self, song: &Song) -> Option<PathBuf> {
        self.0.get(&song.id.0).cloned()
    }
    fn not_suggested(&self) -> HashSet<String> {
        HashSet::new()
    }
    fn recently_played<'a>(&'a self) -> BoxFuture<'a, HashSet<String>> {
        Box::pin(async { HashSet::new() })
    }
}

struct Setup {
    dir: TempFolder,
    trims: MemoryPrefs,
    smart: MemoryPrefs,
    local: HashMap<String, PathBuf>,
    sound: SoundSettings,
}

impl Setup {
    fn new(name: &str) -> Self {
        let dir = TempFolder::new(&format!("player-{name}"));
        for id in ["t0", "t1", "t2"] {
            write(&dir, id, 1);
        }
        let mut sound = SoundSettings::read(&MemoryPrefs::default());
        sound.same_loudness = false;
        Self {
            dir,
            trims: MemoryPrefs::default(),
            smart: MemoryPrefs::default(),
            local: HashMap::new(),
            sound,
        }
    }

    fn start(self) -> P {
        let source = Arc::new(FakeStreamSource::new(&self.dir));
        self.start_with(source)
    }

    fn start_with(self, source: Arc<FakeStreamSource>) -> P {
        let rt = tokio::runtime::Handle::current();
        let replay = Arc::new(ReplayStore::new(
            http_client(),
            rt.clone(),
            self.dir.join("replay"),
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
            library: Arc::new(Lib(self.local)),
            trims: TrimStore::new(Box::new(self.trims)),
            smart_trims: SmartTrims::new(Box::new(self.smart)),
            levels: LevelStore::new(Box::new(MemoryPrefs::default())),
            replay,
            better,
            buffered_ahead_ms: ahead,
            last_queue_file: Some(self.dir.join("last_queue.json")),
            output: OutputMode::Headless(RATE),
            sound: self.sound,
        };
        let (h, events) = spawn_player(&rt, deps);
        P {
            h,
            events,
            seen: vec![],
            pulled_ms: 0,
            dir: self.dir,
            source,
        }
    }
}

/// `secs` of 8 kHz mono silence as `<dir>/<id>.wav`.
fn write(dir: &Path, id: &str, secs: u32) {
    std::fs::write(dir.join(format!("{id}.wav")), wav_silence(secs, 8_000, 1)).unwrap();
}

fn song(id: &str, secs: u32) -> QueueSong {
    let mut title = id.to_owned();
    title[..1].make_ascii_uppercase();
    QueueSong::from(Song {
        id: SongId(id.into()),
        title,
        artist: "A".into(),
        duration_sec: secs,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    })
}

fn songs(n: usize) -> Vec<QueueSong> {
    (0..n).map(|i| song(&format!("t{i}"), 1)).collect()
}

fn trim(start_ms: u32, end_ms: Option<u32>) -> Trim {
    Trim { start_ms, end_ms }
}

struct P {
    h: PlayerHandle,
    events: UnboundedReceiver<PlayEvent>,
    seen: Vec<PlayEvent>,
    pulled_ms: u64,
    dir: TempFolder,
    source: Arc<FakeStreamSource>,
}

impl P {
    fn cmd(&self, c: Command) {
        self.h.send(c);
    }

    fn state(&self) -> PlayerState {
        self.h.state.borrow().clone()
    }

    fn detail(&self) -> PlayerDetail {
        self.h.detail.borrow().clone()
    }

    /// Lets the player catch up without pulling sound.
    async fn settle(&self) {
        tokio::time::sleep(Duration::from_millis(150)).await;
    }

    /// Pulls `ms` of sound in pieces, giving the player time to act between them.
    async fn drive(&mut self, ms: u64) {
        let out = self.h.headless.clone().unwrap();
        let mut left = ms;
        while left > 0 {
            let n = left.min(PIECE_MS);
            let o = out.clone();
            tokio::task::spawn_blocking(move || o.pull_ms(n)).await.unwrap();
            left -= n;
            self.pulled_ms += n;
            tokio::time::sleep(Duration::from_millis(4)).await;
        }
        while let Ok(e) = self.events.try_recv() {
            self.seen.push(e);
        }
    }

    /// Drives until `f` holds, or fails after 30 s of pulled sound.
    async fn until(&mut self, what: &str, f: impl Fn(&PlayerState, &PlayerDetail) -> bool) {
        let limit = self.pulled_ms + 30_000;
        while !f(&self.state(), &self.detail()) {
            assert!(
                self.pulled_ms < limit,
                "timed out waiting for {what}: {:?} {:?}",
                self.state(),
                self.detail()
            );
            self.drive(PIECE_MS).await;
        }
    }

    async fn until_ended_collect_indices(&mut self) -> Vec<usize> {
        let mut seen = vec![];
        let limit = self.pulled_ms + 30_000;
        loop {
            let (s, d) = (self.state(), self.detail());
            if seen.last() != Some(&s.index) && (s.playing || d.ended) {
                seen.push(s.index);
            }
            if d.ended {
                return seen;
            }
            assert!(self.pulled_ms < limit, "the queue never ended: {s:?} {d:?}");
            self.drive(PIECE_MS).await;
        }
    }

    async fn until_heard(&mut self, ms: u64) {
        self.until("sound to start", |s, _| s.playing && s.position_ms >= ms)
            .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn plays_the_whole_queue_and_ends() {
    let mut p = Setup::new("whole").start();
    p.cmd(Command::PlayList {
        songs: songs(3),
        start: 0,
        from: Some("Test".into()),
    });
    let seen = p.until_ended_collect_indices().await;
    assert_eq!(seen, [0, 1, 2]);
    assert!(!p.state().playing);
    assert_eq!(p.detail().from.as_deref(), Some("Test"));
    assert!(p.detail().ended);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_station_plays_from_its_own_stream_with_no_length() {
    let setup = Setup::new("station");
    let server = TestServer::start(wav_silence(5, 8_000, 1));
    // the app sends a station with no address: the lookup gives it, as it does from the station list
    let source = Arc::new(FakeStreamSource::new(&setup.dir));
    source.set_links("radio:abc", vec![server.url("/live.wav")]);
    let mut p = setup.start_with(source);
    p.cmd(Command::PlayList {
        songs: vec![song("radio:abc", 0)],
        start: 0,
        from: Some("Radio".into()),
    });
    p.until_heard(300).await;
    p.cmd(Command::Seek(3_000));
    p.drive(100).await;
    let s = p.state();
    assert!(s.position_ms < 1_500, "a station can't be jumped in: {}", s.position_ms);
    assert_eq!(s.duration_ms, 0);
    assert_eq!(s.queue[s.index].id.0, "radio:abc");
    assert!(server.requests() >= 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_jump_shows_its_target_until_the_speaker_gets_there() {
    let setup = Setup::new("jump");
    write(&setup.dir, "long", 5);
    let mut p = setup.start();
    p.cmd(Command::PlayList {
        songs: vec![song("long", 5)],
        start: 0,
        from: None,
    });
    p.until_heard(500).await;
    p.cmd(Command::Seek(4_000));
    // the speaker pulls nothing here, so it still holds sound from before the jump
    p.settle().await;
    p.settle().await;
    assert_eq!(
        p.state().position_ms,
        4_000,
        "the bar must not fall back to the old place"
    );
    p.drive(300).await;
    p.settle().await;
    let at = p.state().position_ms;
    assert!((4_000..4_800).contains(&at), "plays on from the jump: {at}");
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_holds_the_place_and_play_goes_on() {
    let setup = Setup::new("pause");
    write(&setup.dir, "long", 5);
    let mut p = setup.start();
    p.cmd(Command::PlayList {
        songs: vec![song("long", 5)],
        start: 0,
        from: None,
    });
    p.until_heard(500).await;
    p.cmd(Command::Pause);
    p.settle().await;
    assert!(!p.detail().wants_play);
    let held = p.state().position_ms;
    p.drive(500).await;
    assert!(p.state().position_ms.abs_diff(held) < 100, "paused, the place holds");
    p.cmd(Command::Toggle);
    p.settle().await;
    assert!(p.detail().wants_play);
    p.until("playing again", |s, _| s.playing && s.position_ms > held + 300)
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn listen_after_the_song_ended_plays_the_asked_part() {
    let setup = Setup::new("listen-ended");
    write(&setup.dir, "short", 3);
    let mut p = setup.start();
    p.cmd(Command::PlayList {
        songs: vec![song("short", 3)],
        start: 0,
        from: None,
    });
    p.until("the end", |_, d| d.ended).await;
    p.cmd(Command::Listen {
        at_ms: 2_000,
        for_ms: Some(500),
    });
    // state and detail publish separately: wait for both, or the fall below sees the old ended state
    p.until("the listen to play", |s, d| {
        s.playing && s.position_ms >= 1 && d.wants_play
    })
    .await;
    let at = p.state().position_ms;
    assert!(at >= 1_900, "starts at the asked point, not at 0: {at}");
    p.until("the listen to stop", |s, d| !d.wants_play && !s.playing).await;
    p.drive(500).await;
    // the shown place follows on the player's slow tick (every 250 ms of real time), which the fast pulls outrun
    tokio::time::sleep(Duration::from_millis(600)).await;
    let at = p.state().position_ms;
    assert!((2_200..2_900).contains(&at), "stops after its part: {at}");
}

#[tokio::test(flavor = "multi_thread")]
async fn next_and_previous_move_through_the_list() {
    let setup = Setup::new("next");
    write(&setup.dir, "long", 6);
    let mut p = setup.start();
    p.cmd(Command::PlayList {
        songs: songs(3),
        start: 0,
        from: None,
    });
    p.until_heard(100).await;
    p.cmd(Command::Next);
    p.until("the second song", |s, _| s.index == 1 && s.playing).await;
    p.cmd(Command::Next);
    p.until("the third song", |s, _| s.index == 2 && s.playing).await;
    p.cmd(Command::Next); // at the end with repeat off: stays
    p.settle().await;
    assert_eq!(p.state().index, 2);
    p.cmd(Command::Previous); // under 3 s in: the song before
    p.until("back to the second song", |s, _| s.index == 1).await;

    p.cmd(Command::PlayList {
        songs: vec![song("t0", 1), song("long", 6)],
        start: 1,
        from: None,
    });
    p.until_heard(3_500).await;
    p.cmd(Command::Previous); // over 3 s in: back to the start of this one
    p.drive(100).await;
    let s = p.state();
    assert_eq!(s.index, 1);
    assert!(s.position_ms < 1_000, "back to the start: {}", s.position_ms);
}

#[tokio::test(flavor = "multi_thread")]
async fn repeat_all_starts_over_and_repeat_one_stays() {
    let mut p = Setup::new("repeat").start();
    p.cmd(Command::SetRepeat(RepeatMode::All));
    p.cmd(Command::PlayList {
        songs: songs(2),
        start: 1,
        from: None,
    });
    p.until_heard(100).await;
    p.until("wrap around to the first song", |s, _| s.index == 0 && s.playing)
        .await;
    p.cmd(Command::SetRepeat(RepeatMode::One));
    p.settle().await;
    assert_eq!(p.state().repeat, RepeatMode::One);
    p.drive(2_500).await;
    assert_eq!(p.state().index, 0);
    assert!(p.detail().wants_play);
    assert!(p.state().playing);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_song_with_no_audio_is_skipped() {
    let mut p = Setup::new("noaudio").start();
    p.cmd(Command::PlayList {
        songs: vec![song("t0", 1), song("bad", 1), song("t2", 1)],
        start: 1,
        from: None,
    });
    p.until("to move past the broken song", |s, _| s.index == 2 && s.playing)
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_song_that_cant_load_says_so_and_the_next_plays() {
    let mut p = Setup::new("cantload").start();
    p.cmd(Command::PlayList {
        songs: vec![song("bad", 1), song("t0", 1)],
        start: 0,
        from: None,
    });
    let mut notice = None;
    for _ in 0..100 {
        notice = p.detail().notice;
        if notice.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(notice.as_deref(), Some("Bad isn't available on YouTube any more."));
    p.until("the next song", |s, d| s.index == 1 && s.playing && d.notice.is_none())
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn when_every_song_fails_it_stops_and_says_so() {
    let mut p = Setup::new("allfail").start();
    p.cmd(Command::PlayList {
        songs: vec![song("bad1", 1), song("bad2", 1), song("bad3", 1)],
        start: 0,
        from: None,
    });
    p.until("the stop", |_, d| {
        d.notice.as_ref().is_some_and(|n| n.starts_with("Nothing will play"))
    })
    .await;
    assert!(!p.detail().wants_play);
    assert_eq!(
        p.detail().notice.as_deref(),
        Some("Nothing will play. Check your connection.")
    );
    p.drive(500).await;
    assert!(p.detail().notice.is_some(), "this notice stays");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stale_link_gets_one_more_try() {
    let setup = Setup::new("stale");
    let source = Arc::new(FakeStreamSource::new(&setup.dir));
    let gone = TestServer::builder(vec![]).status(404).start();
    source.set_links("t0", vec![gone.url("/old")]);
    let mut p = setup.start_with(source);
    p.cmd(Command::PlayList {
        songs: vec![song("t0", 1)],
        start: 0,
        from: None,
    });
    p.until_heard(200).await;
    assert_eq!(p.source.invalidated(), 1);
    assert!(p.detail().notice.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_jump_while_the_song_is_still_starting_is_kept() {
    let setup = Setup::new("slow");
    write(&setup.dir, "slow", 6);
    let mut p = setup.start();
    p.cmd(Command::PlayList {
        songs: vec![song("slow", 6)],
        start: 0,
        from: None,
    });
    tokio::time::sleep(Duration::from_millis(300)).await; // still asking for the link
    p.cmd(Command::Seek(4_000));
    p.until("the song to play", |s, d| s.playing && !d.loading).await;
    p.drive(200).await;
    assert!(p.state().position_ms >= 3_900, "{}", p.state().position_ms);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_trim_plays_only_its_part_and_can_change_while_playing() {
    let mut setup = Setup::new("trim");
    write(&setup.dir, "long", 4);
    setup.trims.put_string("long", Some("1000,2500")); // as a phone backup brings it
    let mut p = setup.start();
    let long = song("long", 4);
    p.cmd(Command::PlayList {
        songs: vec![long.clone(), song("t0", 1)],
        start: 0,
        from: None,
    });
    p.until("the trimmed song", |s, d| s.playing && d.whole_ms > 3_500)
        .await;
    assert_eq!(p.state().duration_ms, 1_500);
    assert!(p.state().position_ms <= 1_500);
    let started = p.pulled_ms;
    p.until("the next song", |s, _| s.index == 1).await;
    let took = p.pulled_ms - started;
    assert!((1_200..2_300).contains(&took), "ended at its trim, not at 4 s: {took}");

    // a new start keeps the song going; a new end with skip moves on
    p.cmd(Command::SetTrim {
        id: long.song.id.clone(),
        trim: None,
        skip: false,
    });
    p.cmd(Command::SkipTo(0));
    p.until("the whole song", |s, _| {
        s.index == 0 && s.playing && s.duration_ms > 3_500
    })
    .await;
    p.cmd(Command::SetTrim {
        id: long.song.id.clone(),
        trim: Some(trim(500, None)),
        skip: false,
    });
    p.settle().await;
    let (s, d) = (p.state(), p.detail());
    assert_eq!(d.trim.as_ref().map(|t| t.start_ms), Some(500));
    assert_eq!(s.duration_ms, d.whole_ms - 500);
    assert_eq!(s.index, 0);
    p.cmd(Command::SetTrim {
        id: long.song.id.clone(),
        trim: Some(trim(500, Some(1_000))),
        skip: true,
    });
    p.until("the next song after End here", |s, _| s.index == 1).await;
    p.cmd(Command::SkipTo(0));
    p.settle().await;
    assert_eq!(p.detail().trim, Some(trim(500, Some(1_000))), "the trim is kept");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_smart_trim_plays_while_on_and_play_the_whole_song_keeps_it_away() {
    let mut setup = Setup::new("smart");
    write(&setup.dir, "long", 4);
    setup.smart.put_string("long", Some("1000,")); // as if it had been looked up
    setup.sound.smart_trim = false;
    let sound = setup.sound.clone();
    let mut p = setup.start();
    let long = song("long", 4);
    let play = |p: &P| {
        p.cmd(Command::PlayList {
            songs: vec![long.clone()],
            start: 0,
            from: None,
        })
    };
    play(&p);
    p.until("the whole song with smart trim off", |s, d| {
        s.playing && d.whole_ms > 3_500
    })
    .await;
    assert_eq!(p.detail().trim, None);
    p.cmd(Command::SetSound(SoundSettings {
        smart_trim: true,
        ..sound
    }));
    play(&p);
    p.until("the smart trim", |s, d| s.playing && d.trim.is_some()).await;
    assert_eq!(p.detail().trim.as_ref().map(|t| t.start_ms), Some(1_000));
    p.cmd(Command::SetTrim {
        id: long.song.id.clone(),
        trim: None,
        skip: false,
    });
    p.settle().await;
    assert_eq!(p.detail().trim, None);
    play(&p);
    p.until_heard(100).await;
    assert_eq!(p.detail().trim, None, "kept away for good");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_queue_comes_back_after_a_restart_paused() {
    let mut p = Setup::new("restart").start();
    p.cmd(Command::PlayList {
        songs: songs(3),
        start: 1,
        from: Some("Saved".into()),
    });
    p.until_heard(100).await;
    // the folder outlives this player: the next one starts from what it saved there
    let dir = std::mem::replace(&mut p.dir, TempFolder::new("restart-spare"));
    drop(p);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(dir.join("last_queue.json").is_file());

    let mut again = Setup::new("restart-2");
    again.dir = dir;
    let p = again.start();
    p.settle().await;
    let (s, d) = (p.state(), p.detail());
    assert_eq!(s.index, 1);
    assert_eq!(s.queue.len(), 3);
    assert_eq!(d.from.as_deref(), Some("Saved"));
    assert!(!d.wants_play, "comes back paused");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_play_is_reported_for_history_and_listens() {
    let setup = Setup::new("history");
    write(&setup.dir, "long", 40);
    let mut p = setup.start();
    p.cmd(Command::PlayList {
        songs: vec![song("long", 40)],
        start: 0,
        from: None,
    });
    let limit = p.pulled_ms + 40_000;
    while !p.seen.iter().any(|e| matches!(e, PlayEvent::PlayCounted(_))) {
        assert!(p.pulled_ms < limit, "no play counted");
        p.drive(200).await;
    }
    assert!(p.pulled_ms >= 29_500, "counted after 30 s heard: {}", p.pulled_ms);
    let started = p
        .seen
        .iter()
        .position(|e| matches!(e, PlayEvent::SongStarted(s) if s.id.0 == "long"))
        .expect("history");
    let listen = p
        .seen
        .iter()
        .position(|e| {
            matches!(e, PlayEvent::Listen(ListenWrite::New { song_id, seconds, .. }) if song_id == "long" && *seconds >= 1)
        })
        .expect("a listen");
    assert!(started < listen);
    assert!(
        p.seen
            .iter()
            .any(|e| matches!(e, PlayEvent::PlayCounted(id) if id.0 == "long"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_quality_label_shows_once_loaded() {
    let mut setup = Setup::new("quality");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    setup.local.insert("flac".into(), fixtures.join("sine.flac"));
    setup.local.insert("webm".into(), fixtures.join("sine.webm"));
    let mut p = setup.start();
    p.cmd(Command::PlayList {
        songs: vec![song("flac", 1)],
        start: 0,
        from: None,
    });
    p.until("the flac label", |_, d| d.quality.is_some()).await;
    assert_eq!(p.detail().quality.as_deref(), Some("Lossless"));
    p.cmd(Command::PlayList {
        songs: vec![song("webm", 1)],
        start: 0,
        from: None,
    });
    p.until("the opus label", |_, d| {
        d.quality.as_deref() != Some("Lossless") && d.quality.is_some()
    })
    .await;
    assert_eq!(p.detail().quality.as_deref(), Some("Opus"));
}

#[tokio::test(start_paused = true)]
async fn notices_clear_themselves_after_six_seconds() {
    let p = Setup::new("notice").start();
    // nothing pulls the sound, so the song after the broken one is never heard and can't clear the line itself
    p.cmd(Command::PlayList {
        songs: vec![song("bad", 1), song("t0", 1)],
        start: 0,
        from: None,
    });
    for _ in 0..100 {
        if p.detail().notice.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(p.detail().notice.is_some());
    tokio::time::sleep(Duration::from_millis(5_800)).await;
    assert!(p.detail().notice.is_some(), "still there before six seconds");
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(p.detail().notice, None);
    let _ = &p.dir;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tried_trim_plays_but_is_not_kept() {
    let setup = Setup::new("try");
    write(&setup.dir, "long", 4);
    let mut p = setup.start();
    let long = song("long", 4);
    let play = |p: &P| {
        p.cmd(Command::PlayList {
            songs: vec![long.clone()],
            start: 0,
            from: None,
        })
    };
    play(&p);
    p.until("the whole song", |s, d| s.playing && d.whole_ms > 3_500).await;
    p.cmd(Command::TryTrim(Some(trim(500, Some(3_000)))));
    p.until("the tried trim", |_, d| d.trim == Some(trim(500, Some(3_000))))
        .await;
    assert_eq!(p.state().index, 0, "a tried end never moves on");
    p.cmd(Command::TryTrim(None));
    p.until("back to the saved one", |_, d| d.trim.is_none()).await;
    p.cmd(Command::TryTrim(Some(trim(500, None))));
    play(&p);
    p.until_heard(100).await;
    assert_eq!(p.detail().trim, None, "nothing was stored");
}
