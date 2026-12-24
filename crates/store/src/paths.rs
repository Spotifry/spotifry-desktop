use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Linux,
    Windows,
    Mac,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DataPaths {
    pub root: PathBuf,
    pub cache_root: PathBuf,
}

fn non_empty(env: &dyn Fn(&str) -> Option<String>, key: &str) -> Option<PathBuf> {
    env(key).filter(|v| !v.is_empty()).map(PathBuf::from)
}

macro_rules! files {
    ($($name:ident => $file:expr),* $(,)?) => {
        $(pub fn $name(&self) -> PathBuf { self.root.join($file) })*
    };
}

impl DataPaths {
    pub fn system() -> DataPaths {
        let os = match std::env::consts::OS {
            "windows" => Os::Windows,
            "macos" => Os::Mac,
            _ => Os::Linux,
        };
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        Self::resolve(os, &home, &|k| std::env::var(k).ok())
    }

    pub fn resolve(os: Os, home: &Path, env: &dyn Fn(&str) -> Option<String>) -> DataPaths {
        let (base, cache_base) = match os {
            Os::Linux => {
                let b = non_empty(env, "XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share"));
                (b.clone(), b)
            }
            Os::Windows => (
                non_empty(env, "APPDATA").unwrap_or_else(|| home.join("AppData/Roaming")),
                non_empty(env, "LOCALAPPDATA").unwrap_or_else(|| home.join("AppData/Local")),
            ),
            Os::Mac => {
                let b = home.join("Library/Application Support");
                (b.clone(), b)
            }
        };
        DataPaths {
            root: base.join("spotifry"),
            cache_root: cache_base.join("spotifry"),
        }
    }

    pub fn at(root: PathBuf) -> DataPaths {
        DataPaths {
            cache_root: root.clone(),
            root,
        }
    }

    pub fn ensure(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.root)?;
        std::fs::create_dir_all(&self.cache_root)
    }

    files! {
        settings => "settings.json", trims => "trims.json", smart_trims => "smart_trims.json",
        restore_pending => "restore_pending.json", last_queue => "last_queue.json",
        music_folder => "music_folder.json", change_log => "change_log.json", music_db => "music.db",
        error_log => "error_log.txt", last_log => "last.log", songs_dir => "songs",
        playlist_covers => "playlist_covers", playlist_logos => "playlist_logos",
        artist_logos => "artist_logos", autoeq_dir => "autoeq", bot_rules => "discord-bot-rules.json",
        bot_token => "discord-bot.token", app_lock => "app.lock", app_port => "app.port",
        sync_key => "sync.key", loudness => "loudness.json",
    }

    /// Replay copies are cache, so on Windows they live under the local app data folder.
    pub fn replay_dir(&self) -> PathBuf {
        self.cache_root.join("replay")
    }

    /// Where replay lived before it moved to the cache folder; lane 04 deletes it at start.
    pub fn old_replay_dir(&self) -> Option<PathBuf> {
        (self.cache_root != self.root).then(|| self.root.join("replay"))
    }
}

pub fn default_music_dir() -> PathBuf {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    if cfg!(target_os = "linux")
        && let Some(d) = dirs::audio_dir().filter(|d| *d != home)
    {
        return d;
    }
    home.join("Music")
}
