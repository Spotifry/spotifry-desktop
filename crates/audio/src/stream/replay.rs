//! Replay storage: each song played is downloaded once, in order, into a folder, and played from there while it comes in.
//! A song played again plays from disk with no internet. Jumps read the copy too, so they wait only for the download to
//! get there. A song left half-way keeps what was downloaded, and its next play goes on from there. The songs played
//! longest ago go first past the limit (0: no limit).
use super::http::{range_in_link, ranged_request};
use super::reader::CopyReader;
use crate::source::{is_add_on_origin, quality_rank};
use futures_util::StreamExt;
use futures_util::stream::BoxStream;
use std::collections::{BTreeMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// Size of a part fetched apart, and how far ahead of the download a read must be to get one.
const PART: u64 = 512 * 1024;
/// The sources a kept copy's name ends in (besides add-ons).
const ORIGINS: [&str; 3] = ["youtube", "saavn", "monochrome"];
/// A read gives up after this long with nothing new.
const STALL: Duration = Duration::from_secs(30);
const MAX_FAILS: u32 = 8;
const SIZES_FILE: &str = "parts.json";

pub enum Opened {
    /// Already whole on disk.
    Kept(PathBuf),
    /// Coming in: read it with `Copy::reader`.
    Copy(Arc<Copy>),
}

/// A song being copied to disk.
pub struct Copy {
    file: Mutex<PathBuf>,
    done: PathBuf,
    /// None for a DASH copy, which can't be range-fetched.
    url: Option<String>,
    headers: Vec<(String, String)>,
    client: reqwest::Client,
    rt: tokio::runtime::Handle,
    /// -1 until known.
    total: AtomicI64,
    /// Bytes from the start downloaded in order.
    have: AtomicU64,
    gone: AtomicBool,
    /// False once the store let it go (the song is no longer heard).
    live: AtomicBool,
    /// Small parts far ahead, fetched apart for jumps.
    parts: Mutex<Vec<Range<u64>>>,
    asked: Mutex<HashSet<u64>>,
    /// Held while the file is written, cut or renamed.
    io: Mutex<()>,
    wake: (Mutex<()>, Condvar),
    task: Mutex<Option<tokio::task::AbortHandle>>,
}

fn stalled() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::TimedOut, "no new bytes for 30 s")
}

impl Copy {
    pub fn reader(self: &Arc<Self>) -> CopyReader {
        CopyReader::new(self.clone())
    }

    pub fn have(&self) -> u64 {
        self.have.load(SeqCst)
    }

    pub fn total(&self) -> Option<u64> {
        u64::try_from(self.total.load(SeqCst)).ok()
    }

    /// It gave up, or was let go before it was whole.
    pub fn gone(&self) -> bool {
        self.gone.load(SeqCst)
    }

    /// Every byte is on disk.
    pub fn done(&self) -> bool {
        self.total().is_some_and(|t| self.have() >= t)
    }

    /// How much sound is ready past the byte `pos_bytes`, for `buffered_ahead_ms`.
    pub fn ahead_ms(&self, pos_bytes: u64, duration_ms: u64) -> u64 {
        match self.total() {
            _ if self.done() => u64::MAX,
            Some(t) if t > 0 => {
                (u128::from(self.have().saturating_sub(pos_bytes)) * u128::from(duration_ms) / u128::from(t)) as u64
            }
            _ => 0,
        }
    }

    fn path(&self) -> PathBuf {
        self.file.lock().unwrap().clone()
    }

    fn notify(&self) {
        self.wake.1.notify_all();
    }

    /// Waits one step for news.
    fn step(&self) {
        let g = self.wake.0.lock().unwrap();
        let _ = self.wake.1.wait_timeout(g, Duration::from_millis(50));
    }

    fn check_live(&self) -> std::io::Result<()> {
        if self.gone() || !self.live.load(SeqCst) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "the copy was let go",
            ));
        }
        Ok(())
    }

    /// Waits for the whole size.
    pub(super) fn wait_total(&self) -> std::io::Result<u64> {
        let (mut last, mut since) = (self.have(), Instant::now());
        loop {
            self.check_live()?;
            if let Some(t) = self.total() {
                return Ok(t);
            }
            self.step();
            if self.have() != last {
                (last, since) = (self.have(), Instant::now());
            } else if since.elapsed() > STALL {
                return Err(stalled());
            }
        }
    }

    /// Bytes ready to read from `at`, 0 if none yet.
    fn ready(&self, at: u64) -> u64 {
        let have = self.have();
        if at < have {
            return have - at;
        }
        self.parts
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.contains(&at))
            .map_or(0, |r| r.end - at)
    }

    /// Reads from `pos`, waiting for the bytes; 0 at the end.
    pub(super) fn read_at(self: &Arc<Self>, pos: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let (mut last, mut since) = (self.have(), Instant::now());
        loop {
            self.check_live()?;
            let total = self.total();
            if total.is_some_and(|t| pos >= t) || buf.is_empty() {
                return Ok(0);
            }
            let ready = self.ready(pos);
            if ready > 0 {
                let n = (buf.len() as u64).min(ready).min(total.map_or(u64::MAX, |t| t - pos)) as usize;
                return self.read_file(pos, &mut buf[..n]);
            }
            // far ahead of the download, as when the decoder looks for a spot in a lossless file: fetch that part now
            if total.is_some() && self.url.is_some() && pos > self.have() + PART {
                self.fetch_part(pos);
            }
            self.step();
            if self.have() != last {
                (last, since) = (self.have(), Instant::now());
            } else if since.elapsed() > STALL {
                return Err(stalled());
            }
        }
    }

    fn read_file(&self, pos: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        // the copy is renamed to its kept name when whole: look again under the new name
        let mut tries = 0;
        loop {
            let got = std::fs::File::open(self.path()).and_then(|mut f| {
                f.seek(SeekFrom::Start(pos))?;
                f.read(buf)
            });
            match got {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound && tries < 5 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(20));
                }
                r => return r,
            }
        }
    }

    fn write_at(&self, at: u64, bytes: &[u8]) -> bool {
        let _g = self.io.lock().unwrap();
        if self.gone() {
            return false;
        }
        std::fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.path())
            .and_then(|mut f| {
                f.seek(SeekFrom::Start(at))?;
                f.write_all(bytes)
            })
            .is_ok()
    }

    /// Restarts from nothing: another file than the one half-kept.
    fn restart(&self) {
        let _g = self.io.lock().unwrap();
        self.have.store(0, SeqCst);
        self.parts.lock().unwrap().clear();
        self.asked.lock().unwrap().clear();
        if let Ok(f) = std::fs::File::options().write(true).open(self.path()) {
            let _ = f.set_len(0);
        }
    }

    fn fetch_part(self: &Arc<Self>, at: u64) {
        let start = at / PART * PART;
        if !self.asked.lock().unwrap().insert(start) {
            return;
        }
        let c = self.clone();
        self.rt.spawn(async move {
            let got = async {
                let url = c.url.as_deref().ok_or("no link")?;
                let end = (start + PART).min(c.total().ok_or("no size")?) - 1;
                let r = ranged_request(&c.client, url, start, Some(end), &c.headers)
                    .send()
                    .await
                    .map_err(|e| e.to_string())?;
                let code = r.status().as_u16();
                if code != 206 && !(code == 200 && range_in_link(url)) {
                    return Err(format!("answer {code}"));
                }
                r.bytes().await.map_err(|e| e.to_string())
            }
            .await;
            match got {
                Ok(bytes) if !c.done() && c.write_at(start, &bytes) => {
                    c.parts.lock().unwrap().push(start..start + bytes.len() as u64);
                    c.notify();
                }
                _ => {
                    c.asked.lock().unwrap().remove(&start);
                }
            }
        });
    }
}

struct State {
    /// Copies being played: one, or two while one song runs into the next (the newest last).
    live: Vec<Arc<Copy>>,
}

struct Inner {
    client: reqwest::Client,
    rt: tokio::runtime::Handle,
    dir: PathBuf,
    limit_mb: Arc<dyn Fn() -> u32 + Send + Sync>,
    st: Mutex<State>,
    /// The whole size of each half-kept song, by its kept name: the part on disk says only how much is there.
    sizes: Mutex<BTreeMap<String, u64>>,
}

pub struct ReplayStore(Arc<Inner>);

/// Every char outside `[A-Za-z0-9_-]` becomes `_`.
fn safe(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn touch(p: &Path) {
    if let Ok(f) = std::fs::File::options().write(true).open(p) {
        let _ = f.set_modified(SystemTime::now());
    }
}

fn name_of(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn is_origin(o: &str) -> bool {
    ORIGINS.contains(&o) || is_add_on_origin(o)
}

impl Inner {
    fn remember(&self, name: &str, size: Option<u64>) {
        let mut m = self.sizes.lock().unwrap();
        let changed = match size {
            Some(s) => m.insert(name.to_owned(), s) != Some(s),
            None => m.remove(name).is_some(),
        };
        if changed && let Ok(j) = serde_json::to_vec(&*m) {
            let tmp = self.dir.join("parts.json.tmp");
            if std::fs::write(&tmp, j).is_ok() {
                let _ = std::fs::rename(tmp, self.dir.join(SIZES_FILE));
            }
        }
    }

    /// Kept songs, whole or half, but not the ones coming in now, nor a better copy still downloading.
    fn kept(&self, live: &[Arc<Copy>]) -> Vec<PathBuf> {
        let Ok(rd) = std::fs::read_dir(&self.dir) else {
            return vec![];
        };
        rd.flatten()
            .map(|e| e.path())
            .filter(|p| {
                let n = name_of(p);
                p.is_file()
                    && n != SIZES_FILE
                    && !n.contains(".better")
                    && n != "parts.json.tmp"
                    && live.iter().all(|c| c.path() != *p)
            })
            .collect()
    }

    fn forget(&self, p: &Path) {
        let _ = std::fs::remove_file(p);
        self.remember(name_of(p).trim_end_matches(".part"), None);
    }

    /// The songs played longest ago go until the rest fit; `newest` stays.
    fn make_room(&self, live: &[Arc<Copy>], newest: &Path) {
        let mb = (self.limit_mb)();
        if mb == 0 {
            return;
        }
        let len = |p: &Path| std::fs::metadata(p).map_or(0, |m| m.len());
        let all = self.kept(live);
        let mut room = i128::from(mb) * 1024 * 1024 - all.iter().map(|p| i128::from(len(p))).sum::<i128>();
        let mut old: Vec<_> = all
            .into_iter()
            .filter(|p| p != newest)
            .map(|p| {
                (
                    std::fs::metadata(&p)
                        .and_then(|m| m.modified())
                        .unwrap_or(SystemTime::UNIX_EPOCH),
                    p,
                )
            })
            .collect();
        old.sort();
        for (_, p) in old {
            if room < 0 {
                room += i128::from(len(&p));
                self.forget(&p);
            }
        }
    }

    /// Stops a copy: a whole one is left to `keep`; else cut at what came in order, empty ones deleted.
    fn stop(&self, live: &[Arc<Copy>], c: &Arc<Copy>) {
        c.live.store(false, SeqCst);
        c.notify();
        if c.done() {
            return;
        }
        {
            let _g = c.io.lock().unwrap();
            c.gone.store(true, SeqCst);
            if let Some(h) = c.task.lock().unwrap().take() {
                h.abort();
            }
            let keep_half = c.url.is_some() && c.have() > 0;
            let p = c.path();
            if keep_half {
                // only what came in order is kept: parts fetched far ahead for a jump are let go
                if let Ok(f) = std::fs::File::options().write(true).open(&p) {
                    let _ = f.set_len(c.have());
                }
            } else {
                let _ = std::fs::remove_file(&p);
                return;
            }
        }
        let p = c.path();
        touch(&p);
        let rest: Vec<_> = live.iter().filter(|x| !Arc::ptr_eq(x, c)).cloned().collect();
        self.make_room(&rest, &p);
    }

    /// A finished copy becomes a kept song, and the songs played longest ago make room for it.
    async fn keep(self: &Arc<Self>, c: &Arc<Copy>) {
        if c.gone() || !c.done() {
            return;
        }
        let mut renamed = false;
        // Windows refuses while a reader has the file open; it lets go within a moment
        for _ in 0..20 {
            {
                let _g = c.io.lock().unwrap();
                let mut f = c.file.lock().unwrap();
                if std::fs::rename(&*f, &c.done).is_ok() {
                    *f = c.done.clone();
                    renamed = true;
                }
            }
            if renamed {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        if !renamed {
            return;
        }
        self.remember(&name_of(&c.done), None);
        let st = self.st.lock().unwrap();
        self.make_room(&st.live, &c.done);
    }

    async fn download(self: Arc<Self>, c: Arc<Copy>) {
        let mut fails = 0u32;
        while !c.gone() && !c.done() {
            let before = c.have();
            let ok = self.attempt(&c).await;
            if ok.is_err() || c.have() == before {
                fails += 1;
                if fails >= MAX_FAILS {
                    c.gone.store(true, SeqCst);
                    c.notify();
                    return;
                }
                // shortcut: the wait is capped at 1 s so the eight tries fit in about 7 s; lengthen if a server needs rest
                tokio::time::sleep(Duration::from_millis((500 * u64::from(fails)).min(1000))).await;
            } else {
                fails = 0;
            }
        }
        self.keep(&c).await;
    }

    /// One request that goes on from `have`, writing what comes.
    async fn attempt(&self, c: &Arc<Copy>) -> Result<(), String> {
        let url = c.url.as_deref().ok_or("no link")?;
        let have = c.have();
        let r = ranged_request(&self.client, url, have, None, &c.headers)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let code = r.status().as_u16();
        if code != 206 && code != 200 {
            return Err(format!("answer {code}"));
        }
        // YouTube answers a range in the link with just that part and no Content-Range: its size is what is left
        let link = range_in_link(url);
        let size = if link {
            r.content_length().map(|l| l + have)
        } else {
            r.headers()
                .get("content-range")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.rsplit('/').next())
                .and_then(|t| t.parse().ok())
                .or(r.content_length())
        };
        let size = size.filter(|&s| s > 0).ok_or("no length")?;
        let changed = c.total().is_some_and(|t| t != size);
        // a different file than the half-kept one (another format this time), or the whole file again: start over
        if changed && (link || code == 206) {
            c.restart();
            c.total.store(size as i64, SeqCst);
            self.remember(&name_of(&c.done), Some(size));
            c.notify();
            return Ok(());
        }
        if !link && (code == 200 || changed) {
            c.restart();
        }
        if c.total() != Some(size) {
            c.total.store(size as i64, SeqCst);
            self.remember(&name_of(&c.done), Some(size));
            c.notify();
        }
        let mut body = r.bytes_stream();
        while let Some(chunk) = body.next().await {
            let chunk = chunk.map_err(|e| e.to_string())?;
            if !c.append(&chunk) {
                return Ok(());
            }
            c.notify();
        }
        Ok(())
    }

    async fn fill(self: Arc<Self>, c: Arc<Copy>, mut bytes: BoxStream<'static, std::io::Result<bytes::Bytes>>) {
        while let Some(chunk) = bytes.next().await {
            match chunk {
                Ok(b) if c.append(&b) => c.notify(),
                _ => {
                    // a DASH song can't go on from half: nothing is kept
                    c.gone.store(true, SeqCst);
                    let _ = std::fs::remove_file(c.path());
                    c.notify();
                    return;
                }
            }
        }
        if c.have() == 0 {
            c.gone.store(true, SeqCst);
            let _ = std::fs::remove_file(c.path());
            c.notify();
            return;
        }
        c.total.store(c.have() as i64, SeqCst);
        c.notify();
        self.keep(&c).await;
    }
}

impl Copy {
    /// Adds in-order bytes; false when the copy was let go.
    fn append(&self, bytes: &[u8]) -> bool {
        let _g = self.io.lock().unwrap();
        if self.gone() {
            return false;
        }
        let at = self.have();
        let wrote = std::fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.path())
            .and_then(|mut f| {
                f.seek(SeekFrom::Start(at))?;
                f.write_all(bytes)
            });
        if wrote.is_err() {
            self.gone.store(true, SeqCst);
            return false;
        }
        self.have.fetch_add(bytes.len() as u64, SeqCst);
        true
    }
}

impl ReplayStore {
    pub fn new(
        client: reqwest::Client,
        rt: tokio::runtime::Handle,
        dir: PathBuf,
        limit_mb: Arc<dyn Fn() -> u32 + Send + Sync>,
    ) -> Self {
        let sizes = std::fs::read(dir.join(SIZES_FILE))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self(Arc::new(Inner {
            client,
            rt,
            dir,
            limit_mb,
            st: Mutex::new(State { live: vec![] }),
            sizes: Mutex::new(sizes),
        }))
    }

    /// Stops the copies before the newest, or all.
    fn stop_old(&self, st: &mut State, alongside: bool) {
        let n = st.live.len().saturating_sub(usize::from(alongside));
        let old: Vec<_> = st.live.drain(..n).collect();
        for c in &old {
            self.0.stop(&st.live, c);
        }
    }

    fn new_copy(
        &self,
        st: &mut State,
        done: PathBuf,
        url: Option<String>,
        headers: Vec<(String, String)>,
    ) -> Arc<Copy> {
        let c = Arc::new(Copy {
            file: Mutex::new(PathBuf::from(format!("{}.part", done.display()))),
            done,
            url,
            headers,
            client: self.0.client.clone(),
            rt: self.0.rt.clone(),
            total: AtomicI64::new(-1),
            have: AtomicU64::new(0),
            gone: AtomicBool::new(false),
            live: AtomicBool::new(true),
            parts: Mutex::default(),
            asked: Mutex::default(),
            io: Mutex::new(()),
            wake: (Mutex::new(()), Condvar::new()),
            task: Mutex::new(None),
        });
        st.live.push(c.clone());
        c
    }

    /// Song `id` from `origin`: its kept file, else the stream copied as it plays. The copies before it stop, except, when
    /// `alongside`, the newest one, still being heard; a song left half-way keeps its start. A DASH stream can't be
    /// range-fetched: play it through `open_dash`.
    pub fn open(&self, id: &str, origin: &str, stream: &model::Stream, alongside: bool) -> Opened {
        let mut st = self.0.st.lock().unwrap();
        self.stop_old(&mut st, alongside);
        let done = self.0.dir.join(format!("{}.{origin}", safe(id)));
        if done.is_file() {
            touch(&done);
            return Opened::Kept(done);
        }
        let _ = std::fs::create_dir_all(&self.0.dir);
        let c = self.new_copy(&mut st, done, Some(stream.url.clone()), stream.headers.clone());
        // half-kept from an earlier play: what is there plays at once, the rest comes from where it stopped
        if let Ok(m) = std::fs::metadata(c.path()) {
            c.have.store(m.len(), SeqCst);
            let saved = self.0.sizes.lock().unwrap().get(&name_of(&c.done)).copied();
            if let Some(s) = saved.filter(|_| m.len() > 0) {
                c.total.store(s as i64, SeqCst);
            }
        }
        let task = self.0.rt.spawn(self.0.clone().download(c.clone()));
        *c.task.lock().unwrap() = Some(task.abort_handle());
        Opened::Copy(c)
    }

    /// A DASH song: the bytes fill the copy in order. Not seekable past what has arrived, and no better copies for it.
    pub fn open_dash(
        &self,
        id: &str,
        origin: &str,
        bytes: BoxStream<'static, std::io::Result<bytes::Bytes>>,
    ) -> Opened {
        let mut st = self.0.st.lock().unwrap();
        self.stop_old(&mut st, false);
        let done = self.0.dir.join(format!("{}.{origin}", safe(id)));
        if done.is_file() {
            touch(&done);
            return Opened::Kept(done);
        }
        let _ = std::fs::create_dir_all(&self.0.dir);
        let c = self.new_copy(&mut st, done, None, vec![]);
        let _ = std::fs::remove_file(c.path()); // a half can't be gone on from
        let task = self.0.rt.spawn(self.0.clone().fill(c.clone(), bytes));
        *c.task.lock().unwrap() = Some(task.abort_handle());
        Opened::Copy(c)
    }

    /// The whole kept copies of song `id`, by source.
    fn kept_of(&self, id: &str) -> Vec<(PathBuf, String)> {
        let safe = safe(id);
        let Ok(rd) = std::fs::read_dir(&self.0.dir) else {
            return vec![];
        };
        rd.flatten()
            .filter_map(|e| {
                let p = e.path();
                let n = name_of(&p);
                let (stem, ext) = n.rsplit_once('.')?;
                (p.is_file() && stem == safe && is_origin(ext)).then(|| (p, ext.to_owned()))
            })
            .collect()
    }

    /// Song `id`'s best whole kept copy and its source, played with no internet and no waiting. The copies before it stop,
    /// as with `open`.
    pub fn best(&self, id: &str, alongside: bool) -> Option<(PathBuf, String)> {
        let best = self
            .kept_of(id)
            .into_iter()
            .max_by_key(|(_, o)| quality_rank(Some(o)))?;
        self.stop_old(&mut self.0.st.lock().unwrap(), alongside);
        touch(&best.0);
        Some(best)
    }

    /// Where a whole better copy of a song waits for `install`; it downloads as this name plus ".part".
    pub fn incoming(&self, id: &str, origin: &str) -> PathBuf {
        let _ = std::fs::create_dir_all(&self.0.dir);
        self.0.dir.join(format!("{}.{origin}.better", safe(id)))
    }

    /// Whole better copies on disk, as (song, source, file): ones finished before the app last closed are put in place too.
    pub fn waiting_better(&self) -> Vec<(String, String, PathBuf)> {
        let Ok(rd) = std::fs::read_dir(&self.0.dir) else {
            return vec![];
        };
        rd.flatten()
            .filter_map(|e| {
                let p = e.path();
                let n = name_of(&p);
                let (song, origin) = n.strip_suffix(".better")?.rsplit_once('.')?;
                p.is_file().then(|| (song.to_owned(), origin.to_owned(), p.clone()))
            })
            .collect()
    }

    /// A whole better copy of song `id` from `origin` becomes its kept copy, and the poorer ones go, halves included (its
    /// own source's half too). Not while the song is being played from here: the caller waits until it isn't.
    pub fn install(&self, id: &str, origin: &str, file: &Path) -> bool {
        let st = self.0.st.lock().unwrap();
        let safe = safe(id);
        if st.live.iter().any(|c| {
            c.done
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(&format!("{safe}.")))
        }) {
            return false;
        }
        let done = self.0.dir.join(format!("{safe}.{origin}"));
        let mut renamed = false;
        for i in 0..20 {
            if std::fs::rename(file, &done).is_ok() {
                renamed = true;
                break;
            }
            if i < 19 {
                std::thread::sleep(Duration::from_millis(250));
            }
        }
        if !renamed {
            let _ = std::fs::remove_file(file);
            return false;
        }
        touch(&done);
        if let Ok(rd) = std::fs::read_dir(&self.0.dir) {
            for p in rd.flatten().map(|e| e.path()) {
                let n = name_of(&p);
                if p == done
                    || !p.is_file()
                    || n == SIZES_FILE
                    || n.contains(".better")
                    || !n.starts_with(&format!("{safe}."))
                {
                    continue;
                }
                let src = n.trim_end_matches(".part").rsplit('.').next().unwrap_or("");
                if quality_rank(Some(src)) <= quality_rank(Some(origin)) {
                    self.0.forget(&p);
                }
            }
        }
        self.0.make_room(&st.live, &done);
        true
    }

    /// Space the kept songs take.
    pub fn used_bytes(&self) -> u64 {
        let st = self.0.st.lock().unwrap();
        self.0
            .kept(&st.live)
            .iter()
            .map(|p| std::fs::metadata(p).map_or(0, |m| m.len()))
            .sum()
    }

    /// Deletes every kept song; the ones coming in now are kept when done.
    pub fn clear(&self) {
        let st = self.0.st.lock().unwrap();
        for p in self.0.kept(&st.live) {
            self.0.forget(&p);
        }
    }

    /// The song before has faded out: its copy is let go, so a better copy waiting for it can take its place now.
    pub fn faded_out(&self) {
        let mut st = self.0.st.lock().unwrap();
        let n = st.live.len().saturating_sub(1);
        let old: Vec<_> = st.live.drain(..n).collect();
        for c in &old {
            self.0.stop(&st.live, c);
        }
    }

    /// Stops the copies in use; a song not finished is not kept. A finished one becomes kept as it finishes, not here.
    pub fn drop_all(&self) {
        let mut st = self.0.st.lock().unwrap();
        self.stop_old(&mut st, false);
    }
}

impl Drop for ReplayStore {
    fn drop(&mut self) {
        self.drop_all();
    }
}
