// Adapted from Mochy Desktop (GPL-3.0), native/src/audio/decode.rs; see licenses/Mochy-Desktop-NOTICE.txt
//! The engine thread: decodes one or two voices, runs each through its own chain (skip silence, speed and pitch, same
//! loudness, the join filter, its gain), and writes the mix into the ring with markers saying which song time it is.

use crate::AudioError;
use crate::beats::JoinPlan;
use crate::decode::{Session, TrackInfo};
use crate::dsp::loudness::gain_for;
use crate::dsp::tempo::Tempo;
use crate::dsp::{Leveler, SilenceSkipper};
use crate::levels::SongLevel;
use crate::output::{Marker, StageShared};
use crate::stream::reader::{FileReader, LiveReader};
use crate::stream::replay::Copy;
use crate::transition::{
    FilterMode, OVERLAP_CUT, SweepFilter, TransitionStyle, fade_gain, pick_style, transition_voices,
};
use rtrb::Producer;
use std::collections::VecDeque;
use std::f64::consts::PI;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use symphonia::core::io::MediaSource;
use tokio::sync::mpsc::UnboundedSender;

/// How long the engine rests when the ring is full or it has nothing to make yet.
const REST: Duration = Duration::from_millis(5);
/// A voice let go fades out over this long (three 50 ms steps in the phone app, one smooth ramp here).
const LET_GO_MS: f64 = 150.0;
/// A hold gives way after this much wall time, so a join that never comes can't stop the song.
const HOLD_LIMIT: Duration = Duration::from_secs(5);
const PROGRESS_MS: f64 = 100.0;
/// A read that waits longer than this is a stall.
const STALL_AFTER_MS: u64 = 200;
/// The join filter is retuned this often (frames).
const BLOCK: usize = 64;

pub enum VoiceSource {
    File(PathBuf),
    Copy(Arc<Copy>),
    Live(LiveReader),
}

/// A song to play. Times are in whole-song ms.
pub struct VoiceSpec {
    pub voice: u64,
    pub source: VoiceSource,
    /// A file extension or MIME type; a file's own extension when None.
    pub hint: Option<String>,
    pub start_ms: u64,
    pub end_ms: Option<u64>,
    pub whole_ms: u64,
    /// The song ran on from the one before, so a plain fade brings it in too.
    pub ran_on: bool,
    /// How loud the song is, when it was measured on an earlier play.
    pub level: Option<SongLevel>,
}

/// The per-song sound settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceDsp {
    pub leveling: bool,
    /// (dB, cut %) when skip silence is on.
    pub silence: Option<(i32, i32)>,
    pub speed: f32,
    pub pitch: i32,
    pub fade_ms: u64,
}

impl Default for VoiceDsp {
    fn default() -> Self {
        Self {
            leveling: false,
            silence: None,
            speed: 1.0,
            pitch: 0,
            fade_ms: 0,
        }
    }
}

pub enum EngineCommand {
    /// Drops everything and plays this.
    Load(VoiceSpec),
    /// Plays right after the current song, with no gap.
    QueueNext(VoiceSpec),
    Unqueue,
    /// Overlaps `next` with the current song as `plan` says.
    Join {
        next: VoiceSpec,
        plan: JoinPlan,
        style: TransitionStyle,
    },
    /// Fades out the voice that is leaving (or drops the one waiting to join).
    LetGo,
    Seek(u64),
    SetEnd(Option<u64>),
    /// The current song makes nothing past this song time until released.
    HoldAt(Option<u64>),
    /// At the end of the song, pause with the next one ready instead of playing on.
    PauseAtEnd(bool),
    Voice(VoiceDsp),
    Stop,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EngineEvent {
    Opened {
        voice: u64,
        info: TrackInfo,
    },
    Progress {
        voice: u64,
        song_ms: u64,
        /// The song's level so far, once enough was heard; None with same loudness off.
        level: Option<SongLevel>,
    },
    /// Its last frame is in the ring.
    Ended {
        voice: u64,
    },
    Failed {
        voice: u64,
        error: AudioError,
    },
    JoinStarted {
        voice: u64,
    },
    JoinDone,
    Stalled {
        voice: u64,
        waiting: bool,
    },
}

/// When the current read began (ms since `start`, plus 1; 0 when not reading), so a watcher can tell a stall.
struct Probe {
    start: Instant,
    since: AtomicU64,
    stalled: AtomicBool,
}

impl Probe {
    fn now(&self) -> u64 {
        self.start.elapsed().as_millis() as u64 + 1
    }
}

/// A network source that reports reads waiting too long.
struct Timed {
    inner: Box<dyn MediaSource>,
    probe: Arc<Probe>,
    voice: u64,
    events: UnboundedSender<EngineEvent>,
}

impl Timed {
    fn wrap(inner: Box<dyn MediaSource>, voice: u64, events: &UnboundedSender<EngineEvent>) -> Box<dyn MediaSource> {
        let probe = Arc::new(Probe {
            start: Instant::now(),
            since: AtomicU64::new(0),
            stalled: AtomicBool::new(false),
        });
        let (weak, ev) = (Arc::downgrade(&probe), events.clone());
        // the read blocks the engine thread, so a stall can only be told from outside it; the watcher ends with the voice
        let _ = std::thread::Builder::new()
            .name("audio-stall".into())
            .spawn(move || watch_stalls(weak, voice, ev));
        Box::new(Self {
            inner,
            probe,
            voice,
            events: events.clone(),
        })
    }

    fn timed<T>(&mut self, f: impl FnOnce(&mut dyn MediaSource) -> std::io::Result<T>) -> std::io::Result<T> {
        self.probe.since.store(self.probe.now(), Ordering::Release);
        let r = f(&mut *self.inner);
        self.probe.since.store(0, Ordering::Release);
        if self.probe.stalled.swap(false, Ordering::AcqRel) {
            let _ = self.events.send(EngineEvent::Stalled {
                voice: self.voice,
                waiting: false,
            });
        }
        r
    }
}

fn watch_stalls(probe: Weak<Probe>, voice: u64, events: UnboundedSender<EngineEvent>) {
    loop {
        std::thread::sleep(Duration::from_millis(50));
        let Some(p) = probe.upgrade() else { return };
        let since = p.since.load(Ordering::Acquire);
        if since > 0 && p.now().saturating_sub(since) > STALL_AFTER_MS && !p.stalled.swap(true, Ordering::AcqRel) {
            let _ = events.send(EngineEvent::Stalled { voice, waiting: true });
        }
    }
}

impl Read for Timed {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.timed(|s| s.read(buf))
    }
}

impl Seek for Timed {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.timed(|s| s.seek(pos))
    }
}

impl MediaSource for Timed {
    fn is_seekable(&self) -> bool {
        self.inner.is_seekable()
    }
    fn byte_len(&self) -> Option<u64> {
        self.inner.byte_len()
    }
}

enum Fill {
    Got,
    /// Stopped at the limit it was given.
    Held,
    Done,
    Failed(AudioError),
}

/// One song being decoded, with its own chain.
struct Voice {
    id: u64,
    session: Session,
    rate: f64,
    start_ms: u64,
    end_ms: Option<u64>,
    whole_ms: u64,
    ran_on: bool,
    /// Song time of the first source frame since the open or the last seek, and source frames read since.
    base_ms: f64,
    read: u64,
    leftover: Vec<f32>,
    source_done: bool,
    skipper: Option<SilenceSkipper>,
    silence: Option<(i32, i32)>,
    /// Where the skipper started: source frames read and frames kept by then; frames it has dropped since.
    skip_from: (u64, u64),
    dropped: u64,
    tempo: Tempo,
    speed: f64,
    leveler: Option<Leveler>,
    /// The song's remembered level, and whether it covers the song.
    level: Option<SongLevel>,
    level_fixed: bool,
    level_db: f64,
    sweep: SweepFilter,
    /// Frames that went into the tempo stage.
    kept: u64,
    /// (kept frame, song ms) where song time jumps (a silence cut); the first is where it began.
    anchors: VecDeque<(f64, f64)>,
    /// Output frame `out_base` is kept frame `k_base`; past it, one output frame is `speed` kept frames.
    k_base: f64,
    out_base: u64,
    out: Vec<f32>,
    /// Output frames handed on so far.
    taken: u64,
    last_progress: f64,
}

impl Voice {
    fn new(id: u64, session: Session, rate: u32, dsp: &VoiceDsp, level: Option<SongLevel>, song_ms: u64) -> Self {
        let mut v = Self {
            id,
            session,
            rate: rate as f64,
            start_ms: 0,
            end_ms: None,
            whole_ms: 0,
            ran_on: false,
            base_ms: 0.0,
            read: 0,
            leftover: vec![],
            source_done: false,
            skipper: None,
            silence: None,
            skip_from: (0, 0),
            dropped: 0,
            tempo: Tempo::new(rate),
            speed: 1.0,
            leveler: None,
            level,
            level_fixed: level.is_some_and(|l| l.covers(song_ms)),
            level_db: level.map_or(0.0, |l| gain_for(l.lufs)),
            sweep: SweepFilter::new(rate),
            kept: 0,
            anchors: VecDeque::from([(0.0, 0.0)]),
            k_base: 0.0,
            out_base: 0,
            out: vec![],
            taken: 0,
            last_progress: 0.0,
        };
        v.set_dsp(dsp);
        v
    }

    fn src_ms(&self) -> f64 {
        self.base_ms + self.read as f64 * 1000.0 / self.rate
    }

    fn frames_until(&self, ms: u64) -> usize {
        ((ms as f64 - self.src_ms()) * self.rate / 1000.0).ceil().max(0.0) as usize
    }

    fn ms_per_frame(&self) -> f64 {
        self.speed * 1000.0 / self.rate
    }

    fn k_at(&self, j: u64) -> f64 {
        self.k_base + j.saturating_sub(self.out_base) as f64 * self.speed
    }

    /// Song time of output frame `j`.
    fn song_at(&self, j: u64) -> f64 {
        let k = self.k_at(j);
        let (ak, ams) = self
            .anchors
            .iter()
            .rev()
            .find(|a| a.0 <= k)
            .or(self.anchors.front())
            .copied()
            .unwrap_or((0.0, self.base_ms));
        ams + (k - ak) * 1000.0 / self.rate
    }

    fn seek(&mut self, ms: u64) {
        let landed = if ms > 0 { self.session.seek(ms) } else { 0 };
        self.base_ms = landed as f64;
        self.read = 0;
        self.leftover.clear();
        self.source_done = false;
        self.tempo.reset();
        if let Some(s) = &mut self.skipper {
            *s = SilenceSkipper::new(self.rate as u32);
            if let Some((db, cut)) = self.silence {
                s.set(db, cut);
            }
        }
        self.skip_from = (0, 0);
        self.dropped = 0;
        self.kept = 0;
        self.anchors = VecDeque::from([(0.0, self.base_ms)]);
        self.out.clear();
        self.k_base = 0.0;
        self.out_base = self.taken;
        self.last_progress = self.base_ms;
    }

    fn set_dsp(&mut self, d: &VoiceDsp) {
        match (d.silence, self.skipper.as_mut()) {
            (Some((db, cut)), Some(s)) => s.set(db, cut),
            (Some((db, cut)), None) => {
                let mut s = SilenceSkipper::new(self.rate as u32);
                s.set(db, cut);
                self.skipper = Some(s);
                self.skip_from = (self.read, self.kept);
                self.dropped = 0;
            }
            (None, Some(_)) => {
                let mut held = vec![];
                if let Some(mut s) = self.skipper.take() {
                    s.flush(&mut held);
                }
                self.chain(&held, false);
            }
            (None, None) => {}
        }
        self.silence = d.silence;
        // the output made so far keeps the speed it was made at
        let produced = self.taken + self.out_frames() as u64;
        self.k_base = self.k_at(produced);
        self.out_base = produced;
        self.tempo.set(d.speed, d.pitch);
        self.speed = self.tempo.ratio();
        match (d.leveling, &self.leveler) {
            (true, None) => {
                self.leveler = Some(Leveler::new(
                    self.rate as u32,
                    self.level,
                    self.level_fixed,
                    self.level_db,
                ))
            }
            (false, Some(l)) => {
                self.level_db = l.gain_db();
                self.leveler = None;
            }
            _ => {}
        }
    }

    /// Decodes until there is new output, the source has no more, or `limit` (song ms) is reached.
    fn fill(&mut self, limit: Option<u64>) -> Fill {
        let before = self.out.len();
        while self.out.len() == before {
            if self.source_done {
                return Fill::Done;
            }
            let mut chunk = if self.leftover.is_empty() {
                match self.session.next_stereo() {
                    Some(c) => c,
                    None if self.session.reader_failed() => return Fill::Failed(AudioError::Dropped),
                    None => {
                        self.finish();
                        continue;
                    }
                }
            } else {
                std::mem::take(&mut self.leftover)
            };
            let frames = chunk.len() / 2;
            let to_end = self.end_ms.map_or(usize::MAX, |e| self.frames_until(e));
            let to_limit = limit.map_or(usize::MAX, |l| self.frames_until(l));
            if to_end == 0 {
                self.finish();
                continue;
            }
            if to_limit == 0 {
                self.leftover = chunk;
                return Fill::Held;
            }
            let n = frames.min(to_end).min(to_limit);
            if n < frames && n < to_end {
                self.leftover = chunk.split_off(n * 2);
            }
            chunk.truncate(n * 2);
            self.source(&chunk);
            self.read += n as u64;
        }
        Fill::Got
    }

    /// Source frames through skip silence, noting where song time jumps.
    fn source(&mut self, x: &[f32]) {
        let Some(s) = self.skipper.as_mut() else {
            self.chain(x, false);
            return;
        };
        let mut kept = vec![];
        let cuts = s.process(x, &mut kept);
        let (read0, kept0) = self.skip_from;
        for (a, b) in cuts {
            let k = (kept0 + a - self.dropped) as f64;
            self.anchors
                .push_back((k, self.base_ms + (read0 + b) as f64 * 1000.0 / self.rate));
            self.dropped += b - a;
        }
        self.chain(&kept, false);
    }

    /// Kept frames through speed and pitch and same loudness, onto `out`.
    fn chain(&mut self, x: &[f32], last: bool) {
        self.kept += (x.len() / 2) as u64;
        let mut y = Vec::with_capacity(x.len());
        self.tempo.process(x, &mut y);
        if last {
            self.tempo.flush(&mut y);
        }
        if let Some(l) = &mut self.leveler {
            l.process(&mut y);
        }
        self.out.extend_from_slice(&y);
    }

    fn finish(&mut self) {
        self.source_done = true;
        let mut held = vec![];
        if let Some(s) = &mut self.skipper {
            s.flush(&mut held);
        }
        self.chain(&held, true);
    }

    /// The next `n` output frames, with the output frame they start at.
    fn take(&mut self, n: usize) -> (u64, Vec<f32>) {
        let j0 = self.taken;
        let x: Vec<f32> = self.out.drain(..n * 2).collect();
        self.taken += n as u64;
        (j0, x)
    }

    /// Forgets the jumps before the next frame to hand on.
    fn prune(&mut self) {
        let k = self.k_at(self.taken);
        while self.anchors.len() > 1 && self.anchors[1].0 <= k {
            self.anchors.pop_front();
        }
    }

    fn out_frames(&self) -> usize {
        self.out.len() / 2
    }
}

/// Something to do once the frames before it are in the ring.
enum Due {
    Event(EngineEvent),
    DecodedAll,
}

/// The ring side: frames waiting to go in, and the markers and events that go with them.
struct Sink {
    rate: u32,
    ring: Producer<f32>,
    marks_ring: Producer<Marker>,
    shared: Arc<StageShared>,
    events: UnboundedSender<EngineEvent>,
    written: u64,
    ready: Vec<f32>,
    marks: VecDeque<Marker>,
    due: VecDeque<(u64, Due)>,
}

impl Sink {
    fn next_frame(&self) -> u64 {
        self.written + (self.ready.len() / 2) as u64
    }

    fn send(&self, e: EngineEvent) {
        let _ = self.events.send(e);
    }

    fn after_written(&mut self, d: Due) {
        self.due.push_back((self.next_frame(), d));
    }

    /// `x` from voice `v`, starting at its output frame `j0`: a marker at its start and after every jump in song time.
    fn emit(&mut self, v: &mut Voice, j0: u64, x: &[f32]) {
        let n = (x.len() / 2) as u64;
        if n == 0 {
            return;
        }
        let at = self.next_frame();
        let ms_per_frame = v.ms_per_frame();
        let mark = |at_frame, song_ms| Marker {
            at_frame,
            voice: v.id,
            song_ms,
            ms_per_frame,
        };
        self.marks.push_back(mark(at, v.song_at(j0)));
        let (k0, k1) = (v.k_at(j0), v.k_at(j0 + n));
        for &(k, ms) in v.anchors.iter().filter(|a| a.0 > k0 && a.0 < k1) {
            self.marks.push_back(mark(at + ((k - k0) / v.speed).round() as u64, ms));
        }
        self.ready.extend_from_slice(x);
        let now = v.song_at(j0 + n);
        v.prune();
        if now - v.last_progress >= PROGRESS_MS {
            v.last_progress = now;
            self.send(EngineEvent::Progress {
                voice: v.id,
                song_ms: now as u64,
                level: v.leveler.as_ref().and_then(Leveler::measured),
            });
        }
    }

    /// Puts what fits in the ring; true when nothing is left waiting.
    fn write(&mut self) -> bool {
        let n = ((self.ring.slots() / 2) * 2).min(self.ready.len());
        if n > 0
            && let Ok(chunk) = self.ring.write_chunk_uninit(n)
        {
            chunk.fill_from_iter(self.ready.drain(..n));
            self.written += (n / 2) as u64;
        }
        // a marker goes in once its first frame has, so a flush never leaves one behind
        while let Some(m) = self.marks.front().filter(|m| m.at_frame < self.written) {
            if self.marks_ring.push(*m).is_err() {
                break;
            }
            self.marks.pop_front();
        }
        while self.due.front().is_some_and(|(f, _)| *f <= self.written) {
            match self.due.pop_front().map(|d| d.1) {
                Some(Due::Event(e)) => self.send(e),
                Some(Due::DecodedAll) => self.shared.set_decoded_all(true),
                None => {}
            }
        }
        self.ready.is_empty()
    }

    /// Drops what isn't heard yet: the ring past what was written, and everything still waiting here.
    fn flush(&mut self) {
        self.ready.clear();
        self.marks.clear();
        self.due.clear();
        self.shared.flush_at(self.written);
        self.shared.set_decoded_all(false);
    }
}

struct PendingJoin {
    next: Voice,
    start_ms: u64,
    length_ms: f64,
    style: TransitionStyle,
}

/// The old voice fading under the new one, which is `cur`.
struct Overlap {
    old: Voice,
    style: TransitionStyle,
    length_ms: f64,
    frames: u64,
    /// The let-go ramp, 1 down to 0.
    let_go: Option<f64>,
}

pub struct Engine {
    sink: Sink,
    cur: Option<Voice>,
    queued: Option<Voice>,
    join: Option<PendingJoin>,
    overlap: Option<Overlap>,
    hold: Option<u64>,
    held_since: Option<Instant>,
    pause_at_end: bool,
    /// Pause once the stage has played up to this frame (the end of the song before).
    pause_at: Option<u64>,
    /// Paused at a song's end: nothing more is made until the player resumes.
    parked: bool,
    dsp: VoiceDsp,
}

impl Engine {
    /// Starts the engine thread at the output's `rate`; it ends when the returned sender is dropped.
    pub fn spawn(
        rate: u32,
        ring: Producer<f32>,
        marks: Producer<Marker>,
        shared: Arc<StageShared>,
        events: UnboundedSender<EngineEvent>,
    ) -> Sender<EngineCommand> {
        let (tx, rx) = std::sync::mpsc::channel();
        let engine = Engine {
            sink: Sink {
                rate,
                ring,
                marks_ring: marks,
                shared,
                events,
                written: 0,
                ready: vec![],
                marks: VecDeque::new(),
                due: VecDeque::new(),
            },
            cur: None,
            queued: None,
            join: None,
            overlap: None,
            hold: None,
            held_since: None,
            pause_at_end: false,
            pause_at: None,
            parked: false,
            dsp: VoiceDsp::default(),
        };
        std::thread::Builder::new()
            .name("audio-engine".into())
            .spawn(move || engine.run(rx))
            .expect("the engine thread starts");
        tx
    }

    fn run(mut self, commands: Receiver<EngineCommand>) {
        loop {
            // idle, it sleeps until told something; busy, it only glances at the mailbox between chunks
            let written_all = self.sink.write();
            let idle = self.cur.is_none() && written_all && self.pause_at.is_none();
            let command = if idle {
                match commands.recv() {
                    Ok(c) => Some(c),
                    Err(_) => return,
                }
            } else {
                match commands.try_recv() {
                    Ok(c) => Some(c),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => return,
                }
            };
            if let Some(c) = command {
                self.obey(c);
                continue;
            }
            if !written_all || self.waiting() {
                std::thread::sleep(REST);
                continue;
            }
            self.produce();
        }
    }

    /// Paused at a song's end, or about to be.
    fn waiting(&mut self) -> bool {
        let s = &self.sink.shared;
        if let Some(f) = self.pause_at {
            if s.consumed() < f {
                return true;
            }
            s.set_paused(true);
            self.pause_at = None;
            self.parked = true;
        }
        self.parked = self.parked && s.paused();
        self.parked
    }

    fn open(&self, spec: VoiceSpec, at_ms: u64) -> Result<Voice, AudioError> {
        let VoiceSpec {
            voice,
            source,
            hint,
            start_ms,
            end_ms,
            whole_ms,
            ran_on,
            level,
        } = spec;
        let events = &self.sink.events;
        let (source, hint): (Box<dyn MediaSource>, Option<String>) = match source {
            VoiceSource::File(p) => {
                let ext = p.extension().and_then(|e| e.to_str()).map(str::to_owned);
                let file = FileReader::open(&p).map_err(|e| AudioError::Io(e.to_string()))?;
                (Box::new(file), hint.or(ext))
            }
            VoiceSource::Copy(c) => (Timed::wrap(Box::new(c.reader()), voice, events), hint),
            VoiceSource::Live(r) => (Timed::wrap(Box::new(r), voice, events), hint),
        };
        let session = Session::open(source, hint.as_deref(), self.sink.rate)?;
        let song_ms = end_ms.or(session.info().duration_ms).unwrap_or(whole_ms);
        let mut v = Voice::new(voice, session, self.sink.rate, &self.dsp, level, song_ms);
        (v.start_ms, v.end_ms, v.whole_ms, v.ran_on) = (start_ms, end_ms, whole_ms, ran_on);
        v.seek(at_ms);
        Ok(v)
    }

    /// Opens a voice and says how it went.
    fn open_told(&self, spec: VoiceSpec, at_ms: u64) -> Option<Voice> {
        let voice = spec.voice;
        match self.open(spec, at_ms) {
            Ok(v) => {
                self.sink.send(EngineEvent::Opened {
                    voice,
                    info: v.session.info().clone(),
                });
                Some(v)
            }
            Err(error) => {
                self.sink.send(EngineEvent::Failed { voice, error });
                None
            }
        }
    }

    fn obey(&mut self, c: EngineCommand) {
        match c {
            EngineCommand::Load(spec) => {
                self.clear();
                let at = spec.start_ms;
                self.cur = self.open_told(spec, at);
                if self.cur.is_none() {
                    self.sink.shared.set_decoded_all(true);
                }
            }
            EngineCommand::QueueNext(spec) => {
                let at = spec.start_ms;
                self.queued = self.open_told(spec, at);
            }
            EngineCommand::Unqueue => self.queued = None,
            EngineCommand::Join { next, plan, style } => {
                let at = plan.cue_ms.max(0) as u64 + next.start_ms;
                self.queued = None;
                self.hold = None;
                self.held_since = None;
                self.join = self.open_told(next, at).map(|next| PendingJoin {
                    next,
                    start_ms: plan.start_ms.max(0) as u64,
                    length_ms: plan.length_ms.max(1) as f64,
                    style: pick_style(style, plan.on_beat, plan.length_ms),
                });
            }
            EngineCommand::LetGo => match &mut self.overlap {
                Some(o) => {
                    o.let_go.get_or_insert(1.0);
                }
                None => self.join = None,
            },
            EngineCommand::Seek(ms) => {
                self.sink.flush();
                if self.overlap.take().is_some() {
                    self.sink.send(EngineEvent::JoinDone);
                }
                self.pause_at = None;
                self.parked = false;
                self.held_since = None;
                if let Some(v) = &mut self.cur {
                    v.seek(ms);
                    v.sweep.set(FilterMode::Off, 0.0);
                }
            }
            EngineCommand::SetEnd(end) => {
                if let Some(v) = &mut self.cur {
                    v.end_ms = end;
                }
            }
            EngineCommand::HoldAt(at) => {
                self.hold = at;
                self.held_since = None;
            }
            EngineCommand::PauseAtEnd(on) => self.pause_at_end = on,
            EngineCommand::Voice(d) => {
                self.dsp = d;
                let voices = [
                    self.cur.as_mut(),
                    self.queued.as_mut(),
                    self.join.as_mut().map(|j| &mut j.next),
                    self.overlap.as_mut().map(|o| &mut o.old),
                ];
                for v in voices.into_iter().flatten() {
                    v.set_dsp(&d);
                }
            }
            EngineCommand::Stop => self.clear(),
        }
    }

    fn clear(&mut self) {
        self.sink.flush();
        self.cur = None;
        self.queued = None;
        self.join = None;
        self.overlap = None;
        self.hold = None;
        self.held_since = None;
        self.pause_at = None;
        self.parked = false;
    }

    fn produce(&mut self) {
        if self.overlap.is_some() {
            self.produce_overlap();
            return;
        }
        let Some(cur) = self.cur.as_mut() else { return };
        let join_at = self.join.as_ref().map(|j| j.start_ms);
        let limit = match (self.hold, join_at) {
            (Some(h), Some(j)) => Some(h.min(j)),
            (h, j) => h.or(j),
        };
        match cur.fill(limit) {
            Fill::Got => {
                let (j0, mut x) = cur.take(cur.out_frames());
                let fade = self.dsp.fade_ms as i64;
                if fade > 0 {
                    let kept_len = cur.end_ms.unwrap_or(cur.whole_ms).saturating_sub(cur.start_ms) as i64;
                    let (s0, step) = (cur.song_at(j0), cur.ms_per_frame());
                    for (i, f) in x.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                        let pos = (s0 + i as f64 * step) as i64 - cur.start_ms as i64;
                        let g = fade_gain(pos, kept_len, fade, cur.ran_on);
                        f[0] *= g;
                        f[1] *= g;
                    }
                }
                self.sink.emit(cur, j0, &x);
            }
            Fill::Held if join_at.is_some_and(|j| cur.src_ms() >= j as f64 - 0.5) => self.start_overlap(),
            Fill::Held => {
                if self.held_since.get_or_insert_with(Instant::now).elapsed() >= HOLD_LIMIT {
                    self.hold = None;
                    self.held_since = None;
                } else {
                    std::thread::sleep(REST);
                }
            }
            Fill::Done => self.next_song(),
            Fill::Failed(error) => {
                self.sink.send(EngineEvent::Failed { voice: cur.id, error });
                self.cur = None;
                self.join = None;
                self.hold = None;
                self.sink.after_written(Due::DecodedAll);
            }
        }
    }

    /// The current song has given all it has.
    fn next_song(&mut self) {
        let Some(old) = self.cur.take() else { return };
        self.hold = None;
        self.held_since = None;
        if let Some(j) = self.join.take() {
            // it ended before the join was due: the next song just starts, as a join that is over at once
            self.sink
                .after_written(Due::Event(EngineEvent::JoinStarted { voice: j.next.id }));
            self.sink.after_written(Due::Event(EngineEvent::JoinDone));
            self.cur = Some(j.next);
            return;
        }
        self.sink
            .after_written(Due::Event(EngineEvent::Ended { voice: old.id }));
        let Some(mut next) = self.queued.take() else {
            self.sink.after_written(Due::DecodedAll);
            return;
        };
        if let Some(l) = &old.leveler
            && next.leveler.is_some()
            && next.level.is_none()
        {
            // a song not heard before starts at the loudness this one ended with, so a quiet pair doesn't swell
            next.leveler = Some(Leveler::new(self.sink.rate, None, false, l.gain_db()));
        }
        if self.pause_at_end {
            self.pause_at_end = false;
            self.pause_at = Some(self.sink.next_frame());
        }
        self.cur = Some(next);
    }

    fn start_overlap(&mut self) {
        let (Some(j), Some(old)) = (self.join.take(), self.cur.take()) else {
            return;
        };
        self.sink
            .after_written(Due::Event(EngineEvent::JoinStarted { voice: j.next.id }));
        self.hold = None;
        self.held_since = None;
        self.overlap = Some(Overlap {
            old,
            style: j.style,
            length_ms: j.length_ms,
            frames: 0,
            let_go: None,
        });
        self.cur = Some(j.next);
    }

    fn end_overlap(&mut self) {
        self.overlap = None;
        if let Some(c) = &mut self.cur {
            c.sweep.set(FilterMode::Off, 0.0);
        }
        self.sink.after_written(Due::Event(EngineEvent::JoinDone));
    }

    fn produce_overlap(&mut self) {
        let (Some(o), Some(cur)) = (self.overlap.as_mut(), self.cur.as_mut()) else {
            self.overlap = None;
            return;
        };
        let old_state = if o.old.out.is_empty() {
            o.old.fill(None)
        } else {
            Fill::Got
        };
        if !matches!(old_state, Fill::Got) {
            self.end_overlap();
            return;
        }
        let new_state = if cur.out.is_empty() { cur.fill(None) } else { Fill::Got };
        match new_state {
            Fill::Got => {}
            Fill::Failed(error) => {
                // the new song broke as it came in: the old one carries on alone
                self.sink.send(EngineEvent::Failed { voice: cur.id, error });
                self.cur = self.overlap.take().map(|o| o.old);
                return;
            }
            Fill::Held | Fill::Done => {
                self.end_overlap();
                return;
            }
        }
        let n = o.old.out_frames().min(cur.out_frames());
        let (_, mut a) = o.old.take(n);
        let (jn, mut b) = cur.take(n);
        let per_frame = cur.ms_per_frame() / o.length_ms;
        let let_go_step = 1000.0 / (LET_GO_MS * self.sink.rate as f64);
        let mut f = 0.0;
        for (block, (xa, xb)) in a.chunks_mut(BLOCK * 2).zip(b.chunks_mut(BLOCK * 2)).enumerate() {
            let at = o.frames + (block * BLOCK) as u64;
            let (vo, vn) = transition_voices(o.style, (at as f64 * per_frame).min(1.0) as f32);
            o.old.sweep.set(vo.mode, vo.hz);
            cur.sweep.set(vn.mode, vn.hz);
            o.old.sweep.process(xa);
            cur.sweep.process(xb);
            for (i, (fa, fb)) in xa
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .zip(xb.as_chunks::<2>().0.iter())
                .enumerate()
            {
                f = ((at + i as u64) as f64 * per_frame).min(1.0);
                let cut = 1.0 - OVERLAP_CUT as f64 * (f * PI).sin();
                let (mut go, mut gn) = ((f * PI / 2.0).cos() * cut, (f * PI / 2.0).sin() * cut);
                if let Some(l) = &mut o.let_go {
                    // the new song comes up to full as the old one leaves
                    go *= *l;
                    gn += (1.0 - gn) * (1.0 - *l);
                    *l = (*l - let_go_step).max(0.0);
                }
                fa[0] = (fa[0] as f64 * go + fb[0] as f64 * gn) as f32;
                fa[1] = (fa[1] as f64 * go + fb[1] as f64 * gn) as f32;
            }
        }
        o.frames += n as u64;
        let over = f >= 1.0 || o.let_go.is_some_and(|l| l <= 0.0);
        self.sink.emit(cur, jn, &a);
        if over {
            self.end_overlap();
        }
    }
}
