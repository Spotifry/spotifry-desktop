//! Spotify or YouTube link in, playlist out. Runs on the shared runtime, so switching pages does not stop it.

use super::spotify::{SpotifyPlaylist, SpotifyTrack, fetch_spotify, match_track, spotify_playlist_id};
use crate::youtube::{MIX_LIMIT, YouTube, YouTubePlaylist, youtube_playlist_url};
use crate::{Catalog, Http, Result, Song, SourceError};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::Instant;

const PARALLEL: usize = 3;
const OPEN_FAILED: &str = "Couldn't open that playlist. Check it's public and you're online.";
const EMPTY: &str = "That playlist has no songs.";
const PRIVATE: &str = "That playlist is private or needs sign-in. Only public playlists can be imported.";
const NOTHING_FOUND: &str = "None of the songs were found on YouTube. Check you're online, then try again.";

#[derive(Clone, Debug, PartialEq)]
pub enum ImportState {
    Closed,
    Input {
        error: Option<String>,
    },
    Opening,
    /// `recent` is newest first; a `None` found is the song being looked up now.
    Running {
        name: String,
        done: usize,
        total: usize,
        seconds_left: Option<u64>,
        recent: Vec<(SpotifyTrack, Option<bool>)>,
    },
    /// `note`: what a YouTube import left out, if anything.
    Done {
        playlist_id: i64,
        name: String,
        added: usize,
        total: usize,
        missing: Vec<SpotifyTrack>,
        note: Option<String>,
    },
    Failed {
        message: String,
    },
}

/// `app` implements this over the database.
#[async_trait::async_trait]
pub trait ImportSink: Send + Sync {
    async fn create_playlist(&self, name: &str) -> i64;
    /// Upserts the song row, then adds it.
    async fn add_song(&self, playlist: i64, song: &Song);
    async fn delete_playlist(&self, playlist: i64);
}

/// Where the lists and the YouTube searches come from; tests swap it.
#[async_trait::async_trait]
pub trait ImportSource: Send + Sync {
    fn catalog(&self) -> &dyn Catalog;
    async fn spotify(&self, id: &str) -> Result<SpotifyPlaylist>;
    async fn youtube(&self, url: &str) -> Result<YouTubePlaylist>;
}

struct Real {
    youtube: Arc<YouTube>,
    http: Http,
}

#[async_trait::async_trait]
impl ImportSource for Real {
    fn catalog(&self) -> &dyn Catalog {
        &*self.youtube
    }
    async fn spotify(&self, id: &str) -> Result<SpotifyPlaylist> {
        fetch_spotify(&self.http, id).await
    }
    async fn youtube(&self, url: &str) -> Result<YouTubePlaylist> {
        self.youtube.import_playlist(url).await
    }
}

#[derive(Default)]
struct Job {
    task: Option<JoinHandle<()>>,
    /// The playlist being filled, and how many songs it holds so far.
    importing: Option<(i64, usize)>,
}

struct Inner {
    source: Arc<dyn ImportSource>,
    sink: Arc<dyn ImportSink>,
    rt: Handle,
    state: watch::Sender<ImportState>,
    leftover: watch::Sender<Option<ImportState>>,
    job: Mutex<Job>,
}

#[derive(Clone)]
pub struct PlaylistImport(Arc<Inner>);

impl PlaylistImport {
    pub fn new(youtube: Arc<YouTube>, http: Http, sink: Arc<dyn ImportSink>, rt: Handle) -> Self {
        Self::with_source(Arc::new(Real { youtube, http }), sink, rt)
    }

    pub fn with_source(source: Arc<dyn ImportSource>, sink: Arc<dyn ImportSink>, rt: Handle) -> Self {
        Self(Arc::new(Inner {
            source,
            sink,
            rt,
            state: watch::channel(ImportState::Closed).0,
            leftover: watch::channel(None).0,
            job: Mutex::default(),
        }))
    }

    pub fn state(&self) -> watch::Receiver<ImportState> {
        self.0.state.subscribe()
    }

    /// The finished import minus the songs already sent to Search, so the rest can be searched later.
    pub fn leftover(&self) -> watch::Receiver<Option<ImportState>> {
        self.0.leftover.subscribe()
    }

    pub fn open(&self) {
        self.0.state.send_if_modified(|s| {
            let closed = *s == ImportState::Closed;
            if closed {
                *s = ImportState::Input { error: None };
            }
            closed
        });
    }

    /// Closing while it runs stops it; the songs found so far stay (an empty playlist goes).
    pub fn close(&self) {
        self.stop(false);
        self.0.state.send_replace(ImportState::Closed);
        self.0.leftover.send_replace(None);
    }

    /// Stops and removes the playlist it was filling, as if the import never happened.
    pub fn cancel(&self) {
        self.stop(true);
        self.0.state.send_replace(ImportState::Closed);
    }

    pub fn retry(&self) {
        self.0.state.send_replace(ImportState::Input { error: None });
    }

    /// Search for one not-found song: the sheet hides, the others stay for `review`.
    pub fn search_for(&self, track: &SpotifyTrack) {
        let done = self.0.state.borrow().clone();
        self.close();
        if let ImportState::Done {
            playlist_id,
            name,
            added,
            total,
            mut missing,
            note,
        } = done
        {
            if let Some(i) = missing.iter().position(|t| t == track) {
                missing.remove(i);
            }
            if !missing.is_empty() {
                let left = ImportState::Done {
                    playlist_id,
                    name,
                    added,
                    total,
                    missing,
                    note,
                };
                self.0.leftover.send_replace(Some(left));
            }
        }
    }

    pub fn review(&self) {
        if let Some(left) = self.0.leftover.borrow().clone() {
            self.0.state.send_replace(left);
        }
    }

    pub fn start(&self, link: &str) {
        let inner = self.0.clone();
        let link = link.to_string();
        // a closed earlier import is kept; Cancel must not delete it
        let mut job = inner.job.lock().unwrap();
        job.importing = None;
        if let Some(url) = youtube_playlist_url(&link) {
            job.task = Some(self.0.rt.spawn(run_youtube(inner.clone(), url)));
        } else if let Some(id) = spotify_playlist_id(&link) {
            job.task = Some(self.0.rt.spawn(run_spotify(inner.clone(), id)));
        } else {
            self.0.state.send_replace(ImportState::Input {
                error: Some("That isn't a Spotify or YouTube playlist link".into()),
            });
        }
    }

    fn stop(&self, always_delete: bool) {
        let (task, importing) = {
            let mut job = self.0.job.lock().unwrap();
            (job.task.take(), job.importing.take())
        };
        if let Some(t) = task {
            t.abort();
        }
        if let Some((id, added)) = importing
            && (always_delete || added == 0)
        {
            let sink = self.0.sink.clone();
            self.0.rt.spawn(async move { sink.delete_playlist(id).await });
        }
    }
}

fn failed(inner: &Inner, message: &str) {
    inner.state.send_replace(ImportState::Failed {
        message: message.into(),
    });
}

async fn run_youtube(inner: Arc<Inner>, url: String) {
    inner.state.send_replace(ImportState::Opening);
    let list = match inner.source.youtube(&url).await {
        Ok(l) => l,
        Err(SourceError::Refused(_)) => return failed(&inner, PRIVATE),
        Err(_) => return failed(&inner, OPEN_FAILED),
    };
    if list.songs.is_empty() {
        return failed(&inner, EMPTY);
    }
    let id = inner.sink.create_playlist(&list.name).await;
    inner.job.lock().unwrap().importing = Some((id, 0));
    for (i, song) in list.songs.iter().enumerate() {
        inner.sink.add_song(id, song).await;
        inner.job.lock().unwrap().importing = Some((id, i + 1));
    }
    inner.job.lock().unwrap().importing = None;
    let note = [
        (list.skipped > 0).then(|| format!("{} skipped: unavailable or too long.", list.skipped)),
        list.capped
            .then(|| format!("Mixes never end, so only the first {MIX_LIMIT} were taken.")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" ");
    inner.state.send_replace(ImportState::Done {
        playlist_id: id,
        name: list.name,
        added: list.songs.len(),
        total: list.songs.len() + list.skipped,
        missing: Vec::new(),
        note: (!note.is_empty()).then_some(note),
    });
}

async fn run_spotify(inner: Arc<Inner>, spotify_id: String) {
    inner.state.send_replace(ImportState::Opening);
    let list = match inner.source.spotify(&spotify_id).await {
        Ok(l) => l,
        Err(_) => return failed(&inner, OPEN_FAILED),
    };
    if list.tracks.is_empty() {
        return failed(&inner, EMPTY);
    }
    let id = inner.sink.create_playlist(&list.name).await;
    inner.job.lock().unwrap().importing = Some((id, 0));
    let total = list.tracks.len();
    let (mut recent, mut missing, mut added, mut done) = (VecDeque::new(), Vec::new(), 0, 0);
    let started = Instant::now();
    // 3 searches at a time: about 3x faster, still a polite rate. Added in Spotify's order.
    for group in list.tracks.chunks(PARALLEL) {
        let left =
            (done > 0).then(|| started.elapsed().as_millis() as u64 / done as u64 * (total - done) as u64 / 1000);
        for t in group {
            recent.push_front((t.clone(), None));
        }
        inner.state.send_replace(ImportState::Running {
            name: list.name.clone(),
            done,
            total,
            seconds_left: left,
            recent: recent.iter().take(5).cloned().collect(),
        });
        // a failed search counts as not found; offline mid-import gives a long not-found list
        let catalog = inner.source.catalog();
        let found = futures_util::future::join_all(
            group
                .iter()
                .map(|t| async move { match_track(catalog, t).await.ok().flatten() }),
        )
        .await;
        for (k, (track, song)) in group.iter().zip(found).enumerate() {
            recent[group.len() - 1 - k].1 = Some(song.is_some());
            match song {
                Some(song) => {
                    inner.sink.add_song(id, &song).await;
                    added += 1;
                    inner.job.lock().unwrap().importing = Some((id, added));
                }
                None => missing.push(track.clone()),
            }
        }
        done += group.len();
        recent.truncate(5);
    }
    inner.job.lock().unwrap().importing = None;
    if added == 0 {
        inner.sink.delete_playlist(id).await;
        return failed(&inner, NOTHING_FOUND);
    }
    inner.state.send_replace(ImportState::Done {
        playlist_id: id,
        name: list.name,
        added,
        total,
        missing,
        note: None,
    });
}
