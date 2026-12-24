//! Slow sources, better copies and live sound settings in the player, headless: pulling sound drives time.
use audio::fake::{FakeStreamSource, MemoryPrefs};
use audio::levels::LevelStore;
use audio::player::{PlayerDeps, spawn_player};
use audio::settings::SoundSettings;
use audio::stream::better::BetterCopies;
use audio::stream::http::http_client;
use audio::stream::replay::ReplayStore;
use audio::testutil::TempFolder;
use audio::testutil::{TestServer, sine, wav_sine, write_wav};
use audio::trim::{SmartTrims, TrimStore};
use audio::{BoxFuture, Command, OutputMode, PlayEvent, PlayerDetail, PlayerHandle, PlayerLibrary, SpatialSetting};
use model::{PlayerState, QueueSong, Song, SongId, Stream};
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
    TempFolder::new(&format!("more-{name}"))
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
    source: Arc<FakeStreamSource>,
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
        source,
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

    /// Drives until `f` holds; fails after `wall` of real time.
    async fn until(&mut self, what: &str, wall: Duration, f: impl Fn(&PlayerState, &PlayerDetail) -> bool) {
        let t = Instant::now();
        while !f(&self.state(), &self.detail()) {
            assert!(
                t.elapsed() < wall,
                "timed out waiting for {what}: {:?} {:?}",
                self.state(),
                self.detail()
            );
            self.piece().await;
        }
    }
}

const WAIT: Duration = Duration::from_secs(20);

fn monochrome(p: &P, d: &Path, id: &str, server: &TestServer) {
    tone(d, id, 10);
    p.source.set_slow(id, "monochrome", &server.url("/a.wav"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_lossless_server_goes_on_from_youtube_at_the_same_moment() {
    let d = dir("stall");
    let p = &mut start(&d, sound());
    // 2 s of sound arrive, then the server goes quiet
    let server = TestServer::builder(wav_sine(440.0, 10.0, 8_000, 1, 0.1))
        .chunk_pause_ms(60_000)
        .start();
    monochrome(p, &d, "mono", &server);
    p.play(vec![song("mono", 10)]);
    p.until("sound", WAIT, |s, _| s.playing && s.position_ms >= 1_500).await;
    assert_eq!(p.detail().sound.origin.as_deref(), Some("monochrome"));
    let before = Instant::now();
    p.until("the fall back", WAIT, |_, d| d.sound.fell_back).await;
    assert!(
        before.elapsed() >= Duration::from_secs(3),
        "waited for the stall to be long"
    );
    let held = p.state().position_ms;
    p.until("sound from YouTube", WAIT, |s, d| {
        d.sound.origin.as_deref() == Some("youtube") && s.playing && !s.buffering
    })
    .await;
    p.drive(100).await;
    let at = p.state().position_ms;
    assert!(at.abs_diff(held) <= 300 + 200, "went on at {at}, was at {held}");
    assert!(at >= held.saturating_sub(300), "went on at {at}, was at {held}");
    let coming = p.detail().better_coming;
    assert_eq!(coming.get("mono").map(String::as_str), Some("monochrome"), "{coming:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn no_sound_eight_seconds_after_the_link_falls_back() {
    let d = dir("silent");
    let p = &mut start(&d, sound());
    // the server never answers
    let server = TestServer::builder(wav_sine(440.0, 10.0, 8_000, 1, 0.1))
        .delay_ms(120_000)
        .start();
    monochrome(p, &d, "mono", &server);
    p.play(vec![song("mono", 10)]);
    let t = Instant::now();
    p.until("the fall back", WAIT, |_, d| d.sound.fell_back).await;
    assert!(t.elapsed() >= Duration::from_secs(7), "{:?}", t.elapsed());
    p.until("sound from YouTube", WAIT, |s, d| {
        d.sound.origin.as_deref() == Some("youtube") && s.playing && s.position_ms >= 300
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sound_settings_change_while_playing() {
    let d = dir("live");
    let p = &mut start(&d, sound());
    tone(&d, "long", 12);
    p.play(vec![song("long", 12)]);
    p.until("sound", WAIT, |s, _| s.playing && s.position_ms >= 500).await;
    let mut s = sound();
    s.same_loudness = true;
    s.skip_silence = true;
    s.mono = true;
    s.spatial_on = true;
    s.spatial = SpatialSetting::STRONG;
    p.h.send(Command::SetSound(s));
    p.drive(1_000).await;
    assert!(p.state().playing && p.peak > 1e-3, "it plays on, peak {}", p.peak);
    p.h.send(Command::SetSound(sound()));
    p.drive(1_000).await;
    assert!(p.peak > 1e-3);
    p.until("the end", WAIT, |_, d| d.ended).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn speed_change_keeps_the_heard_position() {
    let d = dir("speed");
    let p = &mut start(&d, sound());
    tone(&d, "long", 20);
    p.play(vec![song("long", 20)]);
    p.until("2 s in", WAIT, |s, _| s.playing && s.position_ms >= 2_000)
        .await;
    let at = p.state().position_ms;
    let mut s = sound();
    s.speed = 1.5;
    p.h.send(Command::SetSound(s));
    tokio::time::sleep(Duration::from_millis(400)).await;
    let now = p.state().position_ms;
    assert!(now.abs_diff(at) <= 60, "the position moved from {at} to {now}");
    p.drive(2_000).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let grown = p.state().position_ms - now;
    assert!(
        (2_400..=3_300).contains(&grown),
        "2 s of sound moved the song {grown} ms"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn position_counts_song_time_with_silence_skipped() {
    let d = dir("silence");
    let mut s = sound();
    s.skip_silence = true;
    let p = &mut start(&d, s);
    // 2 s of tone, 4 s of silence, 2 s of tone
    let mut x = sine(440.0, 2.0, 8_000, 1, 0.1);
    x.extend(vec![0.0; 4 * 8_000]);
    x.extend(sine(440.0, 2.0, 8_000, 1, 0.1));
    let pcm: Vec<i16> = x.iter().map(|v| (v * 32767.0) as i16).collect();
    std::fs::write(d.join("gap.wav"), write_wav(&pcm, 8_000, 1)).unwrap();
    p.play(vec![song("gap", 8)]);
    p.until("sound", WAIT, |s, _| s.playing).await;
    let mut ahead = 0i64;
    let mut last = 0;
    while !p.detail().ended {
        p.piece().await;
        let pos = p.state().position_ms;
        last = last.max(pos);
        ahead = ahead.max(pos as i64 - p.pulled_ms as i64);
        assert!(p.pulled_ms < 30_000, "never ended");
    }
    assert!(p.pulled_ms < 6_000, "the silence was played: {} ms pulled", p.pulled_ms);
    assert!(ahead >= 1_000, "song time ran {ahead} ms ahead of the sound");
    // decode pads the final 1024-frame resampler chunk at 8 kHz (64 ms for an 8 s wav)
    assert!(last <= 8_128, "{last}");
}

#[tokio::test(flavor = "multi_thread")]
async fn smart_shuffle_and_similar_songs_reach_the_queue() {
    let d = dir("smart");
    let p = &mut start(&d, sound());
    p.source
        .set_related((0..6).map(|i| plain(&format!("r{i}"), 10)).collect());
    let list: Vec<QueueSong> = (0..12)
        .map(|i| {
            tone(&d, &format!("s{i}"), 5);
            song(&format!("s{i}"), 5)
        })
        .collect();
    p.play(list);
    p.until("sound", WAIT, |s, _| s.playing).await;
    p.h.send(Command::CycleShuffle);
    p.h.send(Command::CycleShuffle);
    p.until("suggestions", WAIT, |s, d| {
        d.smart && d.suggested.iter().any(|x| *x) && s.queue.len() > 12
    })
    .await;
    assert!(p.source.related_calls() >= 1);

    // one song alone: songs like it are added, asked for once
    let calls = p.source.related_calls();
    tone(&d, "solo", 5);
    p.h.send(Command::SetShuffle(false));
    p.play(vec![song("solo", 5)]);
    p.until("similar songs", WAIT, |s, _| s.queue.len() > 1).await;
    p.drive(500).await;
    assert_eq!(p.source.related_calls(), calls + 1);
    assert_eq!(p.state().queue.len(), 7);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_better_copy_waits_until_its_song_is_not_playing() {
    let d = dir("better");
    let p = &mut start(&d, sound());
    tone(&d, "a", 40);
    tone(&d, "b", 5);
    let server = TestServer::start(vec![7; 2_000]);
    p.source.set_best_rank(3);
    p.source.set_better(vec![Some(Stream {
        url: server.url("/flac"),
        mime: "audio/flac".into(),
        bitrate: None,
        sample_rate: None,
        headers: vec![],
        origin: "monochrome".into(),
        expires_at: None,
    })]);
    p.play(vec![song("a", 40), song("b", 5)]);
    p.until("30 s heard", WAIT, |s, _| s.position_ms >= 31_000).await;
    p.until("the copy to be ready", WAIT, |_, d| d.better_coming.contains_key("a"))
        .await;
    p.drive(500).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let kept = d.join("replay").join("a.monochrome");
    assert!(!kept.exists(), "the song still plays");
    p.h.send(Command::Next);
    p.until("the copy in place", WAIT, |_, _| kept.exists()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_song_played_before_starts_at_its_own_loudness_and_a_new_one_does_not() {
    let d = dir("loudness");
    let mut s = sound();
    s.same_loudness = true;
    let p = &mut start(&d, s);
    tone(&d, "long", 14);
    tone(&d, "other", 14);
    // the tone peaks at 0.1; the most a quiet song is raised is 6 dB, to 0.2
    for (id, until_ms, peak) in [("long", 12_000, 0.1), ("other", 500, 0.1), ("long", 500, 0.2)] {
        p.play(vec![song(id, 14)]);
        p.until("the song", WAIT, |s, _| {
            s.playing && s.queue[s.index].id.0 == id && (300..2_000).contains(&s.position_ms)
        })
        .await;
        assert!((p.peak - peak).abs() < 0.02, "{id} starts at {}, not {peak}", p.peak);
        p.until("enough of it", WAIT, |s, _| s.position_ms >= until_ms).await;
    }
}
