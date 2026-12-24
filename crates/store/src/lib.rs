mod backup;
mod change_log;
mod covers;
mod db;
mod error;
mod error_log;
mod export;
pub mod fake;
mod lists;
mod misc;
mod name_look;
mod paths;
mod prefs;
mod restore_queue;
mod settings;
mod stats;
mod storage;
mod sync;
mod text;

pub use backup::*;
pub use change_log::{ChangeLogEntry, load_change_log, log_date, parse_desktop_log, plain_notes, save_change_log};
pub use covers::PlaylistCovers;
#[doc(hidden)]
pub use db::schema::STEPS;
pub use db::*;
pub use error::{Result, StoreError};
pub use error_log::ErrorLog;
pub use export::{copied_file, export_extension, export_name, export_to_music, picture_block};
pub use lists::{LastStation, PlaylistOrder, PlaylistOrders, RadioFavourites, RecentSearches, song_matches};
pub use misc::{MIN_ARTISTS, STARTER_ARTISTS, is_fresh_install};
pub use name_look::{
    NameLook, NameShow, NameStyle, Shown, decode_artist_names, encode_artist_names, playlist_look, shown_for_artist,
    shown_for_playlist,
};
pub use paths::{DataPaths, Os, default_music_dir};
pub use prefs::{PrefValue, PrefsEdit, PrefsFile};
pub use restore_queue::{RestoreQueue, RestoreStatus};
pub use settings::PickedArtist;
pub use settings::{Accent, FrameId, Settings, about_this_device, setting_types};
pub use stats::*;
pub use storage::{StorageUse, measure_storage, size_text};
pub use sync::{Changes, Items, Library, Loss, Merged, Op, Plan, Reply, Side, SyncPeer, differences, loss, merge};
#[doc(hidden)]
pub use sync::{Outgoing, Sent};
pub use text::{BIO_MAX, NAME_MAX, NOTE_MAX, clean_name, clean_note, cut_name};

/// Everything opened from one data folder. Cheap to clone (all fields are handles).
#[derive(Clone)]
pub struct Store {
    pub paths: DataPaths,
    pub prefs: PrefsFile,
    pub settings: Settings,
    pub db: Db,
    pub trims: PrefsFile,
    pub smart_trims: PrefsFile,
    /// How loud each song is, as the player measured it.
    pub loudness: PrefsFile,
    pub restore: RestoreQueue,
    pub orders: PlaylistOrders,
    pub radio_favourites: RadioFavourites,
    pub last_station: LastStation,
    pub recent_searches: RecentSearches,
    pub covers: PlaylistCovers,
    pub error_log: ErrorLog,
    pub listen_log: ListenLog,
    pictures: sync::PictureHashes,
    questions: sync::Questions,
    no_news: sync::NoNews,
    /// Keeps the temp folder of `in_memory` alive as long as any clone of the store.
    _folder: Option<std::sync::Arc<tempfile::TempDir>>,
}

impl Store {
    /// Opens a whole data folder, a Kotlin app's included. `last_queue.json` and `music_folder.json` belong to 04 and are left alone.
    pub fn open(paths: DataPaths) -> Result<Store> {
        paths.ensure()?;
        let prefs = PrefsFile::open(paths.settings());
        let db = Db::open(&paths.music_db())?;
        Ok(Store {
            settings: Settings::new(prefs.clone()),
            trims: PrefsFile::open(paths.trims()),
            smart_trims: PrefsFile::open(paths.smart_trims()),
            loudness: PrefsFile::open(paths.loudness()),
            restore: RestoreQueue::new(PrefsFile::open(paths.restore_pending())),
            orders: PlaylistOrders::new(prefs.clone()),
            radio_favourites: RadioFavourites::new(prefs.clone()),
            last_station: LastStation::new(prefs.clone()),
            recent_searches: RecentSearches::new(prefs.clone()),
            covers: PlaylistCovers {
                dir: paths.playlist_covers(),
            },
            error_log: ErrorLog::new(paths.error_log(), 64 * 1024),
            listen_log: ListenLog::start(db.clone()),
            prefs,
            db,
            paths,
            pictures: Default::default(),
            questions: Default::default(),
            no_news: Default::default(),
            _folder: None,
        })
    }

    /// Makes and reads backups of this store; `app_version` comes from the app crate.
    pub fn backups(&self, app_version: &str) -> Backups {
        Backups::new(
            self.db.clone(),
            self.prefs.clone(),
            self.trims.clone(),
            self.restore.clone(),
            app_version.to_string(),
            BackupDirs {
                covers: Some(self.paths.playlist_covers()),
                playlist_logos: Some(self.paths.playlist_logos()),
                artist_logos: Some(self.paths.artist_logos()),
            },
        )
    }

    /// Empty, with a temp folder for paths; for tests and fakes. Nothing is read from or left on the real data folder.
    pub fn in_memory() -> Store {
        let dir = tempfile::tempdir().expect("temp folder");
        let paths = DataPaths::at(dir.path().to_path_buf());
        let prefs = PrefsFile::in_memory();
        let db = Db::open_in_memory();
        Store {
            settings: Settings::new(prefs.clone()),
            trims: PrefsFile::in_memory(),
            smart_trims: PrefsFile::in_memory(),
            loudness: PrefsFile::in_memory(),
            restore: RestoreQueue::new(PrefsFile::in_memory()),
            orders: PlaylistOrders::new(prefs.clone()),
            radio_favourites: RadioFavourites::new(prefs.clone()),
            last_station: LastStation::new(prefs.clone()),
            recent_searches: RecentSearches::new(prefs.clone()),
            covers: PlaylistCovers {
                dir: paths.playlist_covers(),
            },
            error_log: ErrorLog::new(paths.error_log(), 64 * 1024),
            listen_log: ListenLog::start(db.clone()),
            prefs,
            db,
            paths,
            pictures: Default::default(),
            questions: Default::default(),
            no_news: Default::default(),
            _folder: Some(std::sync::Arc::new(dir)),
        }
    }
}
