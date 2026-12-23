use crate::{AppState, Effect};
use model::{PlaylistId, Song, SongId};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// What the watchers (06.3) post so the state mirrors the player and the saved data.
// a few a second at most, not worth boxing the player's detail
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq)]
pub enum DataMsg {
    Player(model::PlayerState),
    Detail(audio::PlayerDetail),
    Position(u64),
    Saved(Vec<Song>),
    Recent(Vec<Song>),
    Playlists(Vec<store::PlaylistRow>),
    CoverRows(Vec<(PlaylistId, Song)>),
    Settings(SettingsView),
    /// Keyed by song id text, as `Downloads::states()` gives it.
    Downloads(HashMap<String, audio::DownloadState>),
    Folder(PathBuf),
    FolderSongs(Vec<Song>),
    FolderReading(bool),
    Restore(RestoreView),
    ForYou(Option<Vec<Song>>),
    WeekSongs(u32),
    BatchDone(audio::saving::bulk::BatchDone),
    Note(SongId, Option<String>),
    Output(Option<audio::SoundOutput>),
    Sync(crate::SyncView),
}

/// The settings the views read every frame; 06.3 adds the fields as pages need them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SettingsView {
    pub keep_in_tray: bool,
    pub discord_presence: bool,
    pub discord_bot: bool,
    /// By song id: ms the lyrics run earlier.
    pub lyrics_shifts: std::collections::BTreeMap<String, i32>,
    pub lyrics_picks: std::collections::BTreeMap<String, String>,
}

impl SettingsView {
    /// The one place that reads the settings into the view; 07 adds its fields here.
    pub fn read(settings: &store::Settings) -> Self {
        Self {
            keep_in_tray: settings.keep_in_tray(),
            discord_presence: settings.discord_presence(),
            discord_bot: settings.discord_bot(),
            lyrics_shifts: settings.lyrics_shifts(),
            lyrics_picks: settings.lyrics_picks(),
        }
    }
}

/// Saved songs waiting to be saved again after a restore.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RestoreView {
    pub ids: Vec<SongId>,
    pub status: Option<store::RestoreStatus>,
}

/// Home's "Your artists" row: what `ArtistSongs::known` and `missing` answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HomeArtists {
    pub songs: Vec<Song>,
    pub missing: bool,
}

#[derive(Debug, Default)]
pub struct LibraryData {
    pub saved: Vec<Song>,
    pub saved_ids: HashSet<SongId>,
    pub recent: Vec<Song>,
    pub playlists: Vec<store::PlaylistRow>,
    pub playlists_loaded: bool,
    pub cover_rows: Vec<(PlaylistId, Song)>,
    pub settings: SettingsView,
    pub downloads: HashMap<String, audio::DownloadState>,
    pub folder: Option<PathBuf>,
    pub folder_songs: Vec<Song>,
    pub folder_reading: bool,
    pub restore: RestoreView,
    pub for_you: Option<Vec<Song>>,
    pub week_songs: u32,
    pub batch_done: Option<audio::saving::bulk::BatchDone>,
    pub notes: HashMap<SongId, String>,
    pub output: Option<audio::SoundOutput>,
    pub sync: crate::SyncView,
}

pub(crate) fn update(state: &mut AppState, m: DataMsg) -> Vec<Effect> {
    let d = &mut state.data;
    match m {
        DataMsg::Player(p) => state.player = p,
        DataMsg::Detail(x) => state.detail = x,
        DataMsg::Position(ms) => state.position_ms = ms,
        DataMsg::Saved(songs) => {
            d.saved_ids = songs.iter().map(|s| s.id.clone()).collect();
            d.saved = songs;
        }
        DataMsg::Recent(songs) => d.recent = songs,
        DataMsg::Playlists(rows) => {
            let first = std::mem::replace(&mut d.playlists_loaded, true);
            let before = std::mem::replace(&mut d.playlists, rows);
            // the open playlist was deleted elsewhere: leave it at once (not before the first load, and a stale
            // snapshot right after Create/SaveAs may lack the new one: only a snapshot that had it counts)
            if first
                && let crate::Route::Playlist(id) = state.nav.current()
                && !state.data.playlists.iter().any(|p| p.playlist.id == *id)
            {
                let gone = before.into_iter().find(|p| p.playlist.id == *id);
                let mut fx = crate::update(state, crate::Msg::Nav(crate::NavMsg::Back));
                fx.extend(gone.map(|p| Effect::Toast {
                    text: format!("“{}” was deleted", p.playlist.name),
                    action: None,
                }));
                return fx;
            }
        }
        DataMsg::CoverRows(rows) => d.cover_rows = rows,
        DataMsg::Settings(s) => d.settings = s,
        DataMsg::Downloads(states) => d.downloads = states,
        DataMsg::Folder(path) => d.folder = Some(path),
        DataMsg::FolderSongs(songs) => d.folder_songs = songs,
        DataMsg::FolderReading(on) => d.folder_reading = on,
        // the database watcher posts `None`; keep the status the run reported
        DataMsg::Restore(r) => {
            d.restore = RestoreView {
                status: r.status.or(d.restore.status),
                ids: r.ids,
            }
        }
        DataMsg::ForYou(songs) => d.for_you = songs,
        DataMsg::WeekSongs(n) => d.week_songs = n,
        DataMsg::BatchDone(b) => d.batch_done = Some(b),
        DataMsg::Note(id, Some(text)) => {
            d.notes.insert(id, text);
        }
        DataMsg::Note(id, None) => {
            d.notes.remove(&id);
        }
        DataMsg::Output(o) => d.output = o,
        DataMsg::Sync(v) => d.sync = v,
    }
    vec![]
}

impl AppState {
    /// What the player bar shows: the playing song, or else the last played one, paused (nothing queued yet, but a
    /// song was played before).
    pub fn shown_song(&self) -> Option<(Song, model::PlayerState)> {
        if let Some(song) = self.player.current() {
            return Some((song.clone(), self.player.clone()));
        }
        let last = self.data.recent.first()?;
        let shown = model::PlayerState {
            song: Some(last.clone()),
            playing: false,
            position_ms: 0,
            duration_ms: u64::from(last.duration_sec) * 1000,
            ..self.player.clone()
        };
        Some((last.clone(), shown))
    }

    /// Play on the shown song: from the queue when it is there, else the last played one alone, from "Home".
    pub fn play_shown_cmd(&self) -> Option<audio::Command> {
        if self.player.current().is_some() {
            return Some(audio::Command::Toggle);
        }
        let last = self.data.recent.first()?;
        Some(audio::Command::PlayList {
            songs: vec![last.clone().into()],
            start: 0,
            from: Some("Home".into()),
        })
    }
}
