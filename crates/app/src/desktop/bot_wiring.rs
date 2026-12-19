//! Discord in the app: the music bot over the player, the store and the catalog, and the tasks that follow its setting.

use audio::{Command, DiscordFeed, PlayerHandle};
use model::{QueueSong, Song};
use platform::bot::{BotAudio, BotLibrary, BotPlayer, BotStatus};
use platform::{BoxFut, MediaCommand, NowPlaying};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

pub struct AppBotPlayer {
    pub player: PlayerHandle,
    /// Kept up to date by `DesktopServices::sync`.
    pub now: Arc<watch::Sender<NowPlaying>>,
}

impl BotPlayer for AppBotPlayer {
    fn now(&self) -> NowPlaying {
        self.now.borrow().clone()
    }
    fn changes(&self) -> watch::Receiver<NowPlaying> {
        self.now.subscribe()
    }
    fn send(&self, c: MediaCommand) {
        self.player.send(super::player_command(c));
    }
    fn play_list(&self, songs: Vec<Song>, start: usize, from: &str) {
        self.player.send(Command::PlayList {
            songs: songs.into_iter().map(QueueSong::from).collect(),
            start,
            from: Some(from.to_string()),
        });
    }
}

pub struct AppBotLibrary {
    pub catalog: Arc<dyn sources::Catalog>,
    pub db: store::Db,
}

const SAVED: &str = "Saved songs";

impl BotLibrary for AppBotLibrary {
    fn search(&self, q: String) -> BoxFut<Vec<Song>> {
        let catalog = self.catalog.clone();
        Box::pin(async move {
            let found = catalog.search(&q, sources::SearchType::Songs).await;
            found
                .map(|t| t.into_iter().map(|t| t.song).collect())
                .unwrap_or_default()
        })
    }

    fn playlists(&self) -> BoxFut<Vec<String>> {
        let db = self.db.clone();
        Box::pin(async move {
            let rows = db.playlists().unwrap_or_default();
            std::iter::once(SAVED.to_string())
                .chain(rows.into_iter().map(|r| r.playlist.name))
                .collect()
        })
    }

    fn playlist_songs(&self, name: String) -> BoxFut<Option<Vec<Song>>> {
        let db = self.db.clone();
        Box::pin(async move {
            if name.eq_ignore_ascii_case(SAVED) {
                return db.saved_songs().ok();
            }
            let rows = db.playlists().ok()?;
            let row = rows.iter().find(|r| r.playlist.name.eq_ignore_ascii_case(&name))?;
            db.playlist_songs(row.playlist.id).ok()
        })
    }
}

pub struct AppBotAudio {
    player: PlayerHandle,
    feed: Mutex<Option<DiscordFeed>>,
}

impl AppBotAudio {
    pub fn new(player: PlayerHandle) -> Self {
        Self {
            player,
            feed: Mutex::default(),
        }
    }
}

impl BotAudio for AppBotAudio {
    fn route(&self, on: bool) {
        let mut kept = self.feed.lock().unwrap_or_else(|e| e.into_inner());
        let feed = on.then(DiscordFeed::new);
        self.player.send(Command::PlayInto(feed.clone()));
        *kept = feed;
    }
    fn next_frame(&self) -> Option<[i16; 1920]> {
        self.feed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()?
            .next_frame()
    }
}

/// What the tasks do to the bot; the app passes the real bot's calls, tests a fake's.
pub struct BotHooks {
    pub start: Box<dyn Fn() + Send + Sync>,
    pub stop: Box<dyn Fn() + Send + Sync>,
    /// The start failed: turn the setting off.
    pub failed: Box<dyn Fn() + Send + Sync>,
    pub shown: Box<dyn Fn(BotStatus) + Send + Sync>,
}

/// One task starts and stops the bot as the setting changes; another reports each status and, on `Failed`, turns the
/// setting off (the reason stays: a stop after a failure leaves the status alone).
pub fn spawn_bot_tasks(
    rt: &tokio::runtime::Handle,
    mut on: watch::Receiver<bool>,
    mut status: watch::Receiver<BotStatus>,
    hooks: BotHooks,
) {
    let hooks = Arc::new(hooks);
    let h = hooks.clone();
    let seen = status.clone();
    rt.spawn(async move {
        loop {
            if *on.borrow_and_update() {
                (h.start)();
            } else if !matches!(*seen.borrow(), BotStatus::Failed(_)) {
                (h.stop)();
            }
            if on.changed().await.is_err() {
                break;
            }
        }
    });
    rt.spawn(async move {
        loop {
            let s = status.borrow_and_update().clone();
            if matches!(s, BotStatus::Failed(_)) {
                (hooks.failed)();
            }
            (hooks.shown)(s);
            if status.changed().await.is_err() {
                break;
            }
        }
    });
}
