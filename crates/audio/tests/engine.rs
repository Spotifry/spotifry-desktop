//! The engine, headless at 48 kHz on generated songs; pulling from the output stage drives time.
use audio::beats::plain_join;
use audio::dsp::spectrum::SpectrumTap;
use audio::engine::{Engine, EngineCommand, EngineEvent, VoiceDsp, VoiceSource, VoiceSpec};
use audio::output::{Marker, OutputStage, StageShared};
use audio::stream::replay::{Opened, ReplayStore};
use audio::testutil::TempFolder;
use audio::testutil::{TestServer, sine, wav_sine, write_wav};
use audio::{AudioError, TransitionStyle};
use rtrb::RingBuffer;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedReceiver;

const R: u32 = 48_000;
/// Frames the ring holds: a little ahead of what is heard, as on a real device.
const RING_FRAMES: usize = 2048;

struct Rig {
    stage: OutputStage,
    shared: Arc<StageShared>,
    tx: Sender<EngineCommand>,
    events: UnboundedReceiver<EngineEvent>,
    seen: Vec<EngineEvent>,
    pulled: u64,
}

impl Rig {
    fn new() -> Self {
        let (ring, ring_out) = RingBuffer::new(RING_FRAMES * 2);
        let (marks, marks_out) = RingBuffer::<Marker>::new(4096);
        let shared = Arc::new(StageShared::default());
        let (etx, events) = tokio::sync::mpsc::unbounded_channel();
        let tx = Engine::spawn(R, ring, marks, shared.clone(), etx);
        let stage = OutputStage::new(R, ring_out, marks_out, shared.clone(), SpectrumTap::new(R));
        Self {
            stage,
            shared,
            tx,
            events,
            seen: vec![],
            pulled: 0,
        }
    }

    fn send(&self, c: EngineCommand) {
        self.tx.send(c).unwrap();
    }

    /// What the speaker plays for `ms`, in pieces. A piece waits for the engine while it keeps making sound; once it has
    /// made nothing for 300 ms (held, or at the end), the rest of the call is silence without waiting.
    fn pull_ms(&mut self, ms: u64) -> Vec<f32> {
        let mut left = (ms * R as u64 / 1000) as usize;
        let mut out = Vec::with_capacity(left * 2);
        let mut gave_up = false;
        while left > 0 {
            let n = left.min(RING_FRAMES / 2);
            let (mut seen, mut since) = (self.stage.ready_frames(), Instant::now());
            while !gave_up
                && self.stage.ready_frames() < n
                && !self.shared.decoded_all.load(std::sync::atomic::Ordering::Acquire)
                && !self.shared.paused()
            {
                if self.stage.ready_frames() != seen {
                    (seen, since) = (self.stage.ready_frames(), Instant::now());
                }
                gave_up = since.elapsed() > Duration::from_millis(300);
                std::thread::sleep(Duration::from_millis(1));
            }
            let mut piece = vec![0.0; n * 2];
            self.stage.render(&mut piece);
            out.extend_from_slice(&piece);
            left -= n;
            self.pulled += n as u64;
        }
        self.drain();
        out
    }

    fn drain(&mut self) {
        while let Ok(e) = self.events.try_recv() {
            self.seen.push(e);
        }
    }

    fn saw(&mut self, f: impl Fn(&EngineEvent) -> bool) -> bool {
        self.drain();
        self.seen.iter().any(f)
    }

    fn wait_for(&mut self, f: impl Fn(&EngineEvent) -> bool) -> bool {
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until {
            if self.saw(&f) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }
}

fn tmp(name: &str) -> TempFolder {
    TempFolder::new(&format!("engine-{name}"))
}

fn tone_file(dir: &std::path::Path, name: &str, hz: f32, secs: f32) -> PathBuf {
    let p = dir.join(format!("{name}.wav"));
    std::fs::write(&p, wav_sine(hz, secs, R, 2, 0.5)).unwrap();
    p
}

fn spec(voice: u64, path: &std::path::Path, start_ms: u64, end_ms: Option<u64>, whole_ms: u64) -> VoiceSpec {
    VoiceSpec {
        voice,
        source: VoiceSource::File(path.to_path_buf()),
        hint: None,
        start_ms,
        end_ms,
        whole_ms,
        ran_on: false,
        level: None,
    }
}

/// How loud `hz` is in the left channel of `x` (interleaved stereo), as a sine's peak.
fn level_at(x: &[f32], hz: f32) -> f32 {
    let (mut re, mut im) = (0f64, 0f64);
    let n = x.len() / 2;
    for i in 0..n {
        let w = 2.0 * std::f64::consts::PI * hz as f64 * i as f64 / R as f64;
        re += x[2 * i] as f64 * w.cos();
        im += x[2 * i] as f64 * w.sin();
    }
    (2.0 * (re * re + im * im).sqrt() / n as f64) as f32
}

fn frames(ms: f64) -> usize {
    (ms * R as f64 / 1000.0) as usize
}

fn slice(x: &[f32], from_ms: f64, to_ms: f64) -> &[f32] {
    &x[frames(from_ms) * 2..frames(to_ms) * 2]
}

fn loud(f: &[f32]) -> bool {
    f.iter().any(|v| v.abs() > 0.01)
}

#[test]
fn a_voice_plays_from_its_start_to_its_end_and_ends() {
    let dir = tmp("ends");
    let song = tone_file(&dir, "a", 440.0, 4.0);
    let mut rig = Rig::new();
    rig.send(EngineCommand::Load(spec(1, &song, 1000, Some(2500), 4000)));
    let mut first = vec![0.0; 2];
    while rig.stage.ready_frames() == 0 {
        std::thread::sleep(Duration::from_millis(1));
    }
    rig.stage.render(&mut first);
    assert_eq!(rig.shared.position_ms(), 1000);
    let x = rig.pull_ms(2000);
    let last = x.as_chunks::<2>().0.iter().rposition(|c| loud(c)).unwrap();
    let heard_ms = last as f64 * 1000.0 / R as f64;
    assert!((heard_ms - 1500.0).abs() <= 20.0, "{heard_ms}");
    assert!(rig.wait_for(|e| *e == EngineEvent::Ended { voice: 1 }));
    assert!(rig.saw(|e| matches!(e, EngineEvent::Opened { voice: 1, .. })));
}

#[test]
fn the_queued_song_follows_with_no_gap() {
    let dir = tmp("gapless");
    let (a, b) = (tone_file(&dir, "a", 440.0, 1.0), tone_file(&dir, "b", 880.0, 1.0));
    let mut rig = Rig::new();
    rig.send(EngineCommand::Load(spec(1, &a, 0, None, 1000)));
    rig.send(EngineCommand::QueueNext(spec(2, &b, 0, None, 1000)));
    let mut x = vec![];
    let mut switched = None;
    while rig.pulled < frames(2000.0) as u64 {
        x.extend(rig.pull_ms(5));
        if switched.is_none() && rig.shared.heard_voice() == 2 {
            switched = Some(rig.pulled as f64 * 1000.0 / R as f64);
        }
    }
    let mut run = 0;
    let mut longest = 0;
    for f in x.as_chunks::<2>().0.iter() {
        run = if f[0] == 0.0 && f[1] == 0.0 { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    assert!(longest <= frames(2.0), "a gap of {longest} frames");
    let at = switched.unwrap();
    assert!((at - 1000.0).abs() <= 10.0, "switched at {at}");
    assert!(rig.wait_for(|e| *e == EngineEvent::Ended { voice: 1 }));
}

#[test]
fn seek_flushes_and_markers_follow() {
    let dir = tmp("seek");
    let song = tone_file(&dir, "a", 440.0, 6.0);
    let mut rig = Rig::new();
    rig.send(EngineCommand::Load(spec(1, &song, 0, None, 6000)));
    rig.pull_ms(500);
    rig.send(EngineCommand::Seek(4000));
    std::thread::sleep(Duration::from_millis(100));
    rig.pull_ms(100);
    let p = rig.shared.position_ms();
    assert!((4000..=4150).contains(&p), "{p}");
}

#[test]
fn silence_skipping_keeps_song_time_in_the_markers() {
    let dir = tmp("silence");
    let mut x = sine(440.0, 1.0, R, 2, 0.5);
    x.extend(vec![0.0; frames(3000.0) * 2]);
    x.extend(sine(440.0, 1.0, R, 2, 0.5));
    let pcm: Vec<i16> = x.iter().map(|v| (v * 32767.0) as i16).collect();
    let song = dir.join("gap.wav");
    std::fs::write(&song, write_wav(&pcm, R, 2)).unwrap();
    let mut rig = Rig::new();
    rig.send(EngineCommand::Voice(VoiceDsp {
        silence: Some((-50, 80)),
        ..VoiceDsp::default()
    }));
    rig.send(EngineCommand::Load(spec(1, &song, 0, None, 5000)));
    let heard = rig.pull_ms(1300);
    assert!(!loud(slice(&heard, 1100.0, 1290.0)));
    // the second tone starts here: its first 10 ms
    let start = rig.pull_ms(10);
    assert!(loud(&start));
    let p = rig.shared.position_ms();
    assert!((p as i64 - 4010).abs() <= 30, "{p}");
    let rest = rig.pull_ms(990);
    assert!(loud(slice(&rest, 50.0, 940.0)));
    assert!(rig.wait_for(|e| *e == EngineEvent::Ended { voice: 1 }));
}

#[test]
fn speed_two_moves_song_time_twice_as_fast() {
    let dir = tmp("speed");
    let song = tone_file(&dir, "a", 440.0, 4.0);
    let mut rig = Rig::new();
    rig.send(EngineCommand::Voice(VoiceDsp {
        speed: 2.0,
        ..VoiceDsp::default()
    }));
    rig.send(EngineCommand::Load(spec(1, &song, 0, None, 4000)));
    rig.pull_ms(1000);
    let p = rig.shared.position_ms();
    assert!((p as i64 - 2000).abs() <= 40, "{p}");
}

/// Two 8 s tones joined over their last and first 2 s; returns the rig, what was heard, and the old song's last heard
/// position before the new one took over.
fn joined(hz: (f32, f32), let_go_at: Option<u64>) -> (Rig, Vec<f32>, u64) {
    let dir = tmp(&format!("join-{}", hz.0));
    let (a, b) = (tone_file(&dir, "a", hz.0, 8.0), tone_file(&dir, "b", hz.1, 8.0));
    let mut rig = Rig::new();
    rig.send(EngineCommand::Load(spec(1, &a, 0, None, 8000)));
    rig.send(EngineCommand::Join {
        next: spec(2, &b, 0, None, 8000),
        plan: plain_join(8000, 8000, 8000, 2000, 0).unwrap(),
        style: TransitionStyle::Silk,
    });
    let mut x = vec![];
    let mut old_last = 0;
    while rig.pulled < frames(8500.0) as u64 {
        if let_go_at.is_some_and(|t| rig.pulled == frames(t as f64) as u64) {
            rig.send(EngineCommand::LetGo);
        }
        x.extend(rig.pull_ms(10));
        if rig.shared.heard_voice() == 1 {
            old_last = rig.shared.position_ms();
        }
    }
    (rig, x, old_last)
}

#[test]
fn a_join_overlaps_with_equal_power_and_hands_over() {
    let (mut rig, x, old_last) = joined((440.0, 880.0), None);
    assert!((old_last as i64 - 6000).abs() <= 20, "{old_last}");
    assert!(rig.saw(|e| *e == EngineEvent::JoinStarted { voice: 2 }));
    assert!(rig.saw(|e| *e == EngineEvent::JoinDone));
    assert!(level_at(slice(&x, 5800.0, 5900.0), 880.0) < 0.01);
    let both = slice(&x, 6400.0, 6500.0);
    assert!(level_at(both, 440.0) > 0.1 && level_at(both, 880.0) > 0.1);
    let mid = level_at(slice(&x, 6990.0, 7010.0), 440.0) / 0.5;
    let want = std::f32::consts::FRAC_PI_4.cos() * (1.0 - 0.2);
    assert!((mid - want).abs() <= 0.02, "old gain {mid}, want {want}");
    let after = slice(&x, 8100.0, 8400.0);
    assert!(level_at(after, 440.0) < 0.01);
    assert!((level_at(after, 880.0) - 0.5).abs() < 0.02);
    assert_eq!(rig.shared.heard_voice(), 2);
}

#[test]
fn hold_stops_production_until_released() {
    let dir = tmp("hold");
    let song = tone_file(&dir, "a", 440.0, 6.0);
    let mut rig = Rig::new();
    rig.send(EngineCommand::Load(spec(1, &song, 0, None, 6000)));
    rig.send(EngineCommand::HoldAt(Some(3000)));
    let x = rig.pull_ms(3000);
    assert!(x[frames(20.0) * 2..].chunks(frames(5.0) * 2).all(loud));
    let quiet = rig.pull_ms(200);
    assert!(!loud(&quiet));
    rig.send(EngineCommand::HoldAt(None));
    let more = rig.pull_ms(500);
    assert!(loud(slice(&more, 100.0, 500.0)));
    let p = rig.shared.position_ms();
    assert!((3400..=3550).contains(&p), "{p}");
}

#[test]
fn let_go_drops_the_old_voice_in_three_steps() {
    let (mut rig, x, _) = joined((220.0, 330.0), Some(6500));
    for ch in 0..2 {
        let s: Vec<f32> = slice(&x, 5900.0, 7500.0).iter().skip(ch).step_by(2).copied().collect();
        let jump = s.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0f32, f32::max);
        assert!(jump <= 0.05, "a jump of {jump}");
    }
    // the engine is up to a ring ahead of what is heard, so the 150 ms decay ends by 6.7 s
    let after = slice(&x, 6750.0, 7000.0);
    assert!(level_at(after, 220.0) < 0.01, "{}", level_at(after, 220.0));
    assert!((level_at(after, 330.0) - 0.5).abs() < 0.02);
    assert!(rig.saw(|e| *e == EngineEvent::JoinDone));
}

#[test]
fn pause_at_end_pauses_instead_of_moving_on() {
    let dir = tmp("pause-end");
    let (a, b) = (tone_file(&dir, "a", 440.0, 1.0), tone_file(&dir, "b", 880.0, 1.0));
    let mut rig = Rig::new();
    rig.send(EngineCommand::PauseAtEnd(true));
    rig.send(EngineCommand::Load(spec(1, &a, 0, None, 1000)));
    rig.send(EngineCommand::QueueNext(spec(2, &b, 0, None, 1000)));
    let x = rig.pull_ms(1200);
    // the engine pauses within a rest (5 ms) of the end being heard
    let until = Instant::now() + Duration::from_secs(1);
    while !rig.shared.paused() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(rig.shared.paused());
    assert!(!loud(slice(&x, 1005.0, 1200.0)));
    assert!(rig.saw(|e| *e == EngineEvent::Ended { voice: 1 }));
    rig.shared.set_paused(false);
    let next = rig.pull_ms(100);
    assert_eq!(rig.shared.heard_voice(), 2);
    assert!(rig.shared.position_ms() <= 120);
    assert!(level_at(slice(&next, 20.0, 100.0), 880.0) > 0.4);
}

#[test]
fn a_failed_read_reports_failed() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let dir = tmp("failed");
    let body = wav_sine(440.0, 4.0, R, 2, 0.5);
    // a slow server, slower than real time, so the decoder waits more than 200 ms for each piece
    let server = TestServer::builder(body).chunk_pause_ms(300).start();
    let store = ReplayStore::new(
        audio::stream::http::http_client(),
        rt.handle().clone(),
        dir.clone(),
        Arc::new(|| 0),
    );
    let stream = model::Stream {
        url: server.url("/a.wav"),
        mime: "audio/wav".into(),
        bitrate: None,
        sample_rate: None,
        headers: vec![],
        origin: "youtube".into(),
        expires_at: None,
    };
    let Opened::Copy(copy) = store.open("a", "youtube", &stream, false) else {
        panic!("not a copy")
    };
    let mut rig = Rig::new();
    rig.send(EngineCommand::Load(VoiceSpec {
        voice: 1,
        source: VoiceSource::Copy(copy),
        hint: Some("audio/wav".into()),
        start_ms: 0,
        end_ms: None,
        whole_ms: 4000,
        ran_on: false,
        level: None,
    }));
    rig.pull_ms(1000);
    assert!(rig.wait_for(|e| *e
        == EngineEvent::Stalled {
            voice: 1,
            waiting: true
        }));
    store.drop_all();
    // keep pulling: on a busy machine more of the copy may have come in, and the decoder only reads on (and finds the
    // drop) once the device takes what it has
    let failed = |e: &EngineEvent| {
        *e == EngineEvent::Failed {
            voice: 1,
            error: AudioError::Dropped,
        }
    };
    let until = Instant::now() + Duration::from_secs(10);
    while !rig.saw(failed) && Instant::now() < until {
        rig.pull_ms(50);
    }
    assert!(rig.saw(failed));
}
