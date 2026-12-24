//! The player: its public types, and the actor that runs the queue, loading, failures and state on the shared runtime.

pub mod join;
pub mod last_queue;
pub mod listen;
pub mod order;
pub mod queue;

use crate::AudioError;
use crate::beats::JoinPlan;
use crate::decode::TrackInfo;
use crate::dsp::FineTuneSetting;
use crate::dsp::spectrum::SpectrumTap;
use crate::engine::{Engine, EngineCommand, EngineEvent, VoiceDsp, VoiceSource, VoiceSpec};
use crate::eq::EqDesignInput;
use crate::levels::{LevelStore, SongLevel};
use crate::output::device::Output;
use crate::output::{
    DEVICE_CHECK, Marker, MixSettings, OUTPUT_GIVE_UP, OUTPUT_RETRY, OutputStage, OutputWatch, PICKED_CHECK,
    SPEAKER_SILENT, SoundOutput, StageShared, default_device_id,
    discord::{DiscordFeed, HeadlessOut},
    has_device, headphones_left,
};
use crate::quality::quality_label;
use crate::settings::SoundSettings;
use crate::sleep::{SleepAction, SleepCommand, SleepState, SleepTimer};
use crate::sound_path::{AudioFormat, SoundReport, origin_of};
use crate::source::{PlayerLibrary, ResolveOptions, SourceError, StreamSource, is_radio_id};
use crate::stream::better::{BetterCopies, StallWatch};
use crate::stream::http::http_client;
use crate::stream::reader::LiveReader;
use crate::stream::replay::{Copy, Opened, ReplayStore};
use crate::transition::pick_style;
use crate::trim::{SmartTrims, TrimExt, TrimStore, trim_for};
use join::{Ask, Grids, JOIN_LEAD_MS, JoinStage, LOOK_BEFORE_END_MS, MIN_LEFT_MS, Readable, pair_key};
use last_queue::LastQueue;
use listen::{FailureTracker, LISTEN_MS, ListenTracker, ListenWrite, PlayCounter};
use model::{QueueSong, Song, Trim};
use queue::{Queue, RemoveResult, ShuffleChange};
use rtrb::RingBuffer;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    PlayList {
        songs: Vec<model::QueueSong>,
        start: usize,
        from: Option<String>,
    },
    ShuffleList {
        songs: Vec<model::QueueSong>,
        from: Option<String>,
    },
    Toggle,
    Pause,
    Resume,
    Next,
    Previous,
    Seek(u64),
    SkipTo(usize),
    Stop,
    CycleShuffle,
    CycleRepeat,
    SetShuffle(bool),
    SetRepeat(model::RepeatMode),
    PlayNext(Vec<model::QueueSong>),
    AddToQueue(Vec<model::QueueSong>),
    Remove {
        index: usize,
        id: model::SongId,
    },
    Insert {
        index: usize,
        song: model::QueueSong,
        upcoming: Option<Vec<usize>>,
    },
    /// Places after the playing song, 1 = next.
    Move {
        from: usize,
        to: usize,
    },
    SetTrim {
        id: model::SongId,
        trim: Option<model::Trim>,
        skip: bool,
    },
    /// The Trim dialog's unsaved trim on the playing song, so Listen plays it; nothing is stored. `None` goes back to
    /// the saved one.
    TryTrim(Option<model::Trim>),
    /// The Trim sheet's play button, in whole-song ms.
    Listen {
        at_ms: u64,
        for_ms: Option<u64>,
    },
    /// 0..1, slider position (cubic to gain).
    SetVolume(f32),
    SetSound(SoundSettings),
    /// `None` follows the system default.
    SetOutputDevice(Option<String>),
    Sleep(SleepCommand),
    /// `Some`: sound goes to the bot; `None`: back to the speakers, paused.
    PlayInto(Option<DiscordFeed>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerDetail {
    pub wants_play: bool,
    pub ended: bool,
    pub failed: bool,
    /// wants && buffering && !failed
    pub loading: bool,
    pub smart: bool,
    pub order: Option<Vec<usize>>,
    pub from: Option<String>,
    /// Per queue index.
    pub suggested: Vec<bool>,
    pub trim: Option<model::Trim>,
    pub whole_ms: u64,
    pub quality: Option<String>,
    pub on_air: Option<String>,
    pub notice: Option<String>,
    pub sound: SoundReport,
    pub output: Option<SoundOutput>,
    pub in_discord: bool,
    pub sleep: SleepState,
    pub sleep_left_ms: Option<u64>,
    /// Song id -> origin.
    pub better_coming: HashMap<String, String>,
}

pub enum PlayEvent {
    /// History: upsert song + record play time (never for radio).
    SongStarted(model::Song),
    /// Listens table insert/update.
    Listen(ListenWrite),
    /// Heard 30 s: plays +1.
    PlayCounted(model::SongId),
}

pub enum OutputMode {
    Device(Option<String>),
    /// Headless(rate): tests and CI.
    Headless(u32),
}

#[derive(Clone)]
pub struct PlayerHandle {
    pub commands: mpsc::UnboundedSender<Command>,
    pub state: watch::Receiver<model::PlayerState>,
    pub detail: watch::Receiver<PlayerDetail>,
    /// ms in the kept part (trim start = 0), 4 updates a second.
    pub position: watch::Receiver<u64>,
    pub spectrum: SpectrumTap,
    pub headless: Option<HeadlessOut>,
}

impl PlayerHandle {
    /// Ignores a closed channel.
    pub fn send(&self, c: Command) {
        let _ = self.commands.send(c);
    }
}

/// The number `last_queue.json` keeps for a repeat mode.
pub fn repeat_number(r: model::RepeatMode) -> i32 {
    match r {
        model::RepeatMode::Off => 0,
        model::RepeatMode::One => 1,
        model::RepeatMode::All => 2,
    }
}

pub fn repeat_from_number(n: i32) -> model::RepeatMode {
    match n {
        1 => model::RepeatMode::One,
        2 => model::RepeatMode::All,
        _ => model::RepeatMode::Off,
    }
}

/// A resolved stream of this type is a DASH playlist; the source hands over its sound as plain FLAC bytes.
const DASH_MIME: &str = "application/dash+xml";
const TICK: Duration = Duration::from_millis(50);
/// Position, listens, plays and the sleep timer run every fifth tick (250 ms).
const SLOW_EVERY: u32 = 5;
/// A notice goes away by itself after this long, unless it is one that stays.
/// How long a jump shows its target while the speaker still plays sound from before it.
const SEEK_HOLD: Duration = Duration::from_secs(10);
/// How near the target the speaker must be for the jump to count as heard.
const SEEK_NEAR_MS: u64 = 1_500;
const NOTICE_FOR: Duration = Duration::from_secs(6);
/// The saved queue is written this often while music plays, so a crash loses little.
const SAVE_EVERY: Duration = Duration::from_secs(10);
/// Previous later than this into a song starts it over instead.
const RESTART_AFTER_MS: u64 = 3_000;
/// Sound changes this close to a song's end wait for the next song, so the end doesn't jump.
const SOUND_WAIT_MS: u64 = 2_000;
/// The output went short of sound this long: the song is buffering.
const STARVED_MS: u64 = 200;
/// The smart trim lookup holds a song's start up to this long.
const SMART_TRIM_WAIT: Duration = Duration::from_secs(2);
const NOTHING_PLAYS: &str = "Nothing will play. Check your connection.";

pub struct PlayerDeps {
    pub source: Arc<dyn StreamSource>,
    pub library: Arc<dyn PlayerLibrary>,
    pub trims: TrimStore,
    pub smart_trims: SmartTrims,
    pub levels: LevelStore,
    pub replay: Arc<ReplayStore>,
    pub better: Arc<BetterCopies>,
    /// Shared with `BetterCopies`.
    pub buffered_ahead_ms: Arc<AtomicU64>,
    /// `<data>/last_queue.json`.
    pub last_queue_file: Option<PathBuf>,
    pub output: OutputMode,
    /// The starting settings.
    pub sound: SoundSettings,
}

/// What the loading tasks need.
struct Ctx {
    source: Arc<dyn StreamSource>,
    library: Arc<dyn PlayerLibrary>,
    smart_trims: Arc<SmartTrims>,
    replay: Arc<ReplayStore>,
    better: Arc<BetterCopies>,
    client: reqwest::Client,
    grids: Grids,
}

/// Where a song's sound comes from, besides the sound itself.
#[derive(Default)]
struct Meta {
    origin: Option<String>,
    bitrate_bps: Option<f64>,
    /// A station's "now playing" titles.
    titles: Option<watch::Receiver<Option<String>>>,
    /// The sound again, for reading its beats.
    readable: Option<Readable>,
    /// Copied as it plays from a server that isn't YouTube: watched for stalls, and offered as the better copy on a fall back.
    slow: Option<model::Stream>,
    /// The copy being read, to tell how much is ready ahead.
    copy: Option<Arc<Copy>>,
}

struct Found {
    source: VoiceSource,
    hint: Option<String>,
    meta: Meta,
}

/// What the player's own tasks report back.
enum Internal {
    Ready {
        voice: u64,
        found: Found,
    },
    NoSource {
        voice: u64,
        gone: bool,
    },
    NextReady {
        after: u64,
        index: usize,
        found: Found,
    },
    Suggestions(Vec<Song>),
    Similar(Vec<Song>),
    Shuffled(Vec<QueueSong>, Option<String>),
    /// The join for the pair `key`, with the next song's sound; None when they can't join.
    Planned {
        key: String,
        index: usize,
        trim: Option<Trim>,
        planned: Option<(JoinPlan, Found)>,
    },
}

/// The song the engine plays right after this one, with no gap.
struct Queued {
    voice: u64,
    index: usize,
    id: String,
    meta: Meta,
    info: Option<TrackInfo>,
}

/// How long nothing plays before the sound output rests.
const OUTPUT_REST: Duration = Duration::from_secs(5);

/// A sound device being followed: reopened when lost, silent, or when the default moves.
struct DeviceOut {
    output: Option<Output>,
    picked: Option<String>,
    failing_since: Option<Instant>,
    retry_at: Instant,
    beats: u64,
    beats_at: Instant,
    // since when nothing has wanted to play, for resting the stream
    idle_since: Option<Instant>,
    checked_default: Instant,
    checked_picked: Instant,
}

/// A ring, an engine on it, and the stage that plays it, at `rate`.
fn rig(
    rate: u32,
    spectrum: &SpectrumTap,
    events: &mpsc::UnboundedSender<EngineEvent>,
) -> (OutputStage, Arc<StageShared>, std::sync::mpsc::Sender<EngineCommand>) {
    // a quarter second ahead of the speaker: enough to ride out a slow open, little enough to react quickly
    let frames = rate as usize / 4;
    let (ring, ring_out) = RingBuffer::new(frames * 2);
    let (marks, marks_out) = RingBuffer::<Marker>::new(4096);
    let shared = Arc::new(StageShared::default());
    let engine = Engine::spawn(rate, ring, marks, shared.clone(), events.clone());
    let stage = OutputStage::new(rate, ring_out, marks_out, shared.clone(), spectrum.clone());
    (stage, shared, engine)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// `now_ms` plus however far tokio's clock ran ahead of the real one (paused test time), so a paused test clock
/// moves the sleep timer too. Taken inside the player's runtime.
fn sleep_clock() -> impl Fn() -> i64 + Send + 'static {
    let (real, tokio_start) = (std::time::Instant::now(), Instant::now());
    move || {
        let ahead = Instant::now()
            .duration_since(tokio_start)
            .saturating_sub(real.elapsed());
        now_ms() + ahead.as_millis() as i64
    }
}

/// The song's sound: a station's own stream, a file of the listener's, a kept copy, or the stream looked up and copied
/// as it plays. `alongside`: the song before is still heard. `kept_only`: only what is already on disk.
/// `prefer`: only that source ("youtube" after a slow one let go).
async fn find_source(
    ctx: &Ctx,
    qs: &QueueSong,
    alongside: bool,
    kept_only: bool,
    prefer: Option<&str>,
) -> Result<Found, SourceError> {
    let song = &qs.song;
    let id = song.id.0.clone();
    if is_radio_id(&id) {
        // a station picked from the list carries no address: the lookup knows it from the list, or asks online
        let url = match qs.stream_url.clone() {
            Some(u) => u,
            None => ctx.source.resolve(song, ResolveOptions::default()).await?.url,
        };
        let client = ctx.client.clone();
        let (reader, titles) = tokio::task::spawn_blocking(move || LiveReader::open(&client, &url))
            .await
            .map_err(|e| SourceError::Other(e.to_string()))?
            .map_err(|e| SourceError::Network(e.to_string()))?;
        return Ok(Found {
            source: VoiceSource::Live(reader),
            hint: None,
            meta: Meta {
                titles: Some(titles),
                ..Meta::default()
            },
        });
    }
    if let Some(path) = ctx.library.local_file(song) {
        return Ok(Found {
            source: VoiceSource::File(path),
            hint: None,
            meta: Meta {
                origin: origin_of(&id, true, None),
                ..Meta::default()
            },
        });
    }
    let (better, replay, key) = (ctx.better.clone(), ctx.replay.clone(), id.clone());
    let kept = tokio::task::spawn_blocking(move || {
        better.install_before_play(&key);
        replay.best(&key, alongside)
    })
    .await
    .ok()
    .flatten();
    if let Some((path, origin)) = kept {
        return Ok(Found {
            meta: Meta {
                origin: Some(origin),
                bitrate_bps: file_bitrate(&path, song.duration_sec),
                ..Meta::default()
            },
            source: VoiceSource::File(path),
            hint: None,
        });
    }
    if kept_only {
        return Err(SourceError::Other("not on disk yet".into()));
    }
    let opts = ResolveOptions {
        patient: alongside,
        prefer: prefer.map(str::to_owned),
        ..ResolveOptions::default()
    };
    let stream = ctx.source.resolve(song, opts).await?;
    let mut meta = Meta {
        origin: Some(stream.origin.clone()),
        bitrate_bps: stream.bitrate.map(|k| f64::from(k) * 1000.0),
        ..Meta::default()
    };
    // a plain path (a test source, an add-on with files on disk) plays as it is
    if !stream.url.starts_with("http") {
        return Ok(Found {
            source: VoiceSource::File(PathBuf::from(&stream.url)),
            hint: Some(stream.mime),
            meta,
        });
    }
    let dash = stream.mime == DASH_MIME;
    let opened = if dash {
        let bytes = ctx
            .source
            .dash_bytes(&stream)
            .ok_or_else(|| SourceError::Other("no sound in the DASH playlist".into()))?;
        ctx.replay.open_dash(&id, &stream.origin, bytes)
    } else {
        ctx.replay.open(&id, &stream.origin, &stream, alongside)
    };
    let source = match opened {
        Opened::Kept(p) => {
            meta.bitrate_bps = file_bitrate(&p, song.duration_sec).or(meta.bitrate_bps);
            VoiceSource::File(p)
        }
        Opened::Copy(c) => {
            meta.slow = (stream.origin != "youtube").then(|| stream.clone());
            meta.copy = Some(c.clone());
            VoiceSource::Copy(c)
        }
    };
    Ok(Found {
        source,
        hint: Some(if dash { "flac".into() } else { stream.mime }),
        meta,
    })
}

/// A kept file's bitrate from its size and the song's length.
fn file_bitrate(path: &std::path::Path, secs: u32) -> Option<f64> {
    let size = std::fs::metadata(path).ok()?.len();
    (secs > 0 && size > 0).then(|| size as f64 * 8.0 / f64::from(secs))
}

struct Actor {
    ctx: Arc<Ctx>,
    trims: TrimStore,
    levels: LevelStore,
    /// The playing song's level as measured so far, with its id and origin: a new list replaces the queue before this is saved.
    level: Option<(String, Option<String>, SongLevel)>,
    q: Queue,
    engine: std::sync::mpsc::Sender<EngineCommand>,
    engine_tx: mpsc::UnboundedSender<EngineEvent>,
    shared: Arc<StageShared>,
    rate: u32,
    host: Option<String>,
    device: Option<DeviceOut>,
    /// Set while the Discord bot pulls the sound; the device is closed meanwhile.
    feed: Option<DiscordFeed>,
    /// Headless only: the stage nobody pulls after leaving Discord, kept so the engine has somewhere to write.
    parked: Option<OutputStage>,
    spectrum: SpectrumTap,
    output_watch: Option<watch::Receiver<Option<SoundOutput>>>,
    output_seen: Option<SoundOutput>,
    coming: watch::Receiver<HashMap<String, String>>,
    internal: mpsc::UnboundedSender<Internal>,
    events: mpsc::UnboundedSender<PlayEvent>,
    /// The voice the playing song is heard through; voices only ever count up.
    voice: u64,
    last_voice: u64,
    /// A voice was asked for this song (not so for a queue just restored).
    started: bool,
    loaded: bool,
    failed: bool,
    ended: bool,
    wants: bool,
    /// The song already got its one more try.
    retried: bool,
    /// The song's new song has been heard, so notices about the one before can go.
    heard: bool,
    /// Where to start, in the kept part, while the song is still loading.
    pending_start: u64,
    sent_start: u64,
    /// A jump's target in whole-song ms, until the speaker plays from there or the hold runs out.
    seek_hold: Option<(u64, Instant)>,
    shown_pos: u64,
    trim: Option<Trim>,
    whole_ms: u64,
    ran_on: bool,
    info: Option<TrackInfo>,
    meta: Meta,
    /// Set while the playing song comes from a slow server.
    watch: Option<StallWatch>,
    /// The song went on from YouTube because its server was too slow.
    fell_back: bool,
    ahead: Arc<AtomicU64>,
    queued: Option<Queued>,
    join: JoinStage,
    /// The song the engine joins in, until it starts.
    joining: Option<Queued>,
    join_task: Option<tokio::task::AbortHandle>,
    load_task: Option<tokio::task::AbortHandle>,
    next_task: Option<tokio::task::AbortHandle>,
    notice: Option<String>,
    /// None while a notice stays until something plays.
    notice_until: Option<Instant>,
    /// Pause once the heard position (whole song) reaches this.
    listen_until: Option<u64>,
    sound: SoundSettings,
    sound_waiting: bool,
    volume: f32,
    listens: ListenTracker,
    counter: PlayCounter,
    failures: FailureTracker,
    sleep: SleepTimer,
    consumed_at: u64,
    last_queue_file: Option<PathBuf>,
    saved_at: Instant,
    state_tx: watch::Sender<model::PlayerState>,
    detail_tx: watch::Sender<PlayerDetail>,
    pos_tx: watch::Sender<u64>,
}

/// Starts the player on `rt`. It runs until every `PlayerHandle` is dropped, saving the queue on the way out.
pub fn spawn_player(
    rt: &tokio::runtime::Handle,
    deps: PlayerDeps,
) -> (PlayerHandle, mpsc::UnboundedReceiver<PlayEvent>) {
    let _guard = rt.enter();
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let (events, events_rx) = mpsc::unbounded_channel();
    let (engine_tx, engine_rx) = mpsc::unbounded_channel();
    let (internal, internal_rx) = mpsc::unbounded_channel();
    let spectrum = SpectrumTap::default();
    let (rate, picked) = match deps.output {
        OutputMode::Headless(rate) => (rate, None),
        OutputMode::Device(picked) => (48_000, Some(picked)),
    };
    let (stage, shared, engine) = rig(rate, &spectrum, &engine_tx);
    // with a device, this first stage stands in until the device opens
    let headless = picked.is_none().then(|| HeadlessOut::new(stage));
    let now = Instant::now();
    let (state_tx, state_rx) = watch::channel(model::PlayerState::default());
    let (detail_tx, detail_rx) = watch::channel(PlayerDetail::default());
    let (pos_tx, pos_rx) = watch::channel(0);
    let mut a = Actor {
        ctx: Arc::new(Ctx {
            source: deps.source,
            library: deps.library,
            smart_trims: Arc::new(deps.smart_trims),
            replay: deps.replay,
            client: http_client(),
            better: deps.better.clone(),
            grids: Grids::default(),
        }),
        trims: deps.trims,
        levels: deps.levels,
        level: None,
        q: Queue::default(),
        engine,
        engine_tx,
        shared,
        rate,
        host: None,
        device: picked.as_ref().map(|p| DeviceOut {
            output: None,
            picked: p.clone(),
            failing_since: None,
            retry_at: now,
            beats: 0,
            beats_at: now,
            idle_since: None,
            checked_default: now,
            checked_picked: now,
        }),
        feed: None,
        parked: None,
        spectrum: spectrum.clone(),
        output_watch: picked.is_some().then(|| OutputWatch::spawn(rt)),
        output_seen: None,
        coming: deps.better.coming(),
        internal,
        events,
        voice: 0,
        last_voice: 0,
        started: false,
        loaded: false,
        failed: false,
        ended: false,
        wants: false,
        retried: false,
        heard: false,
        pending_start: 0,
        sent_start: 0,
        seek_hold: None,
        shown_pos: 0,
        trim: None,
        whole_ms: 0,
        ran_on: false,
        info: None,
        meta: Meta::default(),
        watch: None,
        fell_back: false,
        ahead: deps.buffered_ahead_ms,
        queued: None,
        join: JoinStage::Watching,
        joining: None,
        join_task: None,
        load_task: None,
        next_task: None,
        notice: None,
        notice_until: None,
        listen_until: None,
        sound: deps.sound,
        sound_waiting: false,
        volume: 1.0,
        listens: ListenTracker::new(now_ms),
        counter: PlayCounter::new(LISTEN_MS),
        failures: FailureTracker::new(),
        sleep: SleepTimer::new(sleep_clock()),
        consumed_at: 0,
        last_queue_file: deps.last_queue_file,
        saved_at: now,
        state_tx,
        detail_tx,
        pos_tx,
    };
    a.restore();
    a.apply_sound();
    if a.device.is_some() {
        a.open_device();
    }
    a.publish();
    rt.spawn(a.run(cmd_rx, engine_rx, internal_rx));
    let handle = PlayerHandle {
        commands: cmd_tx,
        state: state_rx,
        detail: detail_rx,
        position: pos_rx,
        spectrum,
        headless,
    };
    (handle, events_rx)
}

impl Actor {
    async fn run(
        mut self,
        mut commands: mpsc::UnboundedReceiver<Command>,
        mut engine_rx: mpsc::UnboundedReceiver<EngineEvent>,
        mut internal_rx: mpsc::UnboundedReceiver<Internal>,
    ) {
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut n = 0u32;
        loop {
            tokio::select! {
                c = commands.recv() => match c {
                    Some(c) => self.command(c),
                    None => break,
                },
                Some(e) = engine_rx.recv() => self.engine_event(e),
                Some(m) = internal_rx.recv() => self.internal(m),
                _ = tick.tick() => {
                    n = n.wrapping_add(1);
                    self.tick(n.is_multiple_of(SLOW_EVERY));
                }
            }
            self.publish();
        }
        self.save_level();
        self.save_queue();
        self.send(EngineCommand::Stop);
    }

    fn send(&self, c: EngineCommand) {
        let _ = self.engine.send(c);
    }

    fn emit(&self, e: PlayEvent) {
        let _ = self.events.send(e);
    }

    fn current(&self) -> Option<&QueueSong> {
        self.q.current()
    }

    fn is_radio(&self) -> bool {
        self.current().is_some_and(|s| is_radio_id(&s.song.id.0))
    }

    fn trim_start(&self) -> u64 {
        self.trim.as_ref().map_or(0, |t| u64::from(t.start_ms))
    }

    /// Length of the part that plays.
    fn kept_ms(&self) -> u64 {
        match &self.trim {
            Some(t) => u64::from(t.kept_ms(self.whole_ms.min(u64::from(u32::MAX)) as u32)),
            None => self.whole_ms,
        }
    }

    fn trim_of(&self, song: &Song) -> Option<Trim> {
        if is_radio_id(&song.id.0) {
            return None;
        }
        trim_for(
            self.trims.get(&song.id),
            self.ctx.smart_trims.get(&song.id),
            self.sound.smart_trim,
        )
    }

    fn level_of(&self, song: &Song, meta: &Meta) -> Option<SongLevel> {
        self.levels.get(&song.id.0, meta.origin.as_deref())
    }

    fn save_level(&mut self) {
        if let Some((id, origin, level)) = self.level.take() {
            self.levels.offer(&id, origin.as_deref(), level);
        }
    }

    /// The heard position in the kept part.
    fn position(&self) -> u64 {
        if self.seek_hold.is_some() {
            self.pending_start
        } else if self.loaded && self.shared.heard_voice() == self.voice {
            self.shared.position_ms().saturating_sub(self.trim_start())
        } else {
            self.pending_start
        }
    }

    fn buffering(&self) -> bool {
        self.started && !self.ended && !self.failed && (!self.loaded || self.shared.starved_ms() > STARVED_MS)
    }

    fn say(&mut self, text: String) {
        self.notice = Some(text);
        self.notice_until = Some(Instant::now() + NOTICE_FOR);
    }

    // ---- commands ----

    fn command(&mut self, c: Command) {
        match c {
            Command::PlayList { songs, start, from } => {
                if songs.is_empty() {
                    return;
                }
                self.q.play_list(songs, start, from);
                self.wants = true;
                self.load(self.q.index, true);
            }
            Command::ShuffleList { songs, from } => {
                let (library, tx) = (self.ctx.library.clone(), self.internal.clone());
                tokio::spawn(async move {
                    let recent = library.recently_played().await;
                    let songs = order::spread_shuffle_songs(songs, &recent, &mut rand::rng());
                    let _ = tx.send(Internal::Shuffled(songs, from));
                });
            }
            Command::Toggle if self.wants => self.pause(),
            Command::Toggle | Command::Resume => self.resume(),
            Command::Pause => self.pause(),
            Command::Next => {
                if let Some(n) = self.q.next_index(false) {
                    self.load(n, true);
                }
            }
            Command::Previous => {
                if self.position() > RESTART_AFTER_MS {
                    self.seek(0);
                } else if let Some(p) = self.q.previous_index() {
                    self.load(p, true);
                } else {
                    self.seek(0);
                }
            }
            Command::Seek(ms) => self.seek(ms),
            Command::SkipTo(i) => {
                if i < self.q.songs.len() {
                    self.wants = true;
                    self.load(i, true);
                }
            }
            Command::Stop => self.stop(),
            Command::CycleShuffle => {
                if self.q.cycle_shuffle(&mut rand::rng()) == ShuffleChange::Smart {
                    self.fill_suggestions();
                }
                self.queue_changed();
            }
            Command::SetShuffle(on) => {
                if on != self.q.shuffle {
                    if on {
                        self.q.shuffle = true;
                        self.q.order = self.q.new_order(&mut rand::rng());
                    } else {
                        self.q.shuffle = false;
                        self.q.smart = false;
                        self.q.drop_suggestions();
                    }
                    self.queue_changed();
                }
            }
            Command::CycleRepeat => {
                self.q.cycle_repeat();
                self.queue_changed();
            }
            Command::SetRepeat(r) => {
                self.q.repeat = r;
                self.queue_changed();
            }
            Command::PlayNext(songs) => {
                if self.q.play_next(songs) {
                    self.wants = true;
                    self.load(0, true);
                } else {
                    self.queue_changed();
                }
            }
            Command::AddToQueue(songs) => {
                if self.q.add_to_queue(songs) {
                    self.wants = true;
                    self.load(0, true);
                } else {
                    self.queue_changed();
                }
            }
            Command::Remove { index, id } => match self.q.remove(index, &id) {
                RemoveResult::PlayingRemoved { next } => self.load(next, true),
                RemoveResult::Empty => self.stop(),
                RemoveResult::Gone => self.queue_changed(),
                RemoveResult::NotFound => {}
            },
            Command::Insert { index, song, upcoming } => {
                self.q.insert(index, song, upcoming);
                self.queue_changed();
            }
            Command::Move { from, to } => {
                self.q.move_up_next(from, to);
                self.queue_changed();
            }
            Command::SetTrim { id, trim, skip } => self.set_trim(id, trim, skip),
            Command::TryTrim(trim) => self.try_trim(trim),
            Command::Listen { at_ms, for_ms } => {
                let at = at_ms.saturating_sub(self.trim_start());
                let reloads = self.started && (self.ended || self.failed);
                self.seek(at);
                self.resume();
                if reloads {
                    // resume reloaded the finished song from 0
                    self.seek(at);
                }
                self.listen_until = for_ms.map(|f| at_ms + f);
            }
            Command::SetVolume(v) => {
                self.volume = v.clamp(0.0, 1.0);
                self.shared.set_volume(self.out_volume());
            }
            Command::SetSound(s) => self.set_sound(s),
            Command::SetOutputDevice(d) => {
                if let Some(dev) = &mut self.device {
                    dev.picked = d;
                    self.reopen_device(false);
                }
            }
            Command::Sleep(c) => self.sleep_command(c),
            Command::PlayInto(feed) => self.play_into(feed),
        }
    }

    fn pause(&mut self) {
        self.wants = false;
        self.listen_until = None;
        self.shared.set_paused(true);
    }

    fn resume(&mut self) {
        if self.q.songs.is_empty() {
            return;
        }
        self.wants = true;
        if self.ended || self.failed || !self.started {
            // a queue just restored starts where it was; a finished one starts its song over
            let at = if self.started { 0 } else { self.pending_start };
            self.load(self.q.index, true);
            self.pending_start = at;
            self.shown_pos = at;
            return;
        }
        if self.is_radio() && self.loaded {
            // a paused station is rejoined live, not where it stopped
            self.start_voice();
        }
        self.shared.set_paused(false);
    }

    fn seek(&mut self, ms: u64) {
        if self.is_radio() || self.current().is_none() {
            return;
        }
        self.let_go();
        let kept = self.kept_ms();
        let ms = if kept > 0 { ms.min(kept.saturating_sub(1)) } else { ms };
        self.pending_start = ms;
        self.shown_pos = ms;
        self.pos_tx.send_if_modified(|p| std::mem::replace(p, ms) != ms);
        if self.loaded {
            self.send(EngineCommand::Seek(self.trim_start() + ms));
            self.sent_start = ms;
            self.seek_hold = Some((self.trim_start() + ms, Instant::now() + SEEK_HOLD));
        }
    }

    fn stop(&mut self) {
        let (repeat, shuffle) = (self.q.repeat, self.q.shuffle);
        self.q = Queue {
            repeat,
            shuffle,
            ..Queue::default()
        };
        self.abort_tasks();
        self.queued = None;
        self.forget_join();
        self.last_voice += 1;
        self.voice = self.last_voice;
        self.send(EngineCommand::Stop);
        self.pause();
        (self.started, self.loaded, self.ended, self.failed) = (false, false, false, false);
        (self.info, self.meta, self.trim) = (None, Meta::default(), None);
        (self.whole_ms, self.pending_start, self.shown_pos) = (0, 0, 0);
        if let Some(w) = self.listens.moved(None, true) {
            self.emit(PlayEvent::Listen(w));
        }
        self.save_queue();
    }

    /// The queue, its order or a mode changed: the song queued next may be another now.
    fn queue_changed(&mut self) {
        let want = self.q.next_index(true);
        let still = match (&mut self.queued, want) {
            (Some(q), Some(w)) if self.q.songs[w].song.id.0 == q.id => {
                q.index = w;
                true
            }
            (None, _) => true,
            _ => false,
        };
        if !still {
            self.drop_queued();
        }
        if self.queued.is_none() && self.loaded && !self.ended {
            self.after_open();
        }
        self.save_queue();
    }

    fn set_trim(&mut self, id: model::SongId, trim: Option<Trim>, skip: bool) {
        self.let_go();
        self.trims.set(&id, trim);
        if trim.is_none() {
            // "Play the whole song": no smart trim for it either, for good
            self.ctx.smart_trims.turn_off(&id);
        }
        if self.queued.as_ref().is_some_and(|q| q.id == id.0) {
            self.drop_queued();
            self.queue_changed();
        }
        let Some(song) = self.current().map(|s| s.song.clone()).filter(|s| s.id == id) else {
            return;
        };
        let trim = self.trim_of(&song);
        self.use_trim(trim, skip, true);
    }

    fn try_trim(&mut self, trim: Option<Trim>) {
        let Some(song) = self.current().map(|s| s.song.clone()) else {
            return;
        };
        if is_radio_id(&song.id.0) {
            return;
        }
        self.let_go();
        let trim = trim.or_else(|| self.trim_of(&song));
        self.use_trim(trim, false, false);
    }

    /// Plays the current song with `trim`. Past its new end the song moves on when `moves_on`, else goes to the start.
    fn use_trim(&mut self, trim: Option<Trim>, skip: bool, moves_on: bool) {
        let heard = self.trim_start() + self.position();
        self.trim = trim;
        let (start, end) = (
            self.trim_start(),
            self.trim.as_ref().and_then(|t| t.end_ms).map(u64::from),
        );
        let past = end.is_some_and(|e| e <= heard);
        if skip || (past && moves_on) {
            match self.q.next_index(false) {
                Some(n) => self.load(n, true),
                None => {
                    self.pause();
                    self.seek(0);
                }
            }
            return;
        }
        if self.loaded {
            self.send(EngineCommand::SetEnd(end));
            if heard < start || past {
                self.send(EngineCommand::Seek(start));
            }
        }
        self.shown_pos = if past { 0 } else { heard.saturating_sub(start) };
    }

    fn set_sound(&mut self, s: SoundSettings) {
        self.sound = s;
        let left = self.kept_ms().saturating_sub(self.position());
        if self.loaded && !self.is_radio() && self.kept_ms() > 0 && left < SOUND_WAIT_MS {
            self.sound_waiting = true;
        } else {
            self.apply_sound();
        }
    }

    fn apply_sound(&mut self) {
        let s = &self.sound;
        self.send(EngineCommand::Voice(VoiceDsp {
            leveling: s.same_loudness,
            silence: s.skip_silence.then_some((s.silence_db, s.silence_cut)),
            speed: s.speed,
            pitch: s.pitch,
            fade_ms: u64::from(s.fade_seconds) * 1000,
        }));
        // comparing: the equalizer and tuning step aside so the difference can be heard
        self.shared.set_mix(MixSettings {
            eq: (s.eq_on && !s.compare).then(|| EqDesignInput::new(s.eq_levels_mb, s.eq_shape)),
            mono: s.mono,
            spatial: s.spatial_on.then_some(s.spatial),
            tune: (!s.compare && s.tune != FineTuneSetting::neutral()).then_some(s.tune),
        });
    }

    fn sleep_command(&mut self, c: SleepCommand) {
        match c {
            SleepCommand::Minutes(m) => {
                self.sleep.start(m);
                self.send(EngineCommand::PauseAtEnd(false));
            }
            SleepCommand::EndOfSong => {
                self.sleep.start_end_of_song();
                self.send(EngineCommand::PauseAtEnd(true));
            }
            SleepCommand::Off => {
                self.sleep.off();
                self.send(EngineCommand::PauseAtEnd(false));
            }
        }
        self.shared.set_sleep_gain(self.sleep.gain());
    }

    // ---- loading ----

    fn load(&mut self, i: usize, by_listener: bool) {
        self.enter(i, by_listener);
        self.start_voice();
    }

    /// Song `i` is now the playing one: everything about the one before is let go, and history hears of it.
    fn enter(&mut self, i: usize, by_listener: bool) {
        self.save_level();
        self.q.move_to(i);
        let Some(qs) = self.current().cloned() else { return };
        let radio = is_radio_id(&qs.song.id.0);
        (
            self.started,
            self.loaded,
            self.failed,
            self.ended,
            self.retried,
            self.heard,
        ) = (true, false, false, false, false, false);
        (self.info, self.meta, self.listen_until) = (None, Meta::default(), None);
        (self.watch, self.fell_back) = (None, false);
        (self.pending_start, self.sent_start, self.shown_pos) = (0, 0, 0);
        self.seek_hold = None;
        self.whole_ms = u64::from(qs.song.duration_sec) * 1000;
        self.trim = self.trim_of(&qs.song);
        self.ran_on = !by_listener && self.sound.fade_seconds > 0 && !radio;
        let id = (!radio).then_some(qs.song.id.0.as_str());
        if let Some(w) = self.listens.moved(id, by_listener) {
            self.emit(PlayEvent::Listen(w));
        }
        if !radio {
            self.emit(PlayEvent::SongStarted(qs.song.clone()));
        }
        self.counter.restart(id);
        if self.sound_waiting {
            self.sound_waiting = false;
            self.apply_sound();
        }
        let busy: HashSet<String> = std::iter::once(qs.song.id.0.clone())
            .chain(self.q.next_index(true).map(|n| self.q.songs[n].song.id.0.clone()))
            .collect();
        self.ctx.better.upgrade_when_free(busy);
        self.fill_suggestions();
        self.append_similar();
        self.save_queue();
    }

    fn abort_tasks(&mut self) {
        for t in [self.load_task.take(), self.next_task.take()].into_iter().flatten() {
            t.abort();
        }
    }

    fn drop_queued(&mut self) {
        if let Some(t) = self.next_task.take() {
            t.abort();
        }
        if self.queued.take().is_some() {
            self.send(EngineCommand::Unqueue);
        }
    }

    /// A new voice for the playing song: its sound is looked up, then the engine plays it from `pending_start`.
    fn start_voice(&mut self) {
        self.save_level();
        let Some(qs) = self.current().cloned() else { return };
        self.abort_tasks();
        self.queued = None;
        // the Stop below drops any join in the engine too
        self.forget_join();
        self.last_voice += 1;
        self.voice = self.last_voice;
        self.loaded = false;
        // the song before stops now, not when the new one is found
        self.send(EngineCommand::Stop);
        let (ctx, tx, voice, smart) = (
            self.ctx.clone(),
            self.internal.clone(),
            self.voice,
            self.sound.smart_trim,
        );
        let prefer = self.fell_back.then_some("youtube");
        let task = tokio::spawn(async move {
            if smart {
                let _ = tokio::time::timeout(SMART_TRIM_WAIT, ctx.smart_trims.look_up(&qs.song, &*ctx.source)).await;
            }
            let m = match find_source(&ctx, &qs, false, false, prefer).await {
                Ok(found) => Internal::Ready { voice, found },
                Err(e) => Internal::NoSource {
                    voice,
                    gone: matches!(e, SourceError::Gone),
                },
            };
            let _ = tx.send(m);
        });
        self.load_task = Some(task.abort_handle());
    }

    /// The playing song is open: the next one is looked up and queued to follow with no gap.
    fn after_open(&mut self) {
        if self.is_radio() {
            return;
        }
        let Some(n) = self.q.next_index(true) else { return };
        let next = self.q.songs[n].clone();
        if !is_radio_id(&next.song.id.0) {
            self.ctx.source.prefetch(&next.song);
        }
        // with a fade the next song comes in as a join (Task 04.24)
        if self.sound.fade_seconds > 0 {
            return;
        }
        if self.sleep.pause_at_end() {
            self.send(EngineCommand::PauseAtEnd(true));
        }
        // the same song again (repeat one) can't be copied twice at once: only a whole copy is queued
        let kept_only = n == self.q.index;
        let (ctx, tx, after, smart) = (
            self.ctx.clone(),
            self.internal.clone(),
            self.voice,
            self.sound.smart_trim,
        );
        if let Some(t) = self.next_task.take() {
            t.abort();
        }
        let task = tokio::spawn(async move {
            if smart {
                let _ = tokio::time::timeout(SMART_TRIM_WAIT, ctx.smart_trims.look_up(&next.song, &*ctx.source)).await;
            }
            if let Ok(found) = find_source(&ctx, &next, true, kept_only, None).await {
                let _ = tx.send(Internal::NextReady { after, index: n, found });
            }
        });
        self.next_task = Some(task.abort_handle());
    }

    fn internal(&mut self, m: Internal) {
        match m {
            Internal::Ready { voice, found } if voice == self.voice => {
                let Some(song) = self.current().map(|s| s.song.clone()) else {
                    return;
                };
                // a smart trim may have come in while it was looked up
                self.trim = self.trim_of(&song);
                self.meta = found.meta;
                self.watch_slow();
                self.meta.readable = Readable::of(&found.source, &found.hint);
                self.sent_start = self.pending_start;
                let _ = self.shared.take_ended();
                self.send(EngineCommand::Load(VoiceSpec {
                    voice,
                    source: found.source,
                    hint: found.hint,
                    start_ms: self.trim_start() + self.pending_start,
                    end_ms: self.trim.as_ref().and_then(|t| t.end_ms).map(u64::from),
                    whole_ms: self.whole_ms,
                    ran_on: self.ran_on,
                    level: self.level_of(&song, &self.meta),
                }));
                self.shared.set_paused(!self.wants);
            }
            Internal::NoSource { voice, gone } if voice == self.voice => self.on_failed(gone),
            Internal::NextReady { after, index, found } => {
                let fits = after == self.voice
                    && self.queued.is_none()
                    && self.sound.fade_seconds == 0
                    && self.q.next_index(true) == Some(index);
                if !fits {
                    return;
                }
                let song = self.q.songs[index].song.clone();
                let trim = self.trim_of(&song);
                self.last_voice += 1;
                let voice = self.last_voice;
                self.send(EngineCommand::QueueNext(VoiceSpec {
                    voice,
                    source: found.source,
                    hint: found.hint,
                    start_ms: trim.as_ref().map_or(0, |t| u64::from(t.start_ms)),
                    end_ms: trim.as_ref().and_then(|t| t.end_ms).map(u64::from),
                    whole_ms: u64::from(song.duration_sec) * 1000,
                    ran_on: false,
                    level: self.level_of(&song, &found.meta),
                }));
                self.queued = Some(Queued {
                    voice,
                    index,
                    id: song.id.0,
                    meta: found.meta,
                    info: None,
                });
            }
            Internal::Suggestions(found) => {
                let not = self.ctx.library.not_suggested();
                if self.q.add_suggestions(found, &not, &mut rand::rng()) {
                    self.queue_changed();
                }
            }
            Internal::Similar(found) => {
                if self.q.append_similar(found) {
                    self.queue_changed();
                }
            }
            Internal::Shuffled(songs, from) => {
                if !songs.is_empty() {
                    self.q.play_list(songs, 0, from);
                    self.wants = true;
                    self.load(0, true);
                }
            }
            Internal::Planned {
                key,
                index,
                trim,
                planned,
            } => self.planned(key, index, trim, planned),
            Internal::Ready { .. } | Internal::NoSource { .. } => {}
        }
    }

    /// Smart shuffle wants more suggestions: songs like the playing one and the next two.
    fn fill_suggestions(&mut self) {
        let Some(seeds) = self.q.suggestion_seeds() else { return };
        let songs: Vec<Song> = seeds.iter().map(|&i| self.q.songs[i].song.clone()).collect();
        let (source, tx) = (self.ctx.source.clone(), self.internal.clone());
        tokio::spawn(async move {
            let mut found = vec![];
            for s in &songs {
                found.extend(source.related(s).await.unwrap_or_default());
            }
            let _ = tx.send(Internal::Suggestions(found));
        });
    }

    /// Near the end of the queue: songs like the last one.
    fn append_similar(&mut self) {
        let Some(id) = self.q.needs_similar() else { return };
        let Some(song) = self.q.songs.iter().find(|s| s.song.id == id).map(|s| s.song.clone()) else {
            return;
        };
        let (source, tx) = (self.ctx.source.clone(), self.internal.clone());
        tokio::spawn(async move {
            if let Ok(found) = source.related(&song).await {
                let _ = tx.send(Internal::Similar(found));
            }
        });
    }

    // ---- engine ----

    fn engine_event(&mut self, e: EngineEvent) {
        match e {
            EngineEvent::Opened { voice, info } if voice == self.voice => {
                if !self.loaded {
                    self.opened(info);
                }
            }
            EngineEvent::Opened { voice, info } => {
                let waiting = [self.queued.as_mut(), self.joining.as_mut()];
                if let Some(q) = waiting.into_iter().flatten().find(|q| q.voice == voice) {
                    q.info = Some(info);
                }
            }
            EngineEvent::Failed { voice, .. } if voice == self.voice => self.on_failed(false),
            EngineEvent::Failed { voice, .. } => {
                // the next song couldn't open: it is tried again, the usual way, when its turn comes
                if self.queued.as_ref().is_some_and(|q| q.voice == voice) {
                    self.queued = None;
                }
                // the song joining in couldn't open: this one ends as it would without joins
                if self.joining.as_ref().is_some_and(|q| q.voice == voice) {
                    self.joining = None;
                    if let JoinStage::Waiting(key, _) = &self.join {
                        self.join = JoinStage::Done(key.clone());
                    }
                }
            }
            EngineEvent::Progress { voice, song_ms, level } if voice == self.voice => {
                if let (Some(l), Some(s), false) = (level, self.current(), self.is_radio()) {
                    self.level = Some((s.song.id.0.clone(), self.meta.origin.clone(), l));
                }
                self.join_tick(song_ms);
            }
            EngineEvent::JoinStarted { voice } => {
                if let Some(q) = self.joining.take_if(|q| q.voice == voice) {
                    self.join = JoinStage::Watching;
                    self.take_over(q);
                }
            }
            // the song before has faded out: its copy can go
            EngineEvent::JoinDone => self.ctx.replay.faded_out(),
            EngineEvent::Stalled { voice, waiting } if voice == self.voice => {
                if !waiting {
                    self.watch.as_mut().map(StallWatch::playing);
                } else if self.watch.as_mut().is_some_and(|w| w.stalled(now_ms())) {
                    self.fall_back();
                }
            }
            // the end is told by the stage, in `tick`
            _ => {}
        }
    }

    // ---- joins ----

    fn pair_key(&self) -> Option<String> {
        pair_key(&self.q, self.sleep.pause_at_end(), self.loaded, self.ended)
    }

    /// The engine made the playing song up to `song_ms` (whole song): a join is planned once its end is near.
    fn join_tick(&mut self, song_ms: u64) {
        if self.sound.fade_seconds == 0 {
            self.let_go();
            return;
        }
        if self.join != JoinStage::Watching || !self.wants || !self.loaded || self.ended {
            return;
        }
        let speed = f64::from(self.sound.speed);
        let left = self.kept_ms().saturating_sub(song_ms.saturating_sub(self.trim_start())) as f64;
        if left > LOOK_BEFORE_END_MS * speed {
            return;
        }
        let Some(key) = self.pair_key() else { return };
        if left < MIN_LEFT_MS * speed {
            self.join = JoinStage::Done(key);
        } else {
            self.plan_join(key);
        }
    }

    /// A pair that changed (another next song, repeat one, the sleep timer) or the fade turned off lets its join go.
    fn check_join_key(&mut self) {
        let off = self.sound.fade_seconds == 0;
        if self
            .join
            .key()
            .is_some_and(|k| off || self.pair_key().as_deref() != Some(k))
        {
            self.let_go();
            // a jump keeps Done (too late for that pair), but a new pair or the fade turned off starts watching again
            self.forget_join();
        }
    }

    /// Looks the next song up and reads both songs' beats; until then the playing song holds before where a fade would start.
    fn plan_join(&mut self, key: String) {
        let Some(n) = self.q.next_index(true) else { return };
        let next = self.q.songs[n].clone();
        let trim = self.trim_of(&next.song);
        let in_start = trim.as_ref().map_or(0, |t| u64::from(t.start_ms));
        let in_ms = match trim.as_ref().and_then(|t| t.end_ms) {
            Some(end) => u64::from(end).saturating_sub(in_start),
            None => (u64::from(next.song.duration_sec) * 1000).saturating_sub(in_start),
        };
        let fade_ms = u64::from(self.sound.fade_seconds) * 1000;
        let (out_start, out_ms) = (self.trim_start(), self.kept_ms());
        let ask = Ask {
            out: self
                .current()
                .map(|s| s.song.id.0.clone())
                .zip(self.meta.readable.clone()),
            out_start,
            out_ms,
            in_id: next.song.id.0.clone(),
            in_start,
            in_ms,
            fade_ms,
            lead_ms: (JOIN_LEAD_MS * f64::from(self.sound.speed)) as u64,
            beats: !self.sound.skip_silence,
        };
        self.join = JoinStage::Looking(key.clone());
        // keeps a slow lookup from letting the song run past where the fade would begin
        self.send(EngineCommand::HoldAt(Some(
            (out_start + out_ms).saturating_sub(fade_ms),
        )));
        let (ctx, tx) = (self.ctx.clone(), self.internal.clone());
        let task = tokio::spawn(async move {
            let mut planned = None;
            if let Ok(found) = find_source(&ctx, &next, true, false, None).await {
                let inn = Readable::of(&found.source, &found.hint);
                let c = ctx.clone();
                let plan = tokio::task::spawn_blocking(move || join::plan(&c.grids, &ask, inn.as_ref()))
                    .await
                    .ok()
                    .flatten();
                planned = plan.map(|p| (p, found));
            }
            let _ = tx.send(Internal::Planned {
                key,
                index: n,
                trim,
                planned,
            });
        });
        self.join_task = Some(task.abort_handle());
    }

    fn planned(&mut self, key: String, index: usize, trim: Option<Trim>, planned: Option<(JoinPlan, Found)>) {
        self.check_join_key();
        if self.join != JoinStage::Looking(key.clone()) {
            return;
        }
        self.join_task = None;
        let Some((plan, found)) = planned else {
            self.join = JoinStage::Done(key);
            self.send(EngineCommand::HoldAt(None));
            return;
        };
        let song = self.q.songs[index].song.clone();
        self.last_voice += 1;
        let voice = self.last_voice;
        let readable = Readable::of(&found.source, &found.hint);
        self.send(EngineCommand::Join {
            next: VoiceSpec {
                voice,
                source: found.source,
                hint: found.hint,
                start_ms: trim.as_ref().map_or(0, |t| u64::from(t.start_ms)),
                end_ms: trim.as_ref().and_then(|t| t.end_ms).map(u64::from),
                whole_ms: u64::from(song.duration_sec) * 1000,
                ran_on: true,
                level: self.level_of(&song, &found.meta),
            },
            // the engine counts the playing song in whole-song time
            plan: JoinPlan {
                start_ms: plan.start_ms + self.trim_start() as i64,
                ..plan
            },
            style: pick_style(self.sound.transition, plan.on_beat, plan.length_ms),
        });
        self.send(EngineCommand::HoldAt(None));
        self.joining = Some(Queued {
            voice,
            index,
            id: song.id.0,
            meta: Meta { readable, ..found.meta },
            info: None,
        });
        self.join = JoinStage::Waiting(key, plan);
    }

    /// The listener moved (a jump, a trim) or the pair changed: whatever join was coming stops, gently.
    fn let_go(&mut self) {
        match &self.join {
            JoinStage::Looking(_) => self.send(EngineCommand::HoldAt(None)),
            JoinStage::Waiting(..) => self.send(EngineCommand::LetGo),
            JoinStage::Watching | JoinStage::Done(_) => return,
        }
        self.forget_join();
    }

    fn forget_join(&mut self) {
        if let Some(t) = self.join_task.take() {
            t.abort();
        }
        self.join = JoinStage::Watching;
        self.joining = None;
    }

    /// The playing song's link is known: from a slow server, it is watched until it has gone on a while.
    fn watch_slow(&mut self) {
        self.watch = self.meta.slow.is_some().then(|| {
            let mut w = StallWatch::new();
            w.new_song(now_ms());
            w
        });
    }

    /// The slow server lets the song down: it goes on from YouTube at the same moment, and the slow copy is kept for next time.
    fn fall_back(&mut self) {
        let Some(song) = self.current().map(|s| s.song.clone()) else {
            return;
        };
        let slow = self.meta.slow.take();
        eprintln!(
            "stall: {} too slow for {}, going on from YouTube",
            self.meta.origin.as_deref().unwrap_or("?"),
            song.id.0
        );
        if let Some(slow) = slow {
            self.ctx.better.offer(&song, slow);
            self.ctx.better.download(&song);
        }
        self.watch = None;
        self.fell_back = true;
        self.pending_start = self.position();
        self.shown_pos = self.pending_start;
        // lets go of the stuck read, so the engine is free for the new sound
        self.ctx.replay.drop_all();
        self.start_voice();
    }

    fn opened(&mut self, info: TrackInfo) {
        if !self.is_radio()
            && let Some(d) = info.duration_ms.filter(|d| *d > 0)
        {
            self.whole_ms = d;
        }
        self.info = Some(info);
        self.loaded = true;
        self.failures.on_success();
        // a jump made while the song was starting
        if self.pending_start != self.sent_start && !self.is_radio() {
            self.send(EngineCommand::Seek(self.trim_start() + self.pending_start));
            self.sent_start = self.pending_start;
        }
        self.after_open();
    }

    fn on_failed(&mut self, gone: bool) {
        let Some(song) = self.current().map(|s| s.song.clone()) else {
            return;
        };
        if !self.retried {
            // a link that went stale gets one more try, from where it was
            self.retried = true;
            self.ctx.source.invalidate(&song.id);
            if self.loaded {
                self.pending_start = self.position();
            }
            self.start_voice();
            return;
        }
        self.failed = true;
        self.loaded = false;
        if !self.failures.on_failure(self.q.songs.len()) {
            self.pause();
            self.notice = Some(NOTHING_PLAYS.into());
            self.notice_until = None;
            return;
        }
        self.say(if gone {
            format!("{} isn't available on YouTube any more.", song.title)
        } else {
            format!("Couldn't load {}. Check your connection.", song.title)
        });
        match self.q.next_index(false) {
            Some(n) => self.load(n, false),
            None => self.pause(),
        }
    }

    /// The song queued gaplessly is now heard: only the state moves.
    fn took_queued(&mut self) {
        if let Some(q) = self.queued.take() {
            self.take_over(q);
        }
    }

    /// The song after is heard now, gaplessly or joined in: only the state moves.
    fn take_over(&mut self, q: Queued) {
        self.enter(q.index, false);
        self.voice = q.voice;
        self.meta = q.meta;
        self.watch_slow();
        if let Some(info) = q.info {
            self.opened(info);
        }
    }

    /// The last of the song was heard.
    fn on_end(&mut self) {
        let next = self.q.next_index(true);
        if self.sleep.pause_at_end() {
            self.sleep.on_song_end();
            self.shared.set_sleep_gain(1.0);
            self.pause();
            if let Some(n) = next {
                self.load(n, false);
            }
            return;
        }
        match next {
            Some(n) => self.load(n, false),
            None => {
                self.ended = true;
                self.pause();
                self.save_queue();
            }
        }
    }

    // ---- the clock ----

    fn tick(&mut self, slow: bool) {
        if let Some((at, until)) = &mut self.seek_hold {
            // a paused song plays nothing new, so its hold only counts down while playing
            if !self.wants || self.shared.paused() {
                *until = Instant::now() + SEEK_HOLD;
            }
            let heard = self.shared.position_ms().abs_diff(*at) < SEEK_NEAR_MS;
            if heard || Instant::now() >= *until || self.voice != self.shared.heard_voice() {
                self.seek_hold = None;
            }
        }
        self.follow_device();
        self.check_join_key();
        let heard_voice = self.shared.heard_voice();
        if self.queued.as_ref().is_some_and(|q| q.voice == heard_voice) {
            self.took_queued();
        } else if self.shared.take_ended() && self.loaded && heard_voice == self.voice && !self.ended {
            self.on_end();
        }
        // the engine paused at the song's end for the sleep timer, with the next song ready
        if self.wants && self.shared.paused() && self.sleep.pause_at_end() {
            self.sleep.on_song_end();
            self.shared.set_sleep_gain(1.0);
            self.pause();
            self.took_queued();
        }
        if self.loaded && !self.heard && heard_voice == self.voice {
            self.heard = true;
            self.watch.as_mut().map(StallWatch::playing);
            (self.notice, self.notice_until) = (None, None);
        }
        if self.wants && self.watch.as_ref().is_some_and(|w| w.too_long(now_ms())) {
            self.fall_back();
        }
        if self.notice_until.is_some_and(|t| Instant::now() >= t) {
            (self.notice, self.notice_until) = (None, None);
        }
        if self
            .listen_until
            .is_some_and(|u| self.trim_start() + self.position() >= u)
        {
            self.pause();
        }
        if slow {
            self.slow_tick();
        }
    }

    fn slow_tick(&mut self) {
        let consumed = self.shared.consumed();
        let heard_ms = (consumed.saturating_sub(self.consumed_at) * 1000 / u64::from(self.rate.max(1))) as i64;
        self.consumed_at = consumed;
        let playing = self.wants && self.loaded && !self.ended;
        let song = self.current().map(|s| s.song.clone()).filter(|s| !is_radio_id(&s.id.0));
        let id = song.as_ref().map(|s| s.id.0.clone());
        for w in self.listens.tick(id.as_deref(), playing, heard_ms) {
            self.emit(PlayEvent::Listen(w));
        }
        if self.counter.tick(id.as_deref(), playing, heard_ms)
            && let Some(song) = song
        {
            self.emit(PlayEvent::PlayCounted(song.id.clone()));
            let (better, origin) = (self.ctx.better.clone(), self.meta.origin.clone());
            tokio::spawn(async move { better.on_heard(&song, origin.as_deref()).await });
        }
        let pos = self.position();
        self.sleep
            .set_song_left(self.loaded.then(|| self.kept_ms().saturating_sub(pos) as i64));
        match self.sleep.tick() {
            SleepAction::Fade(g) => self.shared.set_sleep_gain(g),
            SleepAction::Pause => {
                self.pause();
                self.shared.set_sleep_gain(1.0);
            }
            SleepAction::None => {}
        }
        self.shown_pos = pos;
        self.ahead.store(self.ready_ahead_ms(pos), Ordering::Relaxed);
        self.pos_tx.send_if_modified(|p| std::mem::replace(p, pos) != pos);
        if self.wants && self.saved_at.elapsed() >= SAVE_EVERY {
            self.save_queue();
        }
    }

    /// How much of the playing song is ready past `pos`: all of it when it plays from a file.
    fn ready_ahead_ms(&self, pos: u64) -> u64 {
        let Some(c) = self.meta.copy.as_ref().filter(|_| self.loaded && self.whole_ms > 0) else {
            return u64::MAX;
        };
        let at = c.total().unwrap_or(0) * (self.trim_start() + pos) / self.whole_ms;
        c.ahead_ms(at, self.whole_ms)
    }

    // ---- the sound device ----

    /// Opens the picked device (or the default) and carries on the playing song there.
    fn open_device(&mut self) -> bool {
        if self.feed.is_some() {
            return true;
        }
        let Some(dev) = &mut self.device else { return true };
        dev.output = None; // the old stream lets go of the device first
        let (spectrum, events) = (self.spectrum.clone(), self.engine_tx.clone());
        let mut made = None;
        let opened = Output::open(dev.picked.as_deref(), |rate| {
            let (stage, shared, engine) = rig(rate, &spectrum, &events);
            made = Some((shared, engine));
            stage
        });
        let (Ok(output), Some((shared, engine))) = (opened, made) else {
            dev.failing_since.get_or_insert_with(Instant::now);
            return false;
        };
        let now = Instant::now();
        (dev.failing_since, dev.beats, dev.beats_at) = (None, 0, now);
        let rate = output.rate();
        self.host = Some(output.host_name().to_owned());
        dev.output = Some(output);
        self.adopt(rate, shared, engine);
        true
    }

    /// The new engine and stage take over: the playing song carries on there from the heard place.
    fn adopt(&mut self, rate: u32, shared: Arc<StageShared>, engine: std::sync::mpsc::Sender<EngineCommand>) {
        let pos = self.position();
        (self.engine, self.shared, self.rate, self.consumed_at) = (engine, shared, rate, 0);
        self.shared.set_volume(self.out_volume());
        self.shared.set_sleep_gain(self.sleep.gain());
        self.shared.set_paused(!self.wants);
        self.apply_sound();
        if self.started && !self.ended && !self.failed {
            self.pending_start = if self.is_radio() { 0 } else { pos };
            self.start_voice();
        }
    }

    /// In Discord each listener sets the bot's loudness in their own Discord, so the slider stays out of it.
    fn out_volume(&self) -> f32 {
        if self.feed.is_some() { 1.0 } else { self.volume }
    }

    /// The sound goes to the bot (`Some`) or back to the speakers, paused so music doesn't suddenly play out loud.
    /// The song goes on from the same moment; it counts as no new play and moves no listen.
    fn play_into(&mut self, feed: Option<DiscordFeed>) {
        if feed == self.feed {
            return;
        }
        self.let_go();
        let rate = match feed {
            Some(f) => {
                if let Some(dev) = &mut self.device {
                    dev.output = None;
                }
                let (stage, shared, engine) = rig(48_000, &self.spectrum, &self.engine_tx);
                f.attach(stage);
                self.feed = Some(f);
                return self.adopt(48_000, shared, engine);
            }
            None => {
                if let Some(f) = self.feed.take() {
                    f.detach();
                }
                self.pause();
                self.rate
            }
        };
        if self.device.is_some() {
            // a device that won't open is retried by `follow_device`
            self.reopen_device(false);
        } else {
            let (stage, shared, engine) = rig(rate, &self.spectrum, &self.engine_tx);
            self.parked = Some(stage);
            self.adopt(rate, shared, engine);
        }
    }

    /// `lost`: the output in use went away; leaving headphones pauses first so the song never plays out loud.
    fn reopen_device(&mut self, lost: bool) {
        if lost && self.output_seen.as_ref().is_some_and(|o| o.headphones) {
            self.pause();
        }
        if self.open_device() {
            return;
        }
        let Some(dev) = &mut self.device else { return };
        dev.retry_at = Instant::now() + OUTPUT_RETRY;
        if dev.failing_since.is_some_and(|t| t.elapsed() >= OUTPUT_GIVE_UP) {
            dev.failing_since = Some(Instant::now());
            self.pause();
            self.say(AudioError::OutputFailed.to_string());
        }
    }

    /// Runs every tick with a device: follows the default, notices a lost or silent device, and retries a failed open.
    fn follow_device(&mut self) {
        if self.feed.is_some() {
            return;
        }
        if let Some(w) = &self.output_watch {
            let now = w.borrow().clone();
            if now != self.output_seen {
                if headphones_left(self.output_seen.as_ref(), now.as_ref()) {
                    self.pause();
                }
                self.output_seen = now;
            }
        }
        let beats = self.shared.beats();
        let lost_flag = self.shared.take_lost();
        let now = Instant::now();
        let idle = !self.wants && self.shared.paused();
        let reopen = {
            let Some(dev) = &mut self.device else { return };
            match &mut dev.output {
                None => (now >= dev.retry_at).then_some(false),
                Some(out) => {
                    if beats != dev.beats {
                        (dev.beats, dev.beats_at) = (beats, now);
                    }
                    // nothing played for a while: the stream rests (the fade out is long done) and wakes on play
                    if idle {
                        dev.idle_since.get_or_insert(now);
                    } else {
                        dev.idle_since = None;
                    }
                    let rest = dev.idle_since.is_some_and(|t| now.duration_since(t) >= OUTPUT_REST);
                    if rest != out.resting() {
                        out.set_resting(rest);
                        dev.beats_at = now;
                    }
                    let silent = !rest && now.duration_since(dev.beats_at) >= SPEAKER_SILENT;
                    let on_picked = dev.picked.is_some() && out.device_id() == dev.picked.as_deref();
                    let mut moved = false;
                    if now.duration_since(dev.checked_default) >= DEVICE_CHECK {
                        dev.checked_default = now;
                        moved = !on_picked && default_device_id().is_some_and(|d| Some(d.as_str()) != out.device_id());
                    }
                    if !on_picked && now.duration_since(dev.checked_picked) >= PICKED_CHECK {
                        dev.checked_picked = now;
                        moved |= dev.picked.as_deref().is_some_and(has_device);
                    }
                    // the default moving off headphones counts as leaving them
                    (lost_flag || silent || moved).then_some(true)
                }
            }
        };
        if let Some(lost) = reopen {
            self.reopen_device(lost);
        }
    }

    // ---- saving and state ----

    fn restore(&mut self) {
        let Some(lq) = self
            .last_queue_file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| LastQueue::decode(&t))
        else {
            return;
        };
        self.q.songs = lq.songs;
        self.q.index = lq.index;
        self.q.shuffle = lq.shuffle;
        self.q.repeat = repeat_from_number(lq.repeat_mode);
        self.q.from = lq.from;
        self.q.order = self.q.new_order(&mut rand::rng());
        let Some(song) = self.current().map(|s| s.song.clone()) else {
            return;
        };
        self.whole_ms = u64::from(song.duration_sec) * 1000;
        self.trim = self.trim_of(&song);
        // a station starts live again
        self.pending_start = if is_radio_id(&song.id.0) { 0 } else { lq.position_ms };
        self.shown_pos = self.pending_start;
    }

    /// Writes `last_queue.json` whole (or deletes it when the queue is empty).
    fn save_queue(&mut self) {
        self.saved_at = Instant::now();
        let Some(f) = &self.last_queue_file else { return };
        if self.q.songs.is_empty() {
            let _ = std::fs::remove_file(f);
            return;
        }
        let text = LastQueue {
            songs: self.q.songs.clone(),
            index: self.q.index,
            position_ms: if self.is_radio() { 0 } else { self.position() },
            shuffle: self.q.shuffle,
            repeat_mode: repeat_number(self.q.repeat),
            from: self.q.from.clone(),
        }
        .encode();
        let tmp = f.with_extension("json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, f);
        }
    }

    fn publish(&mut self) {
        let radio = self.is_radio();
        let buffering = self.buffering();
        let state = model::PlayerState {
            song: self.current().map(|s| s.song.clone()),
            playing: self.wants && !self.ended && !self.failed,
            position_ms: self.shown_pos,
            duration_ms: if radio { 0 } else { self.kept_ms() },
            buffering,
            volume: self.volume,
            repeat: self.q.repeat,
            shuffle: self.q.shuffle,
            queue: self.q.songs.iter().map(|s| s.song.clone()).collect(),
            index: self.q.index,
            error: self.notice.clone(),
        };
        self.state_tx.send_if_modified(|old| {
            let changed = *old != state;
            *old = state;
            changed
        });
        let info = self.info.as_ref();
        let detail = PlayerDetail {
            wants_play: self.wants,
            ended: self.ended,
            failed: self.failed,
            loading: self.wants && buffering && !self.failed,
            smart: self.q.smart,
            order: self.q.order.clone(),
            from: self.q.from.clone(),
            suggested: self.q.songs.iter().map(|s| s.suggested).collect(),
            trim: self.trim,
            whole_ms: self.whole_ms,
            quality: info
                .and_then(|i| quality_label(Some(&i.codec), self.meta.bitrate_bps, Some(i.sample_rate), i.bits)),
            on_air: self.meta.titles.as_ref().and_then(|t| t.borrow().clone()),
            notice: self.notice.clone(),
            sound: SoundReport {
                origin: self.meta.origin.clone(),
                codec: info.map(|i| i.codec.clone()),
                bitrate_bps: self.meta.bitrate_bps,
                decoded: info.map(|i| AudioFormat {
                    rate: i.sample_rate,
                    bits: i.bits.map_or_else(|| "32-bit float".into(), |b| format!("{b}-bit")),
                    channels: i.channels,
                }),
                sent: Some(AudioFormat {
                    rate: self.rate,
                    bits: "32-bit float".into(),
                    channels: 2,
                }),
                host: self.host.clone(),
                fell_back: self.fell_back,
            },
            output: self.output_seen.clone(),
            in_discord: self.feed.is_some(),
            sleep: self.sleep.state(),
            sleep_left_ms: self.sleep.remaining_ms().map(|m| m.max(0) as u64),
            better_coming: self.coming.borrow().clone(),
        };
        self.detail_tx.send_if_modified(|old| {
            let changed = *old != detail;
            *old = detail;
            changed
        });
    }
}
