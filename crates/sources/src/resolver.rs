//! Caches resolved streams. A cached stream is reused only while it has more than a minute left. A song being
//! looked up already (fetched ahead, then tapped) is waited for, not looked up twice.
use crate::choose::ChoosingSource;
use crate::radio::RadioBrowser;
use crate::{ResolveRequest, Result, SourceError, Streams};
use async_trait::async_trait;
use futures_util::FutureExt;
use futures_util::future::{BoxFuture, Shared};
use model::{RadioStation, Song, SongId, Stream};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

const FRESH_MARGIN_MS: i64 = 60_000;

type Lookup = Shared<BoxFuture<'static, Result<Stream>>>;

#[derive(Default)]
struct State {
    cache: HashMap<String, Stream>,
    pending: HashMap<String, Lookup>,
    clears: u32,
    stations: HashMap<String, RadioStation>,
}

struct Inner {
    choosing: Arc<ChoosingSource>,
    radio: Arc<RadioBrowser>,
    now: Arc<dyn Fn() -> i64 + Send + Sync>,
    st: Mutex<State>,
}

pub struct Resolver {
    inner: Arc<Inner>,
}

impl Resolver {
    /// `now` is in milliseconds, the unit of `Stream::expires_at`.
    pub fn new(
        choosing: Arc<ChoosingSource>,
        radio: Arc<RadioBrowser>,
        now: Arc<dyn Fn() -> i64 + Send + Sync>,
    ) -> Arc<Resolver> {
        Arc::new(Resolver {
            inner: Arc::new(Inner {
                choosing,
                radio,
                now,
                st: Mutex::new(State::default()),
            }),
        })
    }

    /// The app calls this for the favourites at start and for every search result.
    pub fn remember_station(&self, s: &RadioStation) {
        self.inner.st.lock().unwrap().stations.insert(s.uuid.clone(), s.clone());
    }
}

fn mime_of(codec: &str) -> &'static str {
    match codec.to_uppercase().as_str() {
        "MP3" => "audio/mpeg",
        "AAC" | "AAC+" => "audio/aac",
        "OGG" => "audio/ogg",
        "FLAC" => "audio/flac",
        _ => "application/octet-stream",
    }
}

impl Inner {
    async fn radio_stream(&self, uuid: &str) -> Result<Stream> {
        let known = self.st.lock().unwrap().stations.get(uuid).cloned();
        let s = match known {
            Some(s) => s,
            None => {
                let s = self.radio.station(uuid).await?.ok_or(SourceError::NotFound)?;
                self.st.lock().unwrap().stations.insert(uuid.to_string(), s.clone());
                s
            }
        };
        Ok(Stream {
            url: s.url,
            mime: mime_of(&s.codec).to_string(),
            bitrate: Some(s.bitrate).filter(|b| *b > 0),
            sample_rate: None,
            headers: vec![],
            origin: "radio".into(),
            expires_at: None,
        })
    }

    async fn get(self: &Arc<Self>, song: &Song, req: ResolveRequest) -> Result<Stream> {
        if song.id.is_local() {
            return Err(SourceError::NotNetwork);
        }
        if let Some(uuid) = song.id.0.strip_prefix("radio:") {
            return self.radio_stream(uuid).await;
        }
        let key = if req.low {
            format!("{}|low", song.id.0)
        } else {
            song.id.0.clone()
        };
        let now = (self.now)();
        let patient = req.patient && self.choosing.waits_for_best();
        let lookup = {
            let mut st = self.st.lock().unwrap();
            if let Some(c) = st.cache.get(&key)
                && c.expires_at.is_none_or(|e| e - now > FRESH_MARGIN_MS)
                && req.prefer.as_ref().is_none_or(|p| *p == c.origin)
            {
                return Ok(c.clone());
            }
            // a lookup from before a clear is neither joined nor kept
            let as_of = st.clears;
            let running = format!("{as_of}|{key}|{:?}|{patient}", req.prefer);
            st.pending
                .entry(running.clone())
                .or_insert_with(|| {
                    let me = self.clone();
                    let (song, key, running) = (song.clone(), key.clone(), running.clone());
                    async move {
                        let r = me
                            .choosing
                            .resolve(&song, req.low, req.patient, req.prefer.as_deref())
                            .await;
                        let mut st = me.st.lock().unwrap();
                        st.pending.remove(&running);
                        if let Ok(s) = &r
                            && st.clears == as_of
                        {
                            st.cache.insert(key, s.clone());
                        }
                        r
                    }
                    .boxed()
                    .shared()
                })
                .clone()
        };
        lookup.await
    }
}

fn known_in(st: &State, id: &SongId) -> Option<Stream> {
    st.cache
        .get(&id.0)
        .or_else(|| st.cache.get(&format!("{}|low", id.0)))
        .cloned()
}

#[async_trait]
impl Streams for Resolver {
    async fn get(&self, song: &Song, req: ResolveRequest) -> Result<Stream> {
        self.inner.get(song, req).await
    }

    async fn prefetch(&self, song: &Song, low: bool) {
        if song.id.is_local() {
            return;
        }
        let req = ResolveRequest {
            low,
            patient: true,
            prefer: None,
        };
        let _ = self.inner.get(song, req).await;
    }

    fn warm(&self, songs: Vec<Song>, low: bool) {
        for song in songs {
            let me = self.inner.clone();
            tokio::spawn(async move {
                if !song.id.is_local() {
                    let _ = me
                        .get(
                            &song,
                            ResolveRequest {
                                low,
                                patient: true,
                                prefer: None,
                            },
                        )
                        .await;
                }
            });
        }
    }

    async fn find_better(&self, song: &Song, than: Option<&str>) -> Option<Stream> {
        self.inner.choosing.find_better(song, than).await
    }

    /// Replaces the stream kept for a song, when a better copy of it has been found.
    fn put(&self, id: &SongId, stream: Stream) {
        self.inner.st.lock().unwrap().cache.insert(id.0.clone(), stream);
    }

    fn known(&self, id: &SongId) -> Option<Stream> {
        known_in(&self.inner.st.lock().unwrap(), id)
    }

    /// `origin`: the source of the file really playing; a figure noted for another source's copy doesn't count.
    fn known_kbps(&self, id: &SongId, origin: Option<&str>) -> Option<u32> {
        self.known(id)
            .filter(|s| origin.is_none_or(|o| s.origin == o))
            .and_then(|s| s.bitrate)
            .filter(|b| *b > 0)
    }

    fn known_origin(&self, id: &SongId) -> Option<String> {
        self.known(id).map(|s| s.origin)
    }

    fn invalidate(&self, id: &SongId) {
        let mut st = self.inner.st.lock().unwrap();
        st.cache.remove(&id.0);
        st.cache.remove(&format!("{}|low", id.0));
    }

    /// Forgets every stream, for when the songs should come from elsewhere from now on.
    fn clear(&self) {
        let mut st = self.inner.st.lock().unwrap();
        st.clears += 1;
        st.cache.clear();
    }

    fn best_rank(&self) -> u8 {
        self.inner.choosing.best_rank()
    }
}
