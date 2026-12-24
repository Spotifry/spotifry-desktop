use std::path::{Path, PathBuf};
use store::{DataPaths, Os};

#[test]
fn linux_uses_xdg_then_local_share() {
    let env = |k: &str| (k == "XDG_DATA_HOME").then(|| "/x/data".to_string());
    let p = DataPaths::resolve(Os::Linux, Path::new("/home/u"), &env);
    assert_eq!(p.root, PathBuf::from("/x/data/spotifry"));
    assert_eq!(p.cache_root, p.root);
    let p = DataPaths::resolve(Os::Linux, Path::new("/home/u"), &|_| None);
    assert_eq!(p.root, PathBuf::from("/home/u/.local/share/spotifry"));
}

#[test]
fn windows_keeps_replay_in_local_app_data() {
    let env = |k: &str| match k {
        "APPDATA" => Some(r"C:\U\AppData\Roaming".into()),
        "LOCALAPPDATA" => Some(r"C:\U\AppData\Local".into()),
        _ => None,
    };
    let p = DataPaths::resolve(Os::Windows, Path::new(r"C:\U"), &env);
    assert_eq!(p.root, Path::new(r"C:\U\AppData\Roaming").join("spotifry"));
    assert_eq!(
        p.replay_dir(),
        Path::new(r"C:\U\AppData\Local").join("spotifry").join("replay")
    );
    assert_eq!(p.old_replay_dir(), Some(p.root.join("replay")));
    let p = DataPaths::resolve(Os::Windows, Path::new(r"C:\U"), &|_| None);
    assert_eq!(p.root, Path::new(r"C:\U").join("AppData/Roaming").join("spotifry"));
}

#[test]
fn mac_uses_application_support() {
    let p = DataPaths::resolve(Os::Mac, Path::new("/Users/u"), &|_| None);
    assert_eq!(p.root, PathBuf::from("/Users/u/Library/Application Support/spotifry"));
    assert_eq!(p.old_replay_dir(), None);
}

#[test]
fn file_names_match_the_kotlin_app() {
    let p = DataPaths::at(PathBuf::from("/d"));
    for (got, want) in [
        (p.settings(), "settings.json"),
        (p.trims(), "trims.json"),
        (p.smart_trims(), "smart_trims.json"),
        (p.restore_pending(), "restore_pending.json"),
        (p.last_queue(), "last_queue.json"),
        (p.music_folder(), "music_folder.json"),
        (p.change_log(), "change_log.json"),
        (p.music_db(), "music.db"),
        (p.error_log(), "error_log.txt"),
        (p.last_log(), "last.log"),
        (p.songs_dir(), "songs"),
        (p.replay_dir(), "replay"),
        (p.playlist_covers(), "playlist_covers"),
        (p.playlist_logos(), "playlist_logos"),
        (p.artist_logos(), "artist_logos"),
        (p.autoeq_dir(), "autoeq"),
        (p.bot_rules(), "discord-bot-rules.json"),
        (p.bot_token(), "discord-bot.token"),
        (p.app_lock(), "app.lock"),
        (p.app_port(), "app.port"),
        (p.sync_key(), "sync.key"),
        (p.loudness(), "loudness.json"),
    ] {
        assert_eq!(got, Path::new("/d").join(want));
    }
}
