//! A pretend player and sources for the other lanes' tests and screens: no sound device, no network.

use crate::player::{Command, PlayEvent, PlayerDetail, PlayerHandle};
use crate::source::{BoxFuture, Prefs, ResolveOptions, SavedSongs, SourceError, StreamSource, is_radio_id};
use futures_util::stream::{self, BoxStream};
use model::{PlayerState, QueueSong, RepeatMode, Song, SongId, Stream, Trim};
use rand::seq::SliceRandom;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::{mpsc, watch};

#[derive(Default)]
struct FakeState {
    dash: HashMap<String, Vec<u8>>,
    trims: HashMap<String, Option<Option<Trim>>>,
    related: Vec<Song>,
    smart_trim_calls: usize,
    related_calls: usize,
    better: std::collections::VecDeque<Option<Stream>>,
    better_calls: usize,
    best_rank: Option<u8>,
    links: HashMap<String, std::collections::VecDeque<String>>,
    invalidated: usize,
    slow: HashMap<String, (String, String)>,
    mimes: HashMap<String, String>,
    covers: HashMap<String, Vec<String>>,
    asked: Vec<ResolveOptions>,
}

/// Resolves `<dir>/<id>.wav`. Ids starting `bad` are gone, `slow` ones take 1.5 s.
pub struct FakeStreamSource {
    dir: PathBuf,
    state: Mutex<FakeState>,
}

impl FakeStreamSource {
    pub fn new(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            state: Mutex::default(),
        }
    }

    pub fn set_dash(&self, url: &str, bytes: Vec<u8>) {
        self.state.lock().unwrap().dash.insert(url.into(), bytes);
    }

    pub fn set_smart_trim(&self, id: &str, trim: Option<Option<Trim>>) {
        self.state.lock().unwrap().trims.insert(id.into(), trim);
    }

    pub fn set_related(&self, songs: Vec<Song>) {
        self.state.lock().unwrap().related = songs;
    }

    /// What `find_better` answers, one per call (then `None`).
    pub fn set_better(&self, answers: Vec<Option<Stream>>) {
        self.state.lock().unwrap().better = answers.into();
    }

    pub fn set_best_rank(&self, rank: u8) {
        self.state.lock().unwrap().best_rank = Some(rank);
    }

    /// Links `resolve` gives for `id`, one per call, before the usual file.
    pub fn set_links(&self, id: &str, links: Vec<String>) {
        self.state.lock().unwrap().links.insert(id.into(), links.into());
    }

    /// `resolve` gives `id` from this origin and link, unless only YouTube is asked for (then the usual file).
    pub fn set_slow(&self, id: &str, origin: &str, url: &str) {
        self.state
            .lock()
            .unwrap()
            .slow
            .insert(id.into(), (origin.into(), url.into()));
    }

    /// The mime `resolve` gives for `id` (audio/wav otherwise).
    pub fn set_mime(&self, id: &str, mime: &str) {
        self.state.lock().unwrap().mimes.insert(id.into(), mime.into());
    }

    /// What `cover_urls` gives for `id` (the song's thumbnail otherwise).
    pub fn set_covers(&self, id: &str, urls: Vec<String>) {
        self.state.lock().unwrap().covers.insert(id.into(), urls);
    }

    /// The options of every `resolve` call, in order.
    pub fn asked(&self) -> Vec<ResolveOptions> {
        self.state.lock().unwrap().asked.clone()
    }

    pub fn invalidated(&self) -> usize {
        self.state.lock().unwrap().invalidated
    }

    pub fn better_calls(&self) -> usize {
        self.state.lock().unwrap().better_calls
    }

    pub fn smart_trim_calls(&self) -> usize {
        self.state.lock().unwrap().smart_trim_calls
    }

    pub fn related_calls(&self) -> usize {
        self.state.lock().unwrap().related_calls
    }
}

impl StreamSource for FakeStreamSource {
    fn resolve<'a>(&'a self, song: &'a Song, opts: ResolveOptions) -> BoxFuture<'a, Result<Stream, SourceError>> {
        Box::pin(async move {
            let id = &song.id.0;
            if id.starts_with("slow") {
                tokio::time::sleep(Duration::from_millis(1500)).await;
            }
            if id.starts_with("bad") {
                return Err(SourceError::Gone);
            }
            let (link, slow, mime) = {
                let mut st = self.state.lock().unwrap();
                st.asked.push(opts.clone());
                let slow = st
                    .slow
                    .get(id)
                    .filter(|_| opts.prefer.as_deref() != Some("youtube"))
                    .cloned();
                (
                    st.links.get_mut(id).and_then(|l| l.pop_front()),
                    slow,
                    st.mimes.get(id).cloned().unwrap_or_else(|| "audio/wav".into()),
                )
            };
            if let Some((origin, url)) = slow {
                return Ok(Stream {
                    url,
                    mime: "audio/wav".into(),
                    bitrate: None,
                    sample_rate: None,
                    headers: vec![],
                    origin,
                    expires_at: None,
                });
            }
            Ok(Stream {
                url: link.unwrap_or_else(|| self.dir.join(format!("{id}.wav")).to_string_lossy().into_owned()),
                mime,
                bitrate: None,
                sample_rate: None,
                headers: vec![],
                origin: "youtube".into(),
                expires_at: None,
            })
        })
    }

    fn invalidate(&self, _id: &SongId) {
        self.state.lock().unwrap().invalidated += 1;
    }

    fn prefetch(&self, _song: &Song) {}

    fn related<'a>(&'a self, _song: &'a Song) -> BoxFuture<'a, Result<Vec<Song>, SourceError>> {
        Box::pin(async move {
            let mut st = self.state.lock().unwrap();
            st.related_calls += 1;
            Ok(st.related.clone())
        })
    }

    fn find_better<'a>(&'a self, _song: &'a Song, _than: &'a str) -> BoxFuture<'a, Option<Stream>> {
        Box::pin(async move {
            let mut st = self.state.lock().unwrap();
            st.better_calls += 1;
            st.better.pop_front().flatten()
        })
    }

    fn best_rank(&self) -> u8 {
        self.state.lock().unwrap().best_rank.unwrap_or(1)
    }

    fn save_dash<'a>(
        &'a self,
        _stream: &'a Stream,
        _dest: &'a Path,
        _may_go: &'a (dyn Fn() -> bool + Send + Sync),
        _progress: &'a (dyn Fn(f32) + Send + Sync),
    ) -> BoxFuture<'a, Result<(), SourceError>> {
        Box::pin(async { Err(SourceError::Other("the fake can't join DASH files".into())) })
    }

    fn cover_urls(&self, song: &Song) -> Vec<String> {
        match self.state.lock().unwrap().covers.get(&song.id.0) {
            Some(c) => c.clone(),
            None => song.thumbnail_url.iter().cloned().collect(),
        }
    }

    fn smart_trim<'a>(&'a self, song: &'a Song) -> BoxFuture<'a, Option<Option<Trim>>> {
        Box::pin(async move {
            let mut st = self.state.lock().unwrap();
            st.smart_trim_calls += 1;
            st.trims.get(&song.id.0).cloned().unwrap_or(Some(None))
        })
    }

    fn dash_bytes(&self, stream: &Stream) -> Option<BoxStream<'static, std::io::Result<bytes::Bytes>>> {
        let bytes = self.state.lock().unwrap().dash.get(&stream.url)?.clone();
        Some(Box::pin(stream::once(async move { Ok(bytes::Bytes::from(bytes)) })))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PrefValue {
    Bool(bool),
    Int(i32),
    Float(f32),
    Str(String),
}

#[derive(Default)]
pub struct MemoryPrefs(pub HashMap<String, PrefValue>);

impl Prefs for MemoryPrefs {
    fn get_bool(&self, key: &str) -> Option<bool> {
        match self.0.get(key) {
            Some(PrefValue::Bool(v)) => Some(*v),
            _ => None,
        }
    }
    fn get_int(&self, key: &str) -> Option<i32> {
        match self.0.get(key) {
            Some(PrefValue::Int(v)) => Some(*v),
            _ => None,
        }
    }
    fn get_float(&self, key: &str) -> Option<f32> {
        match self.0.get(key) {
            Some(PrefValue::Float(v)) => Some(*v),
            _ => None,
        }
    }
    fn get_string(&self, key: &str) -> Option<String> {
        match self.0.get(key) {
            Some(PrefValue::Str(v)) => Some(v.clone()),
            _ => None,
        }
    }
    fn contains(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }
    fn put_bool(&mut self, key: &str, v: bool) {
        self.0.insert(key.into(), PrefValue::Bool(v));
    }
    fn put_int(&mut self, key: &str, v: i32) {
        self.0.insert(key.into(), PrefValue::Int(v));
    }
    fn put_float(&mut self, key: &str, v: f32) {
        self.0.insert(key.into(), PrefValue::Float(v));
    }
    fn put_string(&mut self, key: &str, v: Option<&str>) {
        match v {
            Some(s) => self.0.insert(key.into(), PrefValue::Str(s.into())),
            None => self.0.remove(key),
        };
    }
    fn remove(&mut self, key: &str) {
        self.0.remove(key);
    }
    fn copy_key(&mut self, from: &str, to: &str) {
        match self.0.get(from).cloned() {
            Some(v) => self.0.insert(to.into(), v),
            None => self.0.remove(to),
        };
    }
    fn save(&mut self) {}
}

#[derive(Default)]
pub struct MemorySaved(Mutex<HashMap<String, Song>>);

impl SavedSongs for MemorySaved {
    fn upsert(&self, song: &Song) {
        let mut m = self.0.lock().unwrap();
        // keeps what is already known about a saved file
        let mut s = song.clone();
        if let Some(old) = m.get(&song.id.0) {
            s.saved_at = old.saved_at;
            s.file_path = old.file_path.clone();
            s.thumb_path = old.thumb_path.clone();
        }
        m.insert(song.id.0.clone(), s);
    }
    fn mark_saved(&self, id: &SongId, file: &Path, thumb: Option<&Path>, at: i64) {
        if let Some(s) = self.0.lock().unwrap().get_mut(&id.0) {
            s.saved_at = Some(at);
            s.file_path = Some(file.to_path_buf());
            s.thumb_path = thumb.map(Path::to_path_buf);
        }
    }
    fn clear_saved(&self, id: &SongId) {
        if let Some(s) = self.0.lock().unwrap().get_mut(&id.0) {
            s.saved_at = None;
            s.file_path = None;
            s.thumb_path = None;
        }
    }
    fn get(&self, id: &SongId) -> Option<Song> {
        self.0.lock().unwrap().get(&id.0).cloned()
    }
    fn saved_ids(&self) -> HashSet<String> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, s)| s.saved_at.is_some())
            .map(|(k, _)| k.clone())
            .collect()
    }
}

struct Fake {
    queue: Vec<QueueSong>,
    index: usize,
    playing: bool,
    ended: bool,
    position: u64,
    volume: f32,
    repeat: RepeatMode,
    shuffle: bool,
    from: Option<String>,
}

impl Fake {
    fn duration(&self) -> u64 {
        self.queue
            .get(self.index)
            .map_or(0, |q| q.song.duration_sec as u64 * 1000)
    }

    fn start(&mut self, index: usize, events: &mpsc::UnboundedSender<PlayEvent>) {
        self.index = index;
        self.position = 0;
        self.playing = true;
        self.ended = false;
        if let Some(q) = self.queue.get(index)
            && !is_radio_id(&q.song.id.0)
        {
            let _ = events.send(PlayEvent::SongStarted(q.song.clone()));
        }
    }

    fn next(&self, wrap: bool) -> Option<usize> {
        if self.index + 1 < self.queue.len() {
            Some(self.index + 1)
        } else if wrap && !self.queue.is_empty() {
            Some(0)
        } else {
            None
        }
    }

    fn handle(&mut self, c: Command, events: &mpsc::UnboundedSender<PlayEvent>) {
        let all = self.repeat == RepeatMode::All;
        match c {
            Command::PlayList { songs, start, from } => {
                self.queue = songs;
                self.from = from;
                if !self.queue.is_empty() {
                    self.start(start.min(self.queue.len() - 1), events);
                }
            }
            Command::ShuffleList { mut songs, from } => {
                songs.shuffle(&mut rand::rng());
                self.shuffle = true;
                self.handle(Command::PlayList { songs, start: 0, from }, events);
            }
            Command::Toggle if self.playing => self.playing = false,
            Command::Toggle | Command::Resume => {
                if self.ended {
                    self.start(self.index, events);
                } else {
                    self.playing = !self.queue.is_empty();
                }
            }
            Command::Pause => self.playing = false,
            Command::Next => {
                if let Some(i) = self.next(all) {
                    self.start(i, events);
                }
            }
            Command::Previous => {
                if self.position > 3000 {
                    self.position = 0;
                } else if self.index > 0 {
                    self.start(self.index - 1, events);
                } else if all {
                    self.start(self.queue.len() - 1, events);
                } else {
                    self.position = 0;
                }
            }
            Command::Seek(ms) => self.position = ms.min(self.duration()),
            Command::SkipTo(i) if i < self.queue.len() => self.start(i, events),
            Command::Stop => {
                self.queue.clear();
                self.index = 0;
                self.position = 0;
                self.playing = false;
                self.ended = false;
            }
            Command::CycleShuffle => self.shuffle = !self.shuffle,
            Command::SetShuffle(on) => self.shuffle = on,
            Command::CycleRepeat => {
                self.repeat = match self.repeat {
                    RepeatMode::Off => RepeatMode::All,
                    RepeatMode::All => RepeatMode::One,
                    RepeatMode::One => RepeatMode::Off,
                }
            }
            Command::SetRepeat(r) => self.repeat = r,
            Command::PlayNext(songs) => {
                let at = (self.index + 1).min(self.queue.len());
                self.queue.splice(at..at, songs);
            }
            Command::AddToQueue(songs) => self.queue.extend(songs),
            Command::Remove { index, id } => {
                if self.queue.get(index).is_some_and(|q| q.song.id == id) {
                    self.queue.remove(index);
                    if index < self.index {
                        self.index -= 1;
                    } else if index == self.index {
                        if self.index < self.queue.len() {
                            self.start(self.index, events);
                        } else {
                            self.index = self.queue.len().saturating_sub(1);
                            self.playing = false;
                            self.position = 0;
                        }
                    }
                }
            }
            Command::Insert { index, song, .. } => {
                let at = index.min(self.queue.len());
                self.queue.insert(at, song);
                if at <= self.index && self.queue.len() > 1 {
                    self.index += 1;
                }
            }
            Command::Move { from, to } => {
                // `to` counts from the playing song: 1 = right after it
                if from != self.index && from < self.queue.len() {
                    let q = self.queue.remove(from);
                    if from < self.index {
                        self.index -= 1;
                    }
                    let at = (self.index + to.max(1)).min(self.queue.len());
                    self.queue.insert(at, q);
                }
            }
            Command::SetVolume(v) => self.volume = v.clamp(0.0, 1.0),
            _ => {}
        }
    }

    /// Time passed while playing: 1000 ms of song per real second.
    fn tick(&mut self, ms: u64, events: &mpsc::UnboundedSender<PlayEvent>) {
        if !self.playing {
            return;
        }
        self.position += ms;
        if self.position < self.duration() {
            return;
        }
        if self.repeat == RepeatMode::One {
            self.start(self.index, events);
        } else if let Some(i) = self.next(self.repeat == RepeatMode::All) {
            self.start(i, events);
        } else {
            self.position = self.duration();
            self.playing = false;
            self.ended = true;
        }
    }

    fn state(&self) -> PlayerState {
        let queue: Vec<Song> = self.queue.iter().map(|q| q.song.clone()).collect();
        PlayerState {
            song: queue.get(self.index).cloned(),
            playing: self.playing,
            position_ms: self.position,
            duration_ms: self.duration(),
            buffering: false,
            volume: self.volume,
            repeat: self.repeat,
            shuffle: self.shuffle,
            queue,
            index: self.index,
            error: None,
        }
    }

    fn detail(&self) -> PlayerDetail {
        PlayerDetail {
            wants_play: self.playing,
            ended: self.ended,
            from: self.from.clone(),
            suggested: self.queue.iter().map(|q| q.suggested).collect(),
            whole_ms: self.duration(),
            ..Default::default()
        }
    }
}

/// A player that keeps the queue in memory and pretends to play. Same handle as the real one.
pub fn spawn_fake_player(rt: &tokio::runtime::Handle) -> (PlayerHandle, mpsc::UnboundedReceiver<PlayEvent>) {
    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel();
    let (ev_tx, ev_rx) = mpsc::unbounded_channel();
    let mut f = Fake {
        queue: vec![],
        index: 0,
        playing: false,
        ended: false,
        position: 0,
        volume: 1.0,
        repeat: RepeatMode::Off,
        shuffle: false,
        from: None,
    };
    let (state_tx, state_rx) = watch::channel(f.state());
    let (detail_tx, detail_rx) = watch::channel(f.detail());
    let (pos_tx, pos_rx) = watch::channel(0u64);
    rt.spawn(async move {
        let mut clock = tokio::time::interval(Duration::from_millis(100));
        let mut last = tokio::time::Instant::now();
        loop {
            tokio::select! {
                c = cmd_rx.recv() => match c {
                    Some(c) => f.handle(c, &ev_tx),
                    None => break,
                },
                now = clock.tick() => {
                    f.tick(now.duration_since(last).as_millis() as u64, &ev_tx);
                    last = now;
                    publish(&state_tx, &detail_tx, &pos_tx, &f);
                    continue;
                }
            }
            publish(&state_tx, &detail_tx, &pos_tx, &f);
        }
    });
    let handle = PlayerHandle {
        commands: cmd_tx,
        state: state_rx,
        detail: detail_rx,
        position: pos_rx,
        spectrum: Default::default(),
        headless: None,
    };
    (handle, ev_rx)
}

fn publish(
    state: &watch::Sender<PlayerState>,
    detail: &watch::Sender<PlayerDetail>,
    pos: &watch::Sender<u64>,
    f: &Fake,
) {
    let s = f.state();
    state.send_if_modified(|old| {
        let changed = *old != s;
        *old = s;
        changed
    });
    detail.send_replace(f.detail());
    pos.send_if_modified(|p| {
        let changed = *p != f.position;
        *p = f.position;
        changed
    });
}
