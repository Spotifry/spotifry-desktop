//! Saves songs as files in `<data>/songs`. A song counts as saved only after the whole file is on disk.
use crate::source::{ResolveOptions, SavedSongs, StreamSource, is_path_safe_id};
use crate::stream::http::ranged_request;
use futures_util::StreamExt;
use model::{Song, SongId, Stream};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::AsyncWriteExt;
use tokio::sync::{Semaphore, broadcast, watch};

const MAX_PARALLEL: usize = 3;

#[derive(Clone, Debug, PartialEq)]
pub enum DownloadState {
    Idle,
    /// In line behind other saves.
    Waiting,
    Downloading(f32),
    Saved,
    Failed(String),
}

struct Job {
    cancelled: Arc<AtomicBool>,
    abort: tokio::task::AbortHandle,
    /// Closes when the task is gone and has cleaned up.
    done: watch::Receiver<()>,
}

struct St {
    senders: HashMap<String, watch::Sender<DownloadState>>,
    all: watch::Sender<HashMap<String, DownloadState>>,
    jobs: HashMap<String, Job>,
    pending: Vec<Song>,
    failed: Vec<Song>,
    done: usize,
    /// Songs last saved at normal quality, so Try again asks for the same quality.
    normal: HashSet<String>,
    /// Saves whose failure is told by whoever started them (a bulk save).
    quiet: HashSet<String>,
}

impl St {
    fn set(&mut self, id: &str, state: DownloadState) {
        self.senders
            .entry(id.to_owned())
            .or_insert_with(|| watch::channel(DownloadState::Idle).0)
            .send_replace(state.clone());
        self.all.send_modify(|m| {
            if state == DownloadState::Idle {
                m.remove(id);
            } else {
                m.insert(id.to_owned(), state);
            }
        });
    }

    fn get(&self, id: &str) -> DownloadState {
        self.senders.get(id).map_or(DownloadState::Idle, |s| s.borrow().clone())
    }

    fn drop_pending(&mut self, id: &str) {
        self.pending.retain(|s| s.id.0 != id);
    }

    /// The batch is over only when nothing saves and no failure is left: the next save starts a new count.
    fn reset_done_if_idle(&mut self) {
        if self.pending.is_empty() && self.failed.is_empty() {
            self.done = 0;
        }
    }
}

struct Shared {
    songs_dir: PathBuf,
    client: reqwest::Client,
    source: Arc<dyn StreamSource>,
    db: Arc<dyn SavedSongs>,
    rt: tokio::runtime::Handle,
    low_quality: Arc<dyn Fn() -> bool + Send + Sync>,
    normal_origin: Arc<dyn Fn() -> String + Send + Sync>,
    retries: AtomicU32,
    retry_pause_ms: AtomicU64,
    gate: Arc<Semaphore>,
    st: std::sync::Mutex<St>,
    failures: broadcast::Sender<Song>,
}

#[derive(Clone)]
pub struct Downloads(Arc<Shared>);

impl Downloads {
    pub fn new(
        songs_dir: PathBuf,
        client: reqwest::Client,
        source: Arc<dyn StreamSource>,
        db: Arc<dyn SavedSongs>,
        rt: tokio::runtime::Handle,
        low_quality: Arc<dyn Fn() -> bool + Send + Sync>,
        normal_origin: Arc<dyn Fn() -> String + Send + Sync>,
    ) -> Self {
        let _ = std::fs::create_dir_all(&songs_dir);
        // a save cut off by a crash or quit leaves only parts: never reused
        for e in std::fs::read_dir(&songs_dir).into_iter().flatten().flatten() {
            if e.path().extension().is_some_and(|x| x == "part") {
                let _ = std::fs::remove_file(e.path());
            }
        }
        Self(Arc::new(Shared {
            songs_dir,
            client,
            source,
            db,
            rt,
            low_quality,
            normal_origin,
            retries: AtomicU32::new(3),
            retry_pause_ms: AtomicU64::new(1500),
            gate: Arc::new(Semaphore::new(MAX_PARALLEL)),
            st: std::sync::Mutex::new(St {
                senders: HashMap::new(),
                all: watch::channel(HashMap::new()).0,
                jobs: HashMap::new(),
                pending: vec![],
                failed: vec![],
                done: 0,
                normal: HashSet::new(),
                quiet: HashSet::new(),
            }),
            failures: broadcast::channel(16).0,
        }))
    }

    /// How often a cut-off download picks up again before the save counts as failed (3).
    pub fn set_retries(&self, n: u32) {
        self.0.retries.store(n, Ordering::Relaxed);
    }

    /// The pause, times the try number, before each pick-up (1500).
    pub fn set_retry_pause_ms(&self, ms: u64) {
        self.0.retry_pause_ms.store(ms, Ordering::Relaxed);
    }

    fn st(&self) -> std::sync::MutexGuard<'_, St> {
        self.0.st.lock().unwrap()
    }

    pub fn state(&self, id: &str) -> watch::Receiver<DownloadState> {
        self.st()
            .senders
            .entry(id.to_owned())
            .or_insert_with(|| watch::channel(DownloadState::Idle).0)
            .subscribe()
    }

    /// Every song that is not Idle, by song id.
    pub fn states(&self) -> watch::Receiver<HashMap<String, DownloadState>> {
        self.st().all.subscribe()
    }

    /// Songs whose save was just pressed and whose file is still on its way.
    pub fn pending(&self) -> Vec<Song> {
        self.st().pending.clone()
    }

    /// Saves that failed (not the ones cancelled), until retried or dismissed.
    pub fn failed(&self) -> Vec<Song> {
        self.st().failed.clone()
    }

    /// A save that failed, so the screen can say so.
    pub fn failures(&self) -> broadcast::Receiver<Song> {
        self.0.failures.subscribe()
    }

    /// Saves that ended saved since nothing was saving or failed: the "2 of 8 done" of a batch.
    pub fn done_since_idle(&self) -> usize {
        self.st().done
    }

    /// Returns when the save ends. `normal_quality`: from the normal source instead of the best one. `quiet`: a failure
    /// is not sent to `failures`.
    pub async fn save(&self, song: Song, normal_quality: bool, quiet: bool) {
        let id = song.id.0.clone();
        if song.id.is_local() || !is_path_safe_id(&id) {
            return;
        }
        let mut done = {
            let mut st = self.st();
            // already saving: a second tap must not start a second writer
            if st.jobs.contains_key(&id) {
                return;
            }
            st.reset_done_if_idle();
            st.failed.retain(|s| s.id.0 != id);
            if quiet {
                st.quiet.insert(id.clone());
            } else {
                st.quiet.remove(&id);
            }
            if normal_quality {
                st.normal.insert(id.clone());
            } else {
                st.normal.remove(&id);
            }
            st.set(&id, DownloadState::Waiting);
            st.pending.push(song.clone());
            let (tx, rx) = watch::channel(());
            let cancelled = Arc::new(AtomicBool::new(false));
            let prefer = normal_quality.then(|| (self.0.normal_origin)());
            let me = self.clone();
            let flag = cancelled.clone();
            // built here so an abort before the first poll still removes the job
            let guard = Cleanup {
                dl: self.clone(),
                id: id.clone(),
                _closes: tx,
            };
            let abort = self
                .0
                .rt
                .spawn(async move { me.download(song, prefer, flag, guard).await })
                .abort_handle();
            st.jobs.insert(
                id,
                Job {
                    cancelled,
                    abort,
                    done: rx.clone(),
                },
            );
            rx
        };
        // closes once the task is gone, finished or not
        while done.changed().await.is_ok() {}
    }

    /// Stops a waiting or running save and drops what it fetched. A song already saved is left alone.
    pub fn cancel(&self, id: &str) {
        let mut st = self.st();
        let Some(job) = st.jobs.get(id) else { return };
        job.cancelled.store(true, Ordering::SeqCst);
        job.abort.abort();
        st.set(id, DownloadState::Idle);
        st.drop_pending(id);
        st.reset_done_if_idle();
    }

    pub fn cancel_all(&self) {
        let ids: Vec<String> = self.pending().into_iter().map(|s| s.id.0).collect();
        for id in ids {
            self.cancel(&id);
        }
    }

    pub fn retry(&self, song: Song) {
        self.dismiss_failed(&song.id.0);
        let normal = self.st().normal.contains(&song.id.0);
        let me = self.clone();
        self.0.rt.spawn(async move { me.save(song, normal, false).await });
    }

    pub fn dismiss_failed(&self, id: &str) {
        let mut st = self.st();
        st.failed.retain(|s| s.id.0 != id);
        st.reset_done_if_idle();
        if matches!(st.get(id), DownloadState::Failed(_)) {
            st.set(id, DownloadState::Idle);
        }
    }

    /// Deletes the saved file and cover. A save under way is stopped first, so it cannot write the file back.
    pub async fn remove(&self, id: &str) {
        let waiting = self.st().jobs.get(id).map(|j| j.done.clone());
        if let Some(mut done) = waiting {
            self.cancel(id);
            while done.changed().await.is_ok() {}
        }
        let sid = SongId(id.to_owned());
        if let Some(row) = self.0.db.get(&sid) {
            for p in [row.file_path, row.thumb_path].into_iter().flatten() {
                let _ = std::fs::remove_file(p);
            }
        }
        self.0.db.clear_saved(&sid);
        self.st().set(id, DownloadState::Idle);
    }

    fn progress(&self, id: &str, p: f32) {
        let mut st = self.st();
        if matches!(st.get(id), DownloadState::Downloading(_)) {
            st.set(id, DownloadState::Downloading(p.clamp(0.0, 1.0)));
        }
    }

    fn part_of(&self, id: &str) -> PathBuf {
        self.0.songs_dir.join(format!("{id}.part"))
    }

    fn cover_part_of(&self, id: &str) -> PathBuf {
        self.0.songs_dir.join(format!("{id}.jpg.part"))
    }

    async fn download(self, song: Song, prefer: Option<String>, cancelled: Arc<AtomicBool>, _guard: Cleanup) {
        let id = song.id.0.clone();
        let Ok(_permit) = self.0.gate.clone().acquire_owned().await else {
            return;
        };
        self.st().set(&id, DownloadState::Downloading(0.0));
        self.0.db.upsert(&song);
        let result = async {
            let stream = self.fetch(&song, prefer).await?;
            let cover = self.fetch_cover(&song).await;
            Ok::<_, String>((stream, cover))
        }
        .await;
        // from here nothing waits: a cancel lands before this lock or finds the job gone
        let mut st = self.st();
        if cancelled.load(Ordering::SeqCst) {
            return;
        }
        match result.and_then(|(stream, cover)| self.finish(&song, &stream, cover)) {
            Ok(()) => {
                st.drop_pending(&id);
                st.done += 1;
                st.set(&id, DownloadState::Saved);
            }
            Err(why) => {
                st.set(&id, DownloadState::Failed(why));
                st.failed.retain(|s| s.id.0 != id);
                st.failed.push(song.clone());
                st.drop_pending(&id);
                if !st.quiet.contains(&id) {
                    let _ = self.0.failures.send(song);
                }
            }
        }
    }

    /// Moves the finished files into place and tells the database.
    fn finish(&self, song: &Song, stream: &Stream, cover: Option<PathBuf>) -> Result<(), String> {
        let id = &song.id.0;
        let ext = if stream.mime.contains("webm") {
            "webm"
        } else if stream.mime.contains("flac") || stream.mime == "application/dash+xml" {
            "flac"
        } else {
            "m4a"
        };
        let file = self.0.songs_dir.join(format!("{id}.{ext}"));
        std::fs::rename(self.part_of(id), &file).map_err(|_| "could not finish file".to_owned())?;
        let thumb = cover.and_then(|part| {
            let to = self.0.songs_dir.join(format!("{id}.jpg"));
            std::fs::rename(part, &to).ok().map(|_| to)
        });
        self.0.db.mark_saved(&song.id, &file, thumb.as_deref(), now_ms());
        Ok(())
    }

    /// The whole audio file into `<id>.part`; returns the stream it came from.
    async fn fetch(&self, song: &Song, prefer: Option<String>) -> Result<Stream, String> {
        let id = &song.id.0;
        let part = self.part_of(id);
        let resolve = || async {
            let opts = ResolveOptions {
                low: (self.0.low_quality)(),
                patient: true,
                prefer: prefer.clone(),
            };
            self.0.source.resolve(song, opts).await.map_err(|e| e.to_string())
        };
        let mut stream = resolve().await?;
        // a DASH playlist's parts are joined into one FLAC file
        if stream.mime == "application/dash+xml" {
            let progress = |p: f32| self.progress(id, p);
            self.0
                .source
                .save_dash(&stream, &part, &|| true, &progress)
                .await
                .map_err(|e| e.to_string())?;
            return Ok(stream);
        }
        let (mut written, mut tries) = (0u64, 0u32);
        loop {
            match self.attempt(id, &mut stream, &part, &mut written, &resolve).await {
                Ok(()) => return Ok(stream),
                Err(why) => {
                    tries += 1;
                    if tries > self.0.retries.load(Ordering::Relaxed) {
                        return Err(why);
                    }
                    // a dropped connection keeps what is on disk and asks for the rest
                    let pause = self.0.retry_pause_ms.load(Ordering::Relaxed) * u64::from(tries);
                    tokio::time::sleep(Duration::from_millis(pause)).await;
                }
            }
        }
    }

    async fn attempt<F, Fut>(
        &self,
        id: &str,
        stream: &mut Stream,
        part: &Path,
        written: &mut u64,
        resolve: &F,
    ) -> Result<(), String>
    where
        F: Fn() -> Fut,
        Fut: std::future::Future<Output = Result<Stream, String>>,
    {
        let open = |s: &Stream, from: u64| ranged_request(&self.0.client, &s.url, from, None, &s.headers).send();
        let mut r = open(stream, *written).await.map_err(|e| e.to_string())?;
        if r.status().as_u16() == 403 {
            // link expired or refused: a fresh one, from the start (it can be another copy, never glue it on)
            self.0.source.invalidate(&SongId(id.to_owned()));
            *stream = resolve().await?;
            *written = 0;
            r = open(stream, 0).await.map_err(|e| e.to_string())?;
        }
        if !r.status().is_success() {
            return Err(format!("HTTP {}", r.status().as_u16()));
        }
        // 206 continues the part file; a plain 200 means the server sent it all again
        let resumed = *written > 0 && r.status().as_u16() == 206;
        if !resumed {
            *written = 0;
        }
        // shortcut: no Content-Length means no length check; audio links always send one
        let total = r
            .content_length()
            .filter(|&l| l > 0)
            .map(|l| if resumed { *written + l } else { l });
        let mut f = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(resumed)
            .truncate(!resumed)
            .open(part)
            .await
            .map_err(|e| e.to_string())?;
        let mut body = r.bytes_stream();
        let mut shown = -1i32;
        while let Some(chunk) = body.next().await {
            let chunk = match chunk {
                Ok(c) => c,
                Err(e) => {
                    // the next try appends after `written`: tokio's File may still be writing the last chunk
                    f.flush().await.map_err(|e| e.to_string())?;
                    return Err(e.to_string());
                }
            };
            f.write_all(&chunk).await.map_err(|e| e.to_string())?;
            *written += chunk.len() as u64;
            if let Some(t) = total {
                let p = *written as f32 / t as f32;
                if (p * 100.0) as i32 != shown {
                    shown = (p * 100.0) as i32;
                    self.progress(id, p);
                }
            }
        }
        f.flush().await.map_err(|e| e.to_string())?;
        match total {
            Some(t) if *written != t => Err("incomplete download".into()),
            _ => Ok(()),
        }
    }

    /// The first cover link that answers, written to `<id>.jpg.part`. The cover is optional: failures are ignored.
    async fn fetch_cover(&self, song: &Song) -> Option<PathBuf> {
        let part = self.cover_part_of(&song.id.0);
        for url in self.0.source.cover_urls(song) {
            let Ok(r) = self.0.client.get(&url).send().await else {
                continue;
            };
            if !r.status().is_success() {
                continue;
            }
            if let Ok(bytes) = r.bytes().await
                && !bytes.is_empty()
                && tokio::fs::write(&part, &bytes).await.is_ok()
            {
                return Some(part);
            }
        }
        None
    }
}

/// Runs when a save task ends however it ends (done, failed, cancelled by abort).
struct Cleanup {
    dl: Downloads,
    id: String,
    /// Closes after the cleanup below has run, which wakes whoever waits on the job.
    _closes: watch::Sender<()>,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.dl.part_of(&self.id));
        let _ = std::fs::remove_file(self.dl.cover_part_of(&self.id));
        let mut st = self.dl.st();
        st.jobs.remove(&self.id);
        st.drop_pending(&self.id);
        if matches!(st.get(&self.id), DownloadState::Waiting | DownloadState::Downloading(_)) {
            st.set(&self.id, DownloadState::Idle);
        }
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}
