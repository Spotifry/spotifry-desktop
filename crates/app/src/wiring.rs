//! The traits other lanes leave to the app, implemented over the store and the sources.

use audio::{BoxFuture, ResolveOptions};
use futures_util::stream::BoxStream;
use model::{PlaylistId, Song, SongId, Stream, Trim};
use sources::{Catalog, SearchType, SmartAnswer, Streams};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use store::{PrefValue, PrefsFile};

const DAY_MS: i64 = 86_400_000;

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// A failed call is logged and read as nothing.
fn or_log<T: Default>(what: &str, r: store::Result<T>) -> T {
    r.unwrap_or_else(|e| {
        log::warn!("{what}: {e}");
        T::default()
    })
}

/// SQLite blocks, so database calls from async code run on the blocking pool.
async fn off_thread<T: Default + Send + 'static>(
    what: &'static str,
    f: impl FnOnce() -> store::Result<T> + Send + 'static,
) -> T {
    match tokio::task::spawn_blocking(f).await {
        Ok(r) => or_log(what, r),
        Err(e) => {
            log::warn!("{what}: {e}");
            T::default()
        }
    }
}

pub struct PrefsAdapter(pub PrefsFile);

impl PrefsAdapter {
    fn commit(&self, e: store::PrefsEdit) {
        if let Err(e) = e.commit() {
            log::warn!("prefs: couldn't write: {e}");
        }
    }
}

/// `PrefsFile` writes the file on every commit, so each put is already saved and `save` has nothing left to do.
impl audio::Prefs for PrefsAdapter {
    fn get_bool(&self, key: &str) -> Option<bool> {
        match self.0.get(key)? {
            PrefValue::Bool(v) => Some(v),
            _ => None,
        }
    }
    fn get_int(&self, key: &str) -> Option<i32> {
        match self.0.get(key)? {
            PrefValue::Int(v) => Some(v),
            _ => None,
        }
    }
    fn get_float(&self, key: &str) -> Option<f32> {
        match self.0.get(key)? {
            PrefValue::Float(v) => Some(v),
            _ => None,
        }
    }
    fn get_string(&self, key: &str) -> Option<String> {
        self.0.get_string(key)
    }
    fn contains(&self, key: &str) -> bool {
        self.0.contains(key)
    }
    fn put_bool(&mut self, key: &str, v: bool) {
        self.commit(self.0.edit().put_bool(key, v));
    }
    fn put_int(&mut self, key: &str, v: i32) {
        self.commit(self.0.edit().put_int(key, v));
    }
    fn put_float(&mut self, key: &str, v: f32) {
        self.commit(self.0.edit().put_float(key, v));
    }
    fn put_string(&mut self, key: &str, v: Option<&str>) {
        self.commit(self.0.edit().put_string(key, v));
    }
    fn remove(&mut self, key: &str) {
        self.commit(self.0.edit().remove(key));
    }
    fn copy_key(&mut self, from: &str, to: &str) {
        let e = self.0.edit();
        self.commit(match self.0.get(from) {
            Some(v) => e.put(to, v),
            None => e.remove(to),
        });
    }
    fn save(&mut self) {}
}

pub struct SavedSongsAdapter(pub store::Db);

impl audio::SavedSongs for SavedSongsAdapter {
    fn upsert(&self, song: &Song) {
        or_log("upsert song", self.0.upsert_song(song));
    }
    fn mark_saved(&self, id: &SongId, file: &Path, thumb: Option<&Path>, at: i64) {
        or_log("mark saved", self.0.mark_saved(&id.0, file, thumb, at));
    }
    fn clear_saved(&self, id: &SongId) {
        or_log("clear saved", self.0.clear_saved(&id.0));
    }
    fn get(&self, id: &SongId) -> Option<Song> {
        or_log("read song", self.0.song(&id.0))
    }
    fn saved_ids(&self) -> HashSet<String> {
        or_log("saved ids", self.0.saved_ids())
            .into_iter()
            .map(|i| i.0)
            .collect()
    }
}

pub struct LibraryAdapter {
    pub db: store::Db,
    pub settings: store::Settings,
}

impl audio::PlayerLibrary for LibraryAdapter {
    fn local_file(&self, song: &Song) -> Option<PathBuf> {
        or_log("local file", self.db.local_file(song))
    }
    fn not_suggested(&self) -> HashSet<String> {
        self.settings.not_suggested().into_iter().collect()
    }
    fn recently_played(&self) -> BoxFuture<'_, HashSet<String>> {
        let db = self.db.clone();
        Box::pin(async move {
            let ids = off_thread("played since", move || db.played_since(now_ms() - DAY_MS)).await;
            ids.into_iter().map(|i| i.0).collect()
        })
    }
}

pub struct SourceAdapter(pub Arc<sources::Sources>);

pub fn audio_error(e: sources::SourceError) -> audio::SourceError {
    use sources::SourceError as S;
    match e {
        S::NoAudio(_) | S::NotFound => audio::SourceError::Gone,
        S::Network(t) => audio::SourceError::Network(t),
        other => audio::SourceError::Other(other.to_string()),
    }
}

/// `None`: the lookup failed, ask next play. `Some(None)`: nothing to trim.
pub fn smart_answer(a: Option<SmartAnswer>) -> Option<Option<Trim>> {
    a.map(|a| match a {
        SmartAnswer::Trim(t) => Some(t),
        SmartAnswer::Nothing => None,
    })
}

impl audio::StreamSource for SourceAdapter {
    fn resolve<'a>(
        &'a self,
        song: &'a Song,
        opts: ResolveOptions,
    ) -> BoxFuture<'a, Result<Stream, audio::SourceError>> {
        let req = sources::ResolveRequest {
            low: opts.low,
            patient: opts.patient,
            prefer: opts.prefer,
        };
        Box::pin(async move { self.0.streams.get(song, req).await.map_err(audio_error) })
    }
    fn invalidate(&self, id: &SongId) {
        self.0.streams.invalidate(id);
    }
    fn prefetch(&self, song: &Song) {
        let (src, song) = (self.0.clone(), song.clone());
        match tokio::runtime::Handle::try_current() {
            Ok(rt) => drop(rt.spawn(async move { src.streams.prefetch(&song, false).await })),
            Err(_) => log::warn!("prefetch: no runtime"),
        }
    }
    fn related<'a>(&'a self, song: &'a Song) -> BoxFuture<'a, Result<Vec<Song>, audio::SourceError>> {
        Box::pin(async move { self.0.youtube.related(song).await.map_err(audio_error) })
    }
    fn find_better<'a>(&'a self, song: &'a Song, than: &'a str) -> BoxFuture<'a, Option<Stream>> {
        self.0.streams.find_better(song, Some(than))
    }
    fn best_rank(&self) -> u8 {
        self.0.streams.best_rank()
    }
    fn save_dash<'a>(
        &'a self,
        stream: &'a Stream,
        dest: &'a Path,
        may_go: &'a (dyn Fn() -> bool + Send + Sync),
        progress: &'a (dyn Fn(f32) + Send + Sync),
    ) -> BoxFuture<'a, Result<(), audio::SourceError>> {
        Box::pin(async move {
            sources::lossless::dash::save_dash(&self.0.http, &stream.url, dest, may_go, progress)
                .await
                .map_err(audio_error)
        })
    }
    fn cover_urls(&self, song: &Song) -> Vec<String> {
        let Some(cover) = song.thumbnail_url.clone() else {
            return Vec::new();
        };
        let large = sources::youtube::links::art_at(&cover, true);
        if large == cover {
            vec![cover]
        } else {
            vec![large, cover]
        }
    }
    fn smart_trim<'a>(&'a self, song: &'a Song) -> BoxFuture<'a, Option<Option<Trim>>> {
        Box::pin(async move { smart_answer(self.0.smart_trim(song).await) })
    }
    fn dash_bytes(&self, stream: &Stream) -> Option<BoxStream<'static, std::io::Result<bytes::Bytes>>> {
        (stream.mime == sources::lossless::DASH_MIME)
            .then(|| sources::lossless::dash::flac_stream(&self.0.http, &stream.url))
    }
}

pub struct SimilarAdapter(pub Arc<dyn Catalog>);

impl store::SimilarSource for SimilarAdapter {
    async fn first_song(&self, query: &str) -> Option<Song> {
        let found = self.0.search(query, SearchType::Songs).await.ok()?;
        found.into_iter().next().map(|t| t.song)
    }
    async fn related(&self, seed: &Song) -> Result<Vec<Song>, String> {
        self.0.related(seed).await.map_err(|e| e.to_string())
    }
}

pub struct YearAdapter(pub store::Store);

#[async_trait::async_trait]
impl sources::YearBook for YearAdapter {
    async fn play_counts(&self) -> HashMap<String, u32> {
        let db = self.0.db.clone();
        let counts = off_thread("play counts", move || db.listen_play_counts()).await;
        counts.into_iter().map(|(id, n)| (id.0, n)).collect()
    }
    async fn known_years(&self) -> Vec<(String, Option<u16>, i64)> {
        let db = self.0.db.clone();
        let years = off_thread("known years", move || db.all_years()).await;
        years
            .into_iter()
            .map(|y| (y.song_id.0, y.year.and_then(|y| u16::try_from(y).ok()), y.checked_at))
            .collect()
    }
    async fn song(&self, id: &str) -> Option<Song> {
        let (db, id) = (self.0.db.clone(), id.to_string());
        off_thread("read song", move || db.song(&id)).await
    }
    async fn put_year(&self, id: &str, year: Option<u16>, checked_at: i64) {
        let db = self.0.db.clone();
        let y = store::SongYear {
            song_id: SongId(id.to_string()),
            year: year.map(i32::from),
            checked_at,
        };
        off_thread("put year", move || db.put_year(&y)).await
    }
}

pub struct ImportAdapter(pub store::Store);

#[async_trait::async_trait]
impl sources::ImportSink for ImportAdapter {
    /// 0 when the database refused; adding songs to it then fails and is logged.
    async fn create_playlist(&self, name: &str) -> i64 {
        let (db, name) = (self.0.db.clone(), name.to_string());
        off_thread("create playlist", move || {
            db.create_playlist(&name, now_ms()).map(|p| p.0)
        })
        .await
    }
    async fn add_song(&self, playlist: i64, song: &Song) {
        let (db, song) = (self.0.db.clone(), song.clone());
        off_thread("add to playlist", move || {
            db.upsert_song(&song)?;
            db.add_to_playlist(PlaylistId(playlist), &song.id.0, now_ms())
        })
        .await
    }
    async fn delete_playlist(&self, playlist: i64) {
        let db = self.0.db.clone();
        off_thread("delete playlist", move || db.delete_playlist(PlaylistId(playlist))).await
    }
}

/// Bad JSON in a raw setting reads as empty.
pub fn source_settings(s: &store::Settings) -> sources::SourceSettings {
    let raw = |r: Option<String>| r.unwrap_or_default();
    sources::SourceSettings {
        jiosaavn: s.jiosaavn(),
        monochrome: s.monochrome(),
        add_ons: sources::lossless::parse_add_ons(&raw(s.add_ons_raw())),
        add_on_names: serde_json::from_str(&raw(s.add_on_names_raw())).unwrap_or_default(),
        lossless_order: serde_json::from_str(&raw(s.lossless_order_raw())).unwrap_or_default(),
        lyrics_off: s.lyrics_off().into_iter().collect(),
        lyrics_order: s.lyrics_order(),
        fanart_key: s.fanart_key().unwrap_or_default(),
        metered: false,
    }
}

pub fn listen_write(w: audio::ListenWrite) -> store::ListenWrite {
    match w {
        audio::ListenWrite::New {
            started_at,
            song_id,
            seconds,
        } => store::ListenWrite::New(store::Listen {
            started_at,
            song_id: SongId(song_id),
            seconds_heard: seconds.max(0) as u32,
            skipped: false,
        }),
        audio::ListenWrite::Heard {
            started_at,
            seconds,
            skipped,
        } => store::ListenWrite::Heard {
            started_at,
            seconds: seconds.max(0) as u32,
            skipped,
        },
    }
}

/// Writes the player's history and play counts one at a time, so they land in order.
pub fn spawn_play_events(
    rt: &tokio::runtime::Handle,
    store: store::Store,
    mut events: tokio::sync::mpsc::UnboundedReceiver<audio::PlayEvent>,
) {
    rt.spawn(async move {
        while let Some(e) = events.recv().await {
            let db = store.db.clone();
            match e {
                audio::PlayEvent::SongStarted(s) if audio::is_radio_id(&s.id.0) => {}
                audio::PlayEvent::SongStarted(s) => {
                    off_thread("record played", move || db.record_played(&s, now_ms())).await
                }
                audio::PlayEvent::Listen(w) => store.listen_log.write(listen_write(w)),
                audio::PlayEvent::PlayCounted(id) => {
                    off_thread("count play", move || db.count_play(&id.0, now_ms())).await
                }
            }
        }
    });
}
