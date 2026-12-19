//! Rules for going on from YouTube when a better source is slow, and for looking for a better copy later.
use crate::source::{LOCAL_PREFIX, StreamSource, quality_rank};
use crate::stream::http::fetch_resuming;
use crate::stream::replay::ReplayStore;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;

/// How long a song's search for a better copy rests after it was asked for.
pub const UPGRADE_RETRY_MS: i64 = 30 * 60 * 1000;

/// Reads a whole file with `read` (bytes read, 0 at the end) into `out`, waiting while `may_go` is false. True only when
/// the length is known (`len >= 0`) and matches, so a download cut short is never taken for a whole song.
pub fn fetch_whole(len: i64, mut read: impl FnMut(&mut [u8]) -> usize, out: &Path, may_go: impl Fn() -> bool) -> bool {
    let Ok(mut f) = std::fs::File::create(out) else {
        return false;
    };
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0i64;
    loop {
        while !may_go() {
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        let n = read(&mut buf);
        if n == 0 {
            break;
        }
        if f.write_all(&buf[..n]).is_err() {
            return false;
        }
        total += n as i64;
    }
    total > 0 && (len < 0 || total == len)
}

/// A copy kept from `origin` (None: YouTube, as before there was a choice) is poorer than what `rank` now allows.
pub fn is_below(origin: Option<&str>, rank: u8) -> bool {
    quality_rank(Some(origin.unwrap_or("youtube"))) < rank
}

/// Whether to look for a better copy: the stored one isn't the best allowed, none is offered yet, and not asked for
/// `UPGRADE_RETRY_MS`.
pub fn should_look(stored: &str, best: u8, offered: Option<&str>, last_tried: Option<i64>, now: i64) -> bool {
    quality_rank(Some(stored)) < best
        && quality_rank(offered) <= quality_rank(Some(stored))
        && last_tried.is_none_or(|t| now - t > UPGRADE_RETRY_MS)
}

/// When a song from a slow server (lossless, JioSaavn) should go on from YouTube instead: no sound `START_MS` after its
/// link is known, a stall of `STALL_MS`, or two stalls within `WINDOW_MS`. The player tells it what happens; it answers.
#[derive(Default)]
pub struct StallWatch {
    started: bool,
    waiting_since: Option<i64>,
    stalls: VecDeque<i64>,
}

impl StallWatch {
    pub const START_MS: i64 = 8_000;
    pub const STALL_MS: i64 = 4_000;
    pub const WINDOW_MS: i64 = 30_000;

    pub fn new() -> Self {
        Self::default()
    }

    /// A new song (or the same one from another copy): nothing heard yet. `now`: its link is known and it waits for sound.
    pub fn new_song(&mut self, now: i64) {
        self.started = false;
        self.stalls.clear();
        self.waiting_since = Some(now);
    }

    /// Sound is coming.
    pub fn playing(&mut self) {
        self.started = true;
        self.waiting_since = None;
    }

    /// The sound stopped to wait for more; true when that is the second stall within `WINDOW_MS`.
    pub fn stalled(&mut self, now: i64) -> bool {
        self.waiting_since.get_or_insert(now);
        if !self.started {
            return false;
        }
        self.stalls.push_back(now);
        while self.stalls.front().is_some_and(|&t| now - t > Self::WINDOW_MS) {
            self.stalls.pop_front();
        }
        self.stalls.len() >= 2
    }

    /// True once it has waited too long: `START_MS` before any sound, `STALL_MS` after.
    pub fn too_long(&self, now: i64) -> bool {
        self.waiting_since
            .is_some_and(|w| now - w >= if self.started { Self::STALL_MS } else { Self::START_MS })
    }
}

/// A download waits while the playing song has less than this ready ahead, so the song heard gets the connection.
const LOW_BUFFER_MS: u64 = 20_000;
/// Past the server's 1-minute rest after "too many", then past its 5-minute rest and the 10 minutes a "not found" is kept.
const ASK_AGAIN_MS: [u64; 2] = [90_000, 11 * 60_000];
const DASH_MIME: &str = "application/dash+xml";

fn say(text: &str) {
    // shortcut: UTC clock, no time zone database here; use the local time if a time crate comes in
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
        % 86_400;
    eprintln!("{:02}:{:02}:{:02} better: {text}", t / 3600, t / 60 % 60, t % 60);
}

struct Inner {
    source: Arc<dyn StreamSource>,
    replay: Arc<ReplayStore>,
    client: reqwest::Client,
    buffered_ahead_ms: Arc<AtomicU64>,
    rt: tokio::runtime::Handle,
    now: Arc<dyn Fn() -> i64 + Send + Sync>,
    offers: Mutex<HashMap<String, (model::Song, model::Stream)>>,
    tried: Mutex<HashMap<String, i64>>,
    /// Better copies done, waiting for their song to stop playing: id to the file and its source.
    ready: Mutex<HashMap<String, (PathBuf, String)>>,
    downloading: Mutex<HashSet<String>>,
    /// The songs playing or next, as last told by `upgrade_when_free`.
    busy: Mutex<HashSet<String>>,
    retrying: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// One download at a time.
    loader: tokio::sync::Mutex<()>,
    installing: Mutex<()>,
    coming: watch::Sender<HashMap<String, String>>,
}

/// The phone's quality upgrade, for the kept songs. A song that started from YouTube because it answered first is kept as
/// YouTube's copy. Once it has been heard for 30 seconds, the lossless or JioSaavn copy (offered when it answered late, or
/// looked for then) downloads whole in the background, and takes the kept copy's place when the song isn't playing, so
/// its next play is the better one. One download at a time.
pub struct BetterCopies(Arc<Inner>);

impl BetterCopies {
    /// `buffered_ahead_ms`: ms of the playing song ready ahead; a download waits while it is low.
    pub fn new(
        client: reqwest::Client,
        source: Arc<dyn StreamSource>,
        replay: Arc<ReplayStore>,
        buffered_ahead_ms: Arc<AtomicU64>,
        rt: tokio::runtime::Handle,
        now: Arc<dyn Fn() -> i64 + Send + Sync>,
    ) -> Self {
        // copies finished before the app last closed (their song id is the file's name)
        let ready = replay
            .waiting_better()
            .into_iter()
            .map(|(id, origin, file)| (id, (file, origin)))
            .collect();
        let me = Arc::new(Inner {
            source,
            replay,
            client,
            buffered_ahead_ms,
            rt,
            now,
            offers: Mutex::default(),
            tried: Mutex::default(),
            ready: Mutex::new(ready),
            downloading: Mutex::default(),
            busy: Mutex::default(),
            retrying: Mutex::default(),
            loader: tokio::sync::Mutex::new(()),
            installing: Mutex::new(()),
            coming: watch::channel(HashMap::new()).0,
        });
        me.note();
        Self(me)
    }

    /// A better copy than the one in use turned up; the best one offered is kept.
    pub fn offer(&self, song: &model::Song, stream: model::Stream) {
        self.0.offer(song, stream);
    }

    /// Song `song`, playing from `origin`, has been heard for 30 seconds: look for a better copy if there can be one, and
    /// download it.
    pub async fn on_heard(&self, song: &model::Song, origin: Option<&str>) {
        let me = &self.0;
        let id = &song.id.0;
        // a file of the listener's, or a saved song
        let Some(origin) = origin.filter(|o| !id.starts_with(LOCAL_PREFIX) && quality_rank(Some(o)) != 0) else {
            return;
        };
        let offered = me.offers.lock().unwrap().get(id).map(|(_, s)| s.origin.clone());
        let last = me.tried.lock().unwrap().get(id).copied();
        if should_look(origin, me.source.best_rank(), offered.as_deref(), last, (me.now)()) {
            me.tried.lock().unwrap().insert(id.clone(), (me.now)());
            let found = me.source.find_better(song, origin).await;
            say(&format!(
                "looked for a better copy of {id} than {origin}: {}",
                found.as_ref().map_or("none", |s| &s.origin)
            ));
            // nothing came back (a slow or refusing server counts too): ask again in 5 minutes, not 30
            match found {
                None => {
                    me.tried
                        .lock()
                        .unwrap()
                        .insert(id.clone(), (me.now)() - UPGRADE_RETRY_MS + 5 * 60_000);
                    me.ask_again(song.clone(), origin.to_owned());
                }
                Some(s) => me.offer(song, s),
            }
        }
        me.download(song);
    }

    /// Downloads the better copy offered for `song` whole, in the background.
    pub fn download(&self, song: &model::Song) {
        self.0.download(song);
    }

    /// The player moved on: finished copies go in place, except for the songs `busy` (playing or next). The store says no
    /// while the song before still fades out from it, so a copy turned down is tried again every 5 s, 24 times.
    pub fn upgrade_when_free(&self, busy: HashSet<String>) {
        let me = &self.0;
        *me.busy.lock().unwrap() = busy;
        let mut retrying = me.retrying.lock().unwrap();
        if me.install_ready(true) || retrying.as_ref().is_some_and(|h| !h.is_finished()) {
            return;
        }
        let me = me.clone();
        *retrying = Some(me.rt.clone().spawn(async move {
            for _ in 0..24 {
                tokio::time::sleep(Duration::from_secs(5)).await;
                if me.install_ready(false) {
                    return;
                }
            }
        }));
    }

    /// `id` is about to play: its finished copy goes in place first, so coming back to a song soon after plays the better one.
    pub fn install_before_play(&self, id: &str) {
        let me = &self.0;
        let _g = me.installing.lock().unwrap();
        let Some((file, origin)) = me.ready.lock().unwrap().get(id).cloned() else {
            return;
        };
        if me.replay.install(id, &origin, &file) {
            say(&format!("{origin} copy of {id} in place before playing"));
            me.ready.lock().unwrap().remove(id);
            me.offers.lock().unwrap().remove(id);
            me.note();
        }
    }

    /// Songs whose better copy is downloading or waiting to go in place: id to its source, for the Sound path panel.
    pub fn coming(&self) -> watch::Receiver<HashMap<String, String>> {
        self.0.coming.subscribe()
    }
}

impl Inner {
    fn note(&self) {
        let downloading = self.downloading.lock().unwrap();
        let mut m: HashMap<String, String> = self
            .offers
            .lock()
            .unwrap()
            .iter()
            .filter(|(id, _)| downloading.contains(*id))
            .map(|(id, (_, s))| (id.clone(), s.origin.clone()))
            .collect();
        m.extend(
            self.ready
                .lock()
                .unwrap()
                .iter()
                .map(|(id, (_, o))| (id.clone(), o.clone())),
        );
        self.coming.send_replace(m);
    }

    fn offer(&self, song: &model::Song, stream: model::Stream) {
        say(&format!("{} copy offered for {}", stream.origin, song.id.0));
        let mut offers = self.offers.lock().unwrap();
        match offers.get(&song.id.0) {
            Some((_, old)) if quality_rank(Some(&stream.origin)) <= quality_rank(Some(&old.origin)) => {}
            _ => {
                offers.insert(song.id.0.clone(), (song.clone(), stream));
            }
        }
    }

    /// A look that found nothing is often the server saying "not now", which it remembers for a few minutes. Asked again in
    /// the background past those minutes, so the song needn't be played again first.
    fn ask_again(self: &Arc<Self>, song: model::Song, origin: String) {
        let me = self.clone();
        self.rt.spawn(async move {
            let id = &song.id.0;
            for wait in ASK_AGAIN_MS {
                tokio::time::sleep(Duration::from_millis(wait)).await;
                if me.offers.lock().unwrap().contains_key(id) || me.ready.lock().unwrap().contains_key(id) {
                    return;
                }
                let found = me.source.find_better(&song, &origin).await;
                say(&format!(
                    "asked again for a better copy of {id}: {}",
                    found.as_ref().map_or("none", |s| &s.origin)
                ));
                if let Some(s) = found {
                    me.offer(&song, s);
                    me.download(&song);
                    return;
                }
            }
        });
    }

    fn download(self: &Arc<Self>, song: &model::Song) {
        let id = song.id.0.clone();
        let Some((_, stream)) = self.offers.lock().unwrap().get(&id).cloned() else {
            return;
        };
        if self.ready.lock().unwrap().contains_key(&id) || !self.downloading.lock().unwrap().insert(id.clone()) {
            return;
        }
        self.note();
        let me = self.clone();
        self.rt.spawn(async move {
            {
                let _one = me.loader.lock().await;
                me.fetch(&id, &stream).await;
            }
            me.downloading.lock().unwrap().remove(&id);
            me.note();
        });
    }

    async fn fetch(&self, id: &str, stream: &model::Stream) {
        let done = self.replay.incoming(id, &stream.origin);
        let part = PathBuf::from(format!("{}.part", done.display()));
        say(&format!("downloading {} copy of {id}", stream.origin));
        let buf = self.buffered_ahead_ms.clone();
        let may_go = move || buf.load(Ordering::Relaxed) >= LOW_BUFFER_MS;
        let mut why = if stream.mime == DASH_MIME {
            self.source
                .save_dash(stream, &part, &may_go, &|_| {})
                .await
                .err()
                .map(|e| e.to_string())
        } else {
            fetch_resuming(&self.client, &stream.url, &stream.headers, &part, may_go, say).await
        };
        if why.is_none() {
            why = tokio::fs::rename(&part, &done)
                .await
                .err()
                .map(|e| format!("could not rename: {e}"));
        }
        match why {
            None => {
                let kb = std::fs::metadata(&done).map_or(0, |m| m.len() / 1024);
                self.ready
                    .lock()
                    .unwrap()
                    .insert(id.into(), (done, stream.origin.clone()));
                say(&format!("{} copy of {id} done, {kb} KB", stream.origin));
            }
            Some(why) => {
                let _ = std::fs::remove_file(&part);
                say(&format!("{} copy of {id} failed: {why}", stream.origin));
                // the link may have run out: the next look (after the next 30 s heard, no sooner than 5 minutes) asks for a new one
                self.offers.lock().unwrap().remove(id);
                self.tried
                    .lock()
                    .unwrap()
                    .insert(id.into(), (self.now)() - UPGRADE_RETRY_MS + 5 * 60_000);
            }
        }
    }

    /// Puts the finished copies of songs not busy in place; true when none of those is left.
    fn install_ready(&self, loud: bool) -> bool {
        let _g = self.installing.lock().unwrap();
        let busy = self.busy.lock().unwrap().clone();
        let ids: Vec<String> = self.ready.lock().unwrap().keys().cloned().collect();
        for id in ids.iter().filter(|id| !busy.contains(*id)) {
            let Some((file, origin)) = self.ready.lock().unwrap().get(id).cloned() else {
                continue;
            };
            let ok = self.replay.install(id, &origin, &file);
            if ok || loud {
                say(&format!(
                    "{origin} copy of {id} {}",
                    if ok { "in place" } else { "waits, the song still plays" }
                ));
            }
            if ok {
                self.ready.lock().unwrap().remove(id);
                self.offers.lock().unwrap().remove(id);
            }
        }
        self.note();
        self.ready.lock().unwrap().keys().all(|id| busy.contains(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_sound_for_eight_seconds_at_the_start_falls_back() {
        let mut w = StallWatch::new();
        w.new_song(0);
        assert!(!w.too_long(7_999));
        assert!(w.too_long(8_000));
        w.playing();
        assert!(!w.too_long(60_000));
    }

    #[test]
    fn a_stall_of_four_seconds_falls_back() {
        let mut w = StallWatch::new();
        w.new_song(0);
        w.playing();
        assert!(!w.stalled(10_000));
        assert!(!w.too_long(13_999));
        assert!(w.too_long(14_000));
    }

    #[test]
    fn two_stalls_within_thirty_seconds_fall_back_but_not_further_apart() {
        let mut w = StallWatch::new();
        w.new_song(0);
        w.playing();
        assert!(!w.stalled(1_000));
        w.playing();
        assert!(w.stalled(20_000));
        let mut v = StallWatch::new();
        v.new_song(0);
        v.playing();
        assert!(!v.stalled(1_000));
        v.playing();
        assert!(!v.stalled(40_000));
    }

    #[test]
    fn a_new_song_starts_counting_afresh() {
        let mut w = StallWatch::new();
        w.new_song(0);
        w.playing();
        w.stalled(1_000);
        w.playing();
        w.new_song(5_000);
        w.playing();
        assert!(!w.stalled(6_000));
    }

    #[test]
    fn a_download_cut_short_is_not_a_whole_song() {
        let folder = crate::testutil::TempFolder::new("whole");
        let out = folder.join("song.part");
        fn reader(bytes: usize) -> impl FnMut(&mut [u8]) -> usize {
            let mut left = bytes;
            move |b| {
                let n = left.min(b.len());
                left -= n;
                n
            }
        }
        assert!(fetch_whole(100_000, reader(100_000), &out, || true));
        assert_eq!(std::fs::metadata(&out).unwrap().len(), 100_000);
        assert!(!fetch_whole(100_000, reader(60_000), &out, || true));
        assert!(!fetch_whole(-1, reader(0), &out, || true));
    }

    #[test]
    fn looks_for_better_only_when_poorer_none_offered_and_rested() {
        let now = 10_000_000;
        assert!(should_look("youtube", 3, None, None, now));
        assert!(!should_look("monochrome", 3, None, None, now));
        assert!(!should_look("youtube", 3, Some("saavn"), None, now));
        assert!(!should_look("youtube", 3, None, Some(now - 1000), now));
        assert!(should_look("youtube", 3, None, Some(now - UPGRADE_RETRY_MS - 1), now));
        assert!(is_below(None, 2));
        assert!(!is_below(Some("saavn"), 2));
    }
}
