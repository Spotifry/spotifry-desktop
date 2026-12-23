use model::{PlaylistId, Song, SongId};
use std::path::Path;
use store::*;

const JPEG: [u8; 6] = [0xFF, 0xD8, 0xFF, 0xE0, 1, 2];
const PNG: [u8; 12] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4];

struct Device {
    db: Db,
    app: PrefsFile,
    trims: PrefsFile,
    queue: RestoreQueue,
    backups: Backups,
}

fn device(root: Option<&Path>) -> Device {
    let dirs = match root {
        Some(r) => BackupDirs {
            covers: Some(r.join("covers")),
            playlist_logos: Some(r.join("logos")),
            artist_logos: Some(r.join("artists")),
        },
        None => BackupDirs::default(),
    };
    let (db, app, trims) = match root {
        Some(r) => (
            Db::open(&r.join("music.db")).unwrap(),
            PrefsFile::open(r.join("settings.json")),
            PrefsFile::open(r.join("trims.json")),
        ),
        None => (Db::open_in_memory(), PrefsFile::in_memory(), PrefsFile::in_memory()),
    };
    let queue = RestoreQueue::new(PrefsFile::in_memory());
    let backups = Backups::new(
        db.clone(),
        app.clone(),
        trims.clone(),
        queue.clone(),
        "desktop-test".into(),
        dirs,
    );
    Device {
        db,
        app,
        trims,
        queue,
        backups,
    }
}

fn song(id: &str) -> Song {
    Song {
        id: SongId(id.into()),
        title: id.into(),
        artist: "Artist".into(),
        duration_sec: 100,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

fn sid(s: &str) -> SongId {
    SongId(s.into())
}

#[test]
fn damaged_counts_are_left_out_of_a_backup() {
    let dir = tempfile::tempdir().unwrap();
    let one = device(Some(dir.path()));
    for id in ["a", "b", "c"] {
        one.db.upsert_song(&song(id)).unwrap();
    }
    rusqlite::Connection::open(dir.path().join("music.db"))
        .unwrap()
        .execute_batch(
            "INSERT INTO plays (songId, count, lastPlayedAt) VALUES ('a', -5, 1), ('b', 3000000000, 1), ('c', 2, 1);
             INSERT INTO listens (startedAt, songId, secondsHeard, skipped)
             VALUES (1, 'a', -1, 0), (2, 'a', 3000000000, 0), (3, 'a', 40, 0);",
        )
        .unwrap();
    let file = zip_round(&one.backups.build(1).unwrap());
    assert_eq!(file.songs.len(), 3);
    assert_eq!(file.plays.iter().map(|p| p.count).collect::<Vec<_>>(), [2]);
    assert_eq!(file.listens.iter().map(|l| l.started_at).collect::<Vec<_>>(), [3]);
}

fn zip_round(b: &BackupFile) -> BackupFile {
    let mut buf = std::io::Cursor::new(Vec::new());
    write_backup(b, &mut buf).unwrap();
    buf.set_position(0);
    read_backup(buf).unwrap()
}

/// Songs a and b, a saved, playlist "Road trip" [b, a], history, a play, settings.
fn first_device() -> Device {
    let d = device(None);
    d.db.upsert_song(&song("a")).unwrap();
    d.db.upsert_song(&song("b")).unwrap();
    d.db.mark_saved("a", Path::new("/music/a.m4a"), None, 500).unwrap();
    let p = d.db.create_playlist("Road trip", 7).unwrap();
    d.db.add_to_playlist(p, "b", 11).unwrap();
    d.db.add_to_playlist(p, "a", 12).unwrap();
    d.db.record_played(&song("a"), 10).unwrap();
    d.db.count_play("a", 10).unwrap();
    d.app
        .edit()
        .put_string("user_name", Some("Ali"))
        .put_bool("data_saver", true)
        .put_int("fade_seconds", 6)
        .put_string("desktop_music_folder", Some("/home/ali/Music"))
        .commit()
        .unwrap();
    d
}

fn no_settings(mut b: BackupFile) -> BackupFile {
    b.settings.clear();
    b.created_at = 0;
    for s in &mut b.songs {
        s.saved_at = None; // the other device has no file
    }
    b
}

#[test]
fn what_one_device_saves_another_restores_and_saves_again_identically() {
    let one = first_device();
    let file = zip_round(&one.backups.build(1000).unwrap());
    let two = device(None);
    assert_eq!(two.backups.restore(&file, 2000).unwrap(), 0);
    let again = two.backups.build(1000).unwrap();
    assert_eq!(no_settings(again.clone()), no_settings(file.clone()));
    assert_eq!(two.queue.ids(), vec![sid("a")]);
    let p = two.db.all_playlists().unwrap()[0].id;
    let ids: Vec<_> = two.db.playlist_songs(p).unwrap().into_iter().map(|s| s.id.0).collect();
    assert_eq!(ids, ["b", "a"]);
    assert_eq!(two.app.get_int("fade_seconds", 0), 6);
    assert!(two.app.get_bool("data_saver", false));
    assert!(!two.app.contains("desktop_music_folder"));
    assert!(two.db.song("a").unwrap().unwrap().file_path.is_none());
}

#[test]
fn merging_twice_does_not_double() {
    let file = first_device().backups.build(1).unwrap();
    let two = device(None);
    two.backups.restore(&file, 2).unwrap();
    two.backups.restore(&file, 3).unwrap();
    assert_eq!(two.db.all_playlists().unwrap().len(), 1);
    assert_eq!(two.db.all_playlist_songs().unwrap().len(), 2);
    assert_eq!(two.db.all_songs().unwrap().len(), 2);
    assert_eq!(two.db.all_history().unwrap().len(), 1);
}

#[test]
fn same_named_playlists_stay_two() {
    let one = device(None);
    one.db.create_playlist("Mix", 1).unwrap();
    one.db.create_playlist("Mix", 2).unwrap();
    let file = one.backups.build(1).unwrap();
    let two = device(None);
    two.db.create_playlist("Mix", 0).unwrap();
    two.backups.restore(&file, 5).unwrap();
    let names: Vec<_> = two.db.all_playlists().unwrap().into_iter().map(|p| p.name).collect();
    assert_eq!(names, ["Mix", "Mix"]);
}

#[test]
fn newer_data_wins() {
    let one = device(None);
    one.db.upsert_song(&song("a")).unwrap();
    one.db.record_played(&song("a"), 50).unwrap();
    one.db.count_play("a", 50).unwrap();
    one.db.count_play("a", 60).unwrap();
    one.db
        .put_note(&SongNote {
            song_id: sid("a"),
            text: "new".into(),
            edited_at: 90,
        })
        .unwrap();
    one.db
        .put_note(&SongNote {
            song_id: sid("b"),
            text: "old".into(),
            edited_at: 10,
        })
        .unwrap();
    let file = one.backups.build(1).unwrap();
    let two = device(None);
    two.db.upsert_song(&song("a")).unwrap();
    two.db.record_played(&song("a"), 70).unwrap();
    two.db.count_play("a", 70).unwrap();
    two.db
        .put_note(&SongNote {
            song_id: sid("a"),
            text: "mine".into(),
            edited_at: 20,
        })
        .unwrap();
    two.db
        .put_note(&SongNote {
            song_id: sid("b"),
            text: "mine too".into(),
            edited_at: 30,
        })
        .unwrap();
    two.backups.restore(&file, 5).unwrap();
    assert_eq!(two.db.all_history().unwrap()[0].played_at, 70);
    let plays = two.db.all_plays().unwrap();
    assert_eq!((plays[0].count, plays[0].last_played_at), (2, 70));
    assert_eq!(two.db.note("a").unwrap().as_deref(), Some("new"));
    assert_eq!(two.db.note("b").unwrap().as_deref(), Some("mine too"));
}

#[test]
fn fanart_key_never_in_a_backup() {
    let d = device(None);
    d.app.edit().put_string("fanart_key", Some("secret")).commit().unwrap();
    assert!(!d.backups.build(1).unwrap().settings.contains_key("fanart_key"));
}

#[test]
fn unknown_settings_survive_their_own_backup() {
    let d = device(None);
    d.app
        .edit()
        .put_bool("keep_screen_on", true)
        .put_string("some_future_key", Some("x"))
        .commit()
        .unwrap();
    let s = d.backups.build(1).unwrap().settings;
    assert_eq!(s["keep_screen_on"], PrefValue::Bool(true));
    assert_eq!(s["some_future_key"], PrefValue::Str("x".into()));
}

#[test]
fn frame_comes_back() {
    let one = device(None);
    one.app.edit().put_string("user_frame", Some("gold")).commit().unwrap();
    let two = device(None);
    two.backups.restore(&one.backups.build(1).unwrap(), 2).unwrap();
    assert_eq!(two.app.get_string("user_frame").as_deref(), Some("gold"));
}

#[test]
fn badges_seen_stays_and_restore_marks_all_seen() {
    let one = device(None);
    one.app.edit().put_string("badges_seen", Some("x,y")).commit().unwrap();
    let file = one.backups.build(1).unwrap();
    assert!(!file.settings.contains_key("badges_seen"));
    let two = device(None);
    two.backups.restore(&file, 2).unwrap();
    assert_eq!(two.app.get_string("badges_seen").as_deref(), Some("*"));
}

#[test]
fn backup_without_a_name_keeps_this_devices_name() {
    let two = device(None);
    two.app.edit().put_string("user_name", Some("A")).commit().unwrap();
    let mut file = BackupFile::default();
    two.backups.restore(&file, 1).unwrap();
    assert_eq!(two.app.get_string("user_name").as_deref(), Some("A"));
    file.settings
        .insert("user_name".into(), PrefValue::Str("  B \u{200B}  C ".into()));
    two.backups.restore(&file, 2).unwrap();
    assert_eq!(two.app.get_string("user_name").as_deref(), Some("B C"));
}

#[test]
fn wrongly_typed_settings_are_left_out() {
    let two = device(None);
    two.app.edit().put_int("fade_seconds", 3).commit().unwrap();
    let mut file = BackupFile::default();
    file.settings.insert("fade_seconds".into(), PrefValue::Str("6".into()));
    file.settings.insert("data_saver".into(), PrefValue::Bool(true));
    assert_eq!(
        two.backups.unusable_settings(&file),
        ["fade_seconds".to_string()].into()
    );
    assert_eq!(two.backups.restore(&file, 1).unwrap(), 1);
    assert_eq!(two.app.get_int("fade_seconds", 0), 3);
    assert!(two.app.get_bool("data_saver", false));
}

#[test]
fn local_songs_stay_home() {
    let d = device(None);
    d.db.upsert_song(&song("local:/x.mp3")).unwrap();
    d.db.upsert_song(&song("a")).unwrap();
    let p = d.db.create_playlist("P", 1).unwrap();
    d.db.add_to_playlist(p, "local:/x.mp3", 1).unwrap();
    d.db.record_played(&song("local:/x.mp3"), 5).unwrap();
    d.db.count_play("local:/x.mp3", 5).unwrap();
    d.db.put_note(&SongNote {
        song_id: sid("local:/x.mp3"),
        text: "n".into(),
        edited_at: 1,
    })
    .unwrap();
    d.db.insert_listen(&Listen {
        started_at: 9,
        song_id: sid("local:/x.mp3"),
        seconds_heard: 40,
        skipped: false,
    })
    .unwrap();
    d.trims
        .edit()
        .put_string("local:/x.mp3", Some("1-2"))
        .put_string("a", Some("0-9"))
        .commit()
        .unwrap();
    let b = d.backups.build(1).unwrap();
    assert_eq!(b.songs.len(), 1);
    assert!(b.playlists[0].songs.is_empty());
    assert!(b.history.is_empty() && b.plays.is_empty() && b.notes.is_empty());
    assert_eq!(b.trims.keys().collect::<Vec<_>>(), ["a"]);
    assert_eq!(b.listens.len(), 1);
}

#[test]
fn new_playlists_get_their_order_existing_keep_theirs() {
    let one = device(None);
    for n in ["New", "Old"] {
        let id = one.db.create_playlist(n, 1).unwrap();
        one.app
            .edit()
            .put_string(&PlaylistOrders::key(id), Some("title"))
            .commit()
            .unwrap();
    }
    let file = one.backups.build(1).unwrap();
    let two = device(None);
    let old = two.db.create_playlist("Old", 0).unwrap();
    two.app
        .edit()
        .put_string(&PlaylistOrders::key(old), Some("artist"))
        .commit()
        .unwrap();
    two.backups.restore(&file, 2).unwrap();
    let all = two.db.all_playlists().unwrap();
    let order = |id: PlaylistId| two.app.get_string(&PlaylistOrders::key(id));
    assert_eq!(order(old).as_deref(), Some("artist"));
    let new = all.iter().find(|p| p.name == "New").unwrap().id;
    assert_eq!(order(new).as_deref(), Some("title"));
}

#[test]
fn covers_and_logos_round_trip() {
    let (r1, r2) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let one = device(Some(r1.path()));
    let p = one.db.create_playlist("Mix", 1).unwrap();
    let q = one.db.create_playlist("Has cover", 1).unwrap();
    std::fs::create_dir_all(r1.path().join("covers")).unwrap();
    std::fs::create_dir_all(r1.path().join("logos")).unwrap();
    std::fs::create_dir_all(r1.path().join("artists")).unwrap();
    std::fs::write(r1.path().join("covers/1-1.jpg"), JPEG).unwrap();
    std::fs::write(r1.path().join("covers/2-1.jpg"), JPEG).unwrap();
    std::fs::write(r1.path().join("logos/1-1.png"), PNG).unwrap();
    std::fs::write(r1.path().join("artists/art.png"), PNG).unwrap();
    one.db.set_cover(p, Some("1-1.jpg")).unwrap();
    one.db.set_cover(q, Some("2-1.jpg")).unwrap();
    one.db.set_name_logo(p, Some("1-1.png")).unwrap();
    let look = NameLook {
        logo_file: Some("art.png".into()),
        ..Default::default()
    };
    one.app
        .edit()
        .put_string(
            "artist_names",
            Some(&encode_artist_names(&[("Band".to_string(), look)].into())),
        )
        .commit()
        .unwrap();
    let file = zip_round(&one.backups.build(1).unwrap());
    assert_eq!(file.artist_logos.len(), 1);

    let two = device(Some(r2.path()));
    let mine = two.db.create_playlist("Has cover", 0).unwrap();
    two.db.set_cover(mine, Some("keep.jpg")).unwrap();
    two.backups.restore(&file, 99).unwrap();
    let all = two.db.all_playlists().unwrap();
    let mix = all.iter().find(|p| p.name == "Mix").unwrap();
    let c = mix.cover.clone().unwrap();
    assert_eq!(std::fs::read(r2.path().join("covers").join(&c)).unwrap(), JPEG);
    assert!(c.ends_with("-99.jpg"));
    let l = mix.name_logo.clone().unwrap();
    assert_eq!(std::fs::read(r2.path().join("logos").join(l)).unwrap(), PNG);
    assert_eq!(std::fs::read(r2.path().join("artists/art.png")).unwrap(), PNG);
    assert_eq!(two.db.cover_of(mine).unwrap().as_deref(), Some("keep.jpg"));
    assert_eq!(std::fs::read_dir(r2.path().join("covers")).unwrap().count(), 1);
}

#[test]
fn artist_logo_name_with_slash_is_dropped() {
    let r = tempfile::tempdir().unwrap();
    let d = device(Some(r.path()));
    std::fs::create_dir_all(r.path().join("artists")).unwrap();
    std::fs::write(r.path().join("artists/x.png"), PNG).unwrap();
    let look = NameLook {
        logo_file: Some("../artists/x.png".into()),
        ..Default::default()
    };
    d.app
        .edit()
        .put_string(
            "artist_names",
            Some(&encode_artist_names(&[("Band".to_string(), look)].into())),
        )
        .commit()
        .unwrap();
    assert!(d.backups.build(1).unwrap().artist_logos.is_empty());
    let mut file = BackupFile::default();
    file.artist_logos.insert("../evil.png".into(), PNG.to_vec());
    d.backups.restore(&file, 1).unwrap();
    assert!(!r.path().join("evil.png").exists());
}

#[test]
fn restore_marks_first_launch_seen() {
    let d = device(None);
    d.backups.restore(&BackupFile::default(), 1).unwrap();
    assert!(d.app.get_bool("first_launch_seen", false));
}

#[test]
fn a_restored_backup_is_there_after_reopening() {
    let one = first_device();
    one.app
        .edit()
        .put_string("accent", Some("blue"))
        .put_float("speed", 1.25)
        .put_bool("keep_screen_on", true)
        .commit()
        .unwrap();
    let file = zip_round(&one.backups.build(1).unwrap());
    let r = tempfile::tempdir().unwrap();
    {
        let two = device(Some(r.path()));
        two.backups.restore(&file, 2).unwrap();
    }
    let two = device(Some(r.path()));
    assert_eq!(two.app.get_string("user_name").as_deref(), Some("Ali"));
    assert_eq!(two.app.get_string("accent").as_deref(), Some("blue"));
    assert_eq!(two.app.get_int("fade_seconds", 0), 6);
    assert_eq!(two.app.get_float("speed", 0.0), 1.25);
    let p = two.db.all_playlists().unwrap()[0].id;
    assert_eq!(two.db.playlist_songs(p).unwrap().len(), 2);
    assert_eq!(two.queue.ids().len(), 0); // the queue lives in the app's own file, not this test device's
    assert!(two.backups.build(3).unwrap().settings.contains_key("keep_screen_on"));
}

#[test]
fn save_to_and_read_from() {
    let r = tempfile::tempdir().unwrap();
    let d = first_device();
    let path = r.path().join("b.zip");
    let saved = d.backups.save_to(&path, 5).unwrap();
    assert!(!r.path().join("b.zip.part").exists());
    let (read, unusable) = d.backups.read_from(&path).unwrap();
    assert_eq!((read, unusable), (saved, 0));
}
