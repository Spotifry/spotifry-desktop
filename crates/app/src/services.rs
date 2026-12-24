use crate::wiring::{
    ImportAdapter, LibraryAdapter, PrefsAdapter, SavedSongsAdapter, SimilarAdapter, SourceAdapter, source_settings,
    spawn_play_events,
};
use crate::{DataMsg, Msg, RestoreView, SettingsView};
use audio::{OutputMode, StreamSource};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

/// The other lanes' handles, made once at start (06.2).
pub struct Services {
    pub rt: tokio::runtime::Handle,
    pub store: store::Store,
    pub sources: Arc<sources::Sources>,
    pub catalog: Arc<dyn sources::Catalog>,
    pub lyrics: Arc<dyn sources::LyricsLookup>,
    pub radio: Arc<dyn sources::RadioLookup>,
    pub player: audio::PlayerHandle,
    pub downloads: Arc<audio::Downloads>,
    pub bulk: audio::saving::bulk::BulkSave,
    pub folder: Arc<audio::MusicFolder>,
    pub replay: Arc<audio::stream::replay::ReplayStore>,
    pub output: tokio::sync::watch::Receiver<Option<audio::SoundOutput>>,
    pub for_you: Arc<store::ForYouShelf<SimilarAdapter>>,
    pub import: Arc<sources::PlaylistImport>,
    /// The lossless add-ons; only the real sources have them (06's `sources` replaces this).
    pub add_ons: Option<Arc<sources::lossless::AddOns>>,
    /// The real sources (AutoEq list for the Equalizer); `None` with the fakes.
    pub real: Option<Arc<sources::Sources>>,
    /// Opens a link in the browser; the fakes only record it.
    pub open_url: platform::updates::Opener,
    pub sync: crate::PhoneSync,
    pub post: Post,
}

#[allow(clippy::large_enum_variant)] // Msg is big; boxing it gains nothing for a few events a second
pub enum UserEvent {
    Msg(Msg),
    Wake,
}

/// Sends a message to the UI thread from anywhere and wakes it; `engine::App::wake` drains the channel.
#[derive(Clone)]
pub struct Post {
    tx: UnboundedSender<UserEvent>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Post {
    /// `wake` is `WindowCtl::waker()` in the app and a no-op in tests (an `engine::Waker` can't be made outside a window).
    pub fn new(tx: UnboundedSender<UserEvent>, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self { tx, wake }
    }

    pub fn send(&self, m: Msg) {
        let _ = self.tx.send(UserEvent::Msg(m));
        (self.wake)();
    }

    /// Also `platform::Wake`'s shape, so 08 can hand it on as is.
    pub fn waker(&self) -> Arc<dyn Fn() + Send + Sync> {
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        Arc::new(move || {
            let _ = tx.send(UserEvent::Wake);
            wake();
        })
    }
}

/// What the player and the screens read songs and lyrics through: the real `Sources`, or a fake in tests.
pub struct SourceParts {
    pub catalog: Arc<dyn sources::Catalog>,
    pub lyrics: Arc<dyn sources::LyricsLookup>,
    pub radio: Arc<dyn sources::RadioLookup>,
    pub stream: Arc<dyn StreamSource>,
    /// Better copies the sources find after a song started.
    pub better: Option<UnboundedReceiver<(model::Song, model::Stream)>>,
    /// Real sources even with the fakes (built offline), for what needs the concrete type.
    pub sources: Arc<sources::Sources>,
    /// False with the fakes: nothing at start may reach the network (release years, playlist services).
    pub real: bool,
}

/// Real sources that only the screens' few concrete uses reach; their folders go under `dir`.
pub fn offline_sources(dir: &std::path::Path) -> Arc<sources::Sources> {
    let config = sources::SourcesConfig {
        app_version: env!("CARGO_PKG_VERSION").into(),
        data_dir: dir.join("sources"),
        cache_dir: dir.join("sources"),
    };
    let (_tx, settings) = tokio::sync::watch::channel(sources::SourceSettings::default());
    let (better, _) = tokio::sync::mpsc::unbounded_channel();
    Arc::new(sources::Sources::new(config, settings, better))
}

/// Copies a saved song into `music` (02.22); None when the song has no saved file or the copy failed.
pub fn export_saved(db: &store::Db, music: &std::path::Path, song: &model::Song) -> Option<std::path::PathBuf> {
    let row = db.song(&song.id.0).ok().flatten()?;
    store::export_to_music(
        music,
        row.file_path.as_deref()?,
        &song.title,
        &song.artist,
        row.thumb_path.as_deref(),
    )
}

impl SourceParts {
    pub fn fake(fake: sources::FakeSources, cache_root: &std::path::Path) -> Self {
        let fake = Arc::new(fake);
        Self {
            catalog: fake.clone(),
            lyrics: fake.clone(),
            radio: fake,
            stream: Arc::new(audio::fake::FakeStreamSource::new(cache_root)),
            better: None,
            sources: offline_sources(cache_root),
            real: false,
        }
    }

    /// Steps 6 of the start order: the sources read the listener's settings through a watch that follows every change.
    pub fn real(store: &store::Store, config: sources::SourcesConfig) -> Self {
        let (settings_tx, settings_rx) = tokio::sync::watch::channel(source_settings(&store.settings));
        let (better_tx, better_rx) = tokio::sync::mpsc::unbounded_channel();
        let src = Arc::new(sources::Sources::new(config, settings_rx, better_tx));
        // locked songs need the YouTube player prepared, which is slow; do it before one is played
        let yt = src.youtube.clone();
        tokio::spawn(async move { yt.warm_links().await });
        let (settings, mut changes, streams) = (store.settings.clone(), store.settings.changes(), src.streams.clone());
        tokio::spawn(async move {
            while changes.changed().await.is_ok() {
                let new = source_settings(&settings);
                let old = settings_tx.send_replace(new.clone());
                if streams_changed(&old, &new) {
                    sources::Streams::clear(&*streams);
                }
            }
        });
        Self {
            catalog: src.youtube.clone(),
            lyrics: src.lyrics.clone(),
            radio: src.radio.clone(),
            stream: Arc::new(SourceAdapter(src.clone())),
            better: Some(better_rx),
            sources: src,
            real: true,
        }
    }
}

/// Streams found under the old sources must not be reused once these change.
fn streams_changed(a: &sources::SourceSettings, b: &sources::SourceSettings) -> bool {
    (a.jiosaavn, a.monochrome, &a.add_ons) != (b.jiosaavn, b.monochrome, &b.add_ons)
}

/// Imports with the fake sources: searches work, the playlist services say no.
pub(crate) struct NoImport(pub Arc<dyn sources::Catalog>);

#[async_trait::async_trait]
impl sources::ImportSource for NoImport {
    fn catalog(&self) -> &dyn sources::Catalog {
        &*self.0
    }
    async fn spotify(&self, _: &str) -> sources::Result<sources::SpotifyPlaylist> {
        Err(sources::SourceError::NotFound)
    }
    async fn youtube(&self, _: &str) -> sources::Result<sources::youtube::YouTubePlaylist> {
        Err(sources::SourceError::NotFound)
    }
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

impl Services {
    /// Steps 5 to 7 of the start order, on the real data folder.
    pub fn start(rt: &tokio::runtime::Handle, post: Post) -> anyhow::Result<Services> {
        let paths = store::DataPaths::system();
        let config = sources::SourcesConfig {
            app_version: env!("CARGO_PKG_VERSION").into(),
            data_dir: paths.root.clone(),
            cache_dir: paths.cache_root.clone(),
        };
        let (output, sync) = (OutputMode::Device(None), crate::SyncOptions::default());
        Self::start_at(rt, post, paths, output, sync, move |s| SourceParts::real(s, config))
    }

    /// `make_sources` runs once the store is open and the runtime is entered.
    pub fn start_at(
        rt: &tokio::runtime::Handle,
        post: Post,
        paths: store::DataPaths,
        output: OutputMode,
        sync: crate::SyncOptions,
        make_sources: impl FnOnce(&store::Store) -> SourceParts,
    ) -> anyhow::Result<Services> {
        // some of audio's constructors spawn on the current runtime
        let _in_rt = rt.enter();
        let store = store::Store::open(paths)?;
        let (data_dir, cache_dir) = (store.paths.root.clone(), store.paths.cache_root.clone());
        let src = make_sources(&store);
        let client = reqwest::Client::new();
        let prefs = || Box::new(PrefsAdapter(store.prefs.clone()));

        let settings = store.settings.clone();
        // a saved device that's unplugged now falls back to the default inside the player
        let output = match output {
            OutputMode::Device(None) => OutputMode::Device(settings.output_device()),
            o => o,
        };
        let replay = Arc::new(audio::stream::replay::ReplayStore::new(
            client.clone(),
            rt.clone(),
            cache_dir.join("replay"),
            Arc::new({
                let s = settings.clone();
                move || s.cache_mb().max(0) as u32
            }),
        ));
        // the cache used to live in the roaming profile on Windows; it is only a cache, so the old copy goes
        if cfg!(windows) && cache_dir != data_dir {
            let old = data_dir.join("replay");
            rt.spawn_blocking(move || drop(std::fs::remove_dir_all(old)));
        }
        let buffered = Arc::new(AtomicU64::new(0));
        let better = Arc::new(audio::stream::better::BetterCopies::new(
            client.clone(),
            src.stream.clone(),
            replay.clone(),
            buffered.clone(),
            rt.clone(),
            Arc::new(now_ms),
        ));
        if let Some(mut offers) = src.better {
            let better = better.clone();
            rt.spawn(async move {
                while let Some((song, stream)) = offers.recv().await {
                    better.offer(&song, stream);
                }
            });
        }
        let (player, events) = audio::spawn_player(
            rt,
            audio::PlayerDeps {
                source: src.stream.clone(),
                library: Arc::new(LibraryAdapter {
                    db: store.db.clone(),
                    settings: settings.clone(),
                }),
                trims: audio::TrimStore::new(Box::new(PrefsAdapter(store.trims.clone()))),
                smart_trims: audio::SmartTrims::new(Box::new(PrefsAdapter(store.smart_trims.clone()))),
                levels: audio::LevelStore::new(Box::new(PrefsAdapter(store.loudness.clone()))),
                replay: replay.clone(),
                better,
                buffered_ahead_ms: buffered,
                last_queue_file: Some(data_dir.join("last_queue.json")),
                output,
                sound: audio::SoundSettings::read(&*prefs()),
            },
        );
        player.send(audio::Command::SetVolume(settings.volume() as f32 / 100.0));
        spawn_play_events(rt, store.clone(), events);

        let downloads = Arc::new(audio::Downloads::new(
            store.paths.songs_dir(),
            client,
            src.stream,
            Arc::new(SavedSongsAdapter(store.db.clone())),
            rt.clone(),
            Arc::new({
                let s = settings.clone();
                move || s.save_low()
            }),
            Arc::new(String::new),
        ));
        let (hide_tx, hide_rx) = tokio::sync::watch::channel(settings.hide_non_music());
        let folder = Arc::new(audio::MusicFolder::new(
            data_dir.join("music_folder.json"),
            settings.music_folder(),
            hide_rx,
        ));
        let bulk = {
            let (d1, d2) = (downloads.clone(), downloads.clone());
            let (db, copies_to) = (store.db.clone(), folder.clone());
            audio::saving::bulk::BulkSave::new(
                rt.clone(),
                Arc::new(move |song, normal| {
                    let d = d1.clone();
                    Box::pin(async move { d.save(song, normal, true).await })
                }),
                Arc::new(move |id| {
                    let state = d2.state(&id.0).borrow().clone();
                    Box::pin(async move { state })
                }),
                Arc::new(move |song| {
                    let (db, folder) = (db.clone(), copies_to.clone());
                    Box::pin(async move {
                        let music = folder.folder();
                        let copy = tokio::task::spawn_blocking(move || export_saved(&db, &music, &song))
                            .await
                            .ok()
                            .flatten();
                        // read the folder again so the copy shows at once, as the old app did
                        if copy.is_some() {
                            folder.refresh().await;
                        }
                        copy
                    })
                }),
            )
        };
        let mut changes = settings.changes();
        let watched = settings.clone();
        rt.spawn(async move {
            while changes.changed().await.is_ok() {
                hide_tx.send_replace(watched.hide_non_music());
            }
        });
        // the folder is read in the background, after the window is up
        let reading = folder.clone();
        rt.spawn(async move { reading.refresh().await });
        let for_you = Arc::new(store::ForYouShelf::new(
            store.db.clone(),
            store.prefs.clone(),
            settings.clone(),
            SimilarAdapter(src.catalog.clone()),
            jiff::tz::TimeZone::system(),
            None,
        ));
        if let Err(e) = for_you.load_stored() {
            log::warn!("could not read the stored for you list: {e}");
        }
        let sink = Arc::new(ImportAdapter(store.clone()));
        let import = Arc::new(if src.real {
            sources::PlaylistImport::new(src.sources.youtube.clone(), src.sources.http.clone(), sink, rt.clone())
        } else {
            sources::PlaylistImport::with_source(Arc::new(NoImport(src.catalog.clone())), sink, rt.clone())
        });

        let sync = crate::PhoneSync::start(rt, store.clone(), sync);
        let services = Services {
            rt: rt.clone(),
            output: audio::OutputWatch::spawn(rt),
            store,
            sources: src.sources.clone(),
            catalog: src.catalog,
            lyrics: src.lyrics,
            radio: src.radio,
            player,
            downloads,
            bulk,
            folder,
            replay,
            for_you,
            add_ons: src.real.then(|| src.sources.add_ons.clone()),
            real: src.real.then(|| src.sources.clone()),
            import,
            open_url: Arc::new(platform::files::open_url),
            sync,
            post,
        };
        spawn_watchers(&services);
        Ok(services)
    }
}

/// Posts what `read` makes of `rx` now and after every change; `read` is one cheap borrow or database read.
fn mirror<V: Clone + Send + Sync + 'static>(
    rt: &tokio::runtime::Handle,
    post: &Post,
    mut rx: tokio::sync::watch::Receiver<V>,
    read: impl Fn(&V) -> Vec<DataMsg> + Send + 'static,
) {
    let post = post.clone();
    rt.spawn(async move {
        loop {
            // the borrow is let go first: a writer holding the database lock waits on it in `send_replace`
            let v = rx.borrow_and_update().clone();
            for m in read(&v) {
                post.send(Msg::Data(m));
            }
            if rx.changed().await.is_err() {
                break;
            }
        }
    });
}

/// One task per watch (06.3). Only the position is throttled, to one post per 100 ms.
pub fn spawn_watchers(s: &Services) {
    let (rt, post) = (&s.rt, &s.post);
    mirror(rt, post, s.player.state.clone(), |v| vec![DataMsg::Player(v.clone())]);
    mirror(rt, post, s.player.detail.clone(), |v| vec![DataMsg::Detail(v.clone())]);
    mirror(rt, post, s.downloads.states(), |v| vec![DataMsg::Downloads(v.clone())]);
    mirror(rt, post, s.folder.songs(), |v| vec![DataMsg::FolderSongs(v.clone())]);
    mirror(rt, post, s.folder.reading(), |v| vec![DataMsg::FolderReading(*v)]);
    mirror(rt, post, s.for_you.shown(), |v| vec![DataMsg::ForYou(v.clone())]);
    mirror(rt, post, s.output.clone(), |v| vec![DataMsg::Output(v.clone())]);
    mirror(rt, post, s.sync.view(), |v| vec![DataMsg::Sync(v.clone())]);

    let (post_p, mut pos) = (post.clone(), s.player.position.clone());
    rt.spawn(async move {
        loop {
            let ms = *pos.borrow_and_update();
            post_p.send(Msg::Data(DataMsg::Position(ms)));
            if pos.changed().await.is_err() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    });

    let db = s.store.db.clone();
    mirror(rt, post, db.changes(), move |_| {
        let mut out = vec![];
        match db.saved_songs() {
            Ok(v) => out.push(DataMsg::Saved(v)),
            Err(e) => log::warn!("could not read the saved songs: {e}"),
        }
        match db.recent() {
            Ok(v) => out.push(DataMsg::Recent(v)),
            Err(e) => log::warn!("could not read the history: {e}"),
        }
        match db.playlists() {
            Ok(v) => out.push(DataMsg::Playlists(v)),
            Err(e) => log::warn!("could not read the playlists: {e}"),
        }
        match db.cover_rows() {
            Ok(v) => out.push(DataMsg::CoverRows(v)),
            Err(e) => log::warn!("could not read the playlist covers: {e}"),
        }
        // Home's "Your rotation": the songs played since Monday
        let week = jiff::Zoned::now();
        let since = store::week_start(week.date()).to_zoned(week.time_zone().clone());
        if let Ok(since) = since
            && let Ok(ids) = db.played_since(since.timestamp().as_millisecond())
        {
            out.push(DataMsg::WeekSongs(ids.len() as u32));
        }
        out
    });

    // a restore run or a sync changed the list; the status is not a watch yet (requests.md)
    let restore = s.store.restore.clone();
    mirror(rt, post, restore.changes(), move |_| {
        vec![DataMsg::Restore(RestoreView {
            ids: restore.ids(),
            status: None,
        })]
    });

    let settings = s.store.settings.clone();
    mirror(rt, post, settings.changes(), move |_| {
        vec![
            DataMsg::Settings(SettingsView::read(&settings)),
            DataMsg::Folder(settings.music_folder()),
        ]
    });

    // "Don't suggest" can also come from the phone, and then the shelf doesn't know yet
    let (shelf, settings) = (s.for_you.clone(), s.store.settings.clone());
    let mut changes = settings.changes();
    let mut hidden = settings.not_suggested();
    rt.spawn(async move {
        while changes.changed().await.is_ok() {
            let now = settings.not_suggested();
            now.difference(&hidden).for_each(|id| shelf.dont_suggest(id));
            hidden = now;
        }
    });

    // For you builds on start and whenever the listening changes; the shelf decides if a rebuild is due
    let (shelf, db) = (s.for_you.clone(), s.store.db.clone());
    let mut changes = db.changes();
    rt.spawn(async move {
        loop {
            changes.borrow_and_update();
            let counting = db.clone();
            if let Ok(Ok(count)) = tokio::task::spawn_blocking(move || counting.listen_count()).await {
                let now = jiff::Timestamp::now().as_millisecond();
                shelf.on_listens_changed(count, now).await;
            }
            if changes.changed().await.is_err() {
                break;
            }
        }
    });

    let (post_b, mut done) = (post.clone(), s.bulk.batch_done());
    rt.spawn(async move {
        loop {
            match done.recv().await {
                Ok(b) => post_b.send(Msg::Data(DataMsg::BatchDone(b))),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => break,
            }
        }
    });
}

#[cfg(test)]
mod stream_cache_tests {
    use super::streams_changed;

    #[test]
    fn only_source_choices_clear_streams() {
        let a = sources::SourceSettings::default();
        let mut b = a.clone();
        b.fanart_key = "k".into();
        assert!(!streams_changed(&a, &b));
        b.monochrome = true;
        assert!(streams_changed(&a, &b));
    }
}
