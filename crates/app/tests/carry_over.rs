//! A data folder the Kotlin app wrote still opens in Kotlin after the Rust app has read and written it.
use audio::player::last_queue::LastQueue;
use model::{Song, SongId};
use platform::bot::RulesStore;
use rusqlite::Connection;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;
use store::{DataPaths, ROOM_HASH, Related, SongNote, SongYear, Store, load_change_log};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/kotlin-data");

fn fixture_text(name: &str) -> String {
    std::fs::read_to_string(Path::new(FIXTURES).join(name)).unwrap()
}

fn json_in(dir: &Path, name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(dir.join(name)).unwrap()).unwrap()
}

fn song_id(i: usize) -> String {
    format!("aaaaaaa{i:04}")
}

/// music.db the way Room leaves it, built from the schema file: tables, indices, identity hash, version 9.
fn build_db(path: &Path, schema: &Value) {
    let d = &schema["database"];
    let c = Connection::open(path).unwrap();
    c.pragma_update(None, "journal_mode", "wal").unwrap();
    for e in d["entities"].as_array().unwrap() {
        let table = e["tableName"].as_str().unwrap();
        c.execute_batch(&e["createSql"].as_str().unwrap().replace("${TABLE_NAME}", table))
            .unwrap();
        for i in e["indices"].as_array().into_iter().flatten() {
            c.execute_batch(&i["createSql"].as_str().unwrap().replace("${TABLE_NAME}", table))
                .unwrap();
        }
    }
    for q in d["setupQueries"].as_array().unwrap() {
        c.execute_batch(q.as_str().unwrap()).unwrap();
    }
    c.execute_batch("BEGIN").unwrap();
    for i in 0..3000 {
        let id = if i == 2 {
            "local:/home/user/Music/Song 0002.flac".to_string()
        } else {
            song_id(i)
        };
        let file = (i == 2).then_some("/home/user/Music/Song 0002.flac");
        c.execute(
            "INSERT INTO songs (id,title,artist,durationSec,savedAt,filePath) VALUES (?1,?2,?3,?4,?5,?6)",
            (
                id,
                format!("Song {i:04}"),
                format!("Artist {:02}", i % 40),
                100 + (i % 200) as i64,
                file.map(|_| 1_765_000_000_000i64),
                file,
            ),
        )
        .unwrap();
    }
    for p in 1..=12 {
        c.execute(
            "INSERT INTO playlists (name,createdAt) VALUES (?1,?2)",
            (format!("Playlist {p:02}"), 1_700_000_000_000i64 + p),
        )
        .unwrap();
        for pos in 0..5 {
            c.execute(
                "INSERT INTO playlist_songs (playlistId,songId,position,addedAt) VALUES (?1,?2,?3,?4)",
                (
                    p,
                    song_id(p as usize * 10 + pos),
                    pos as i64,
                    1_700_000_000_000i64 + pos as i64,
                ),
            )
            .unwrap();
        }
    }
    for i in 0..5000 {
        c.execute(
            "INSERT INTO history (songId,playedAt) VALUES (?1,?2)",
            (format!("h{i:010}"), 1_700_000_000_000i64 + i as i64),
        )
        .unwrap();
        c.execute(
            "INSERT INTO listens (startedAt,songId,secondsHeard,skipped) VALUES (?1,?2,?3,?4)",
            (
                1_700_000_000_000i64 + i as i64,
                song_id(i % 3000),
                30 + (i % 90) as i64,
                i % 7 == 0,
            ),
        )
        .unwrap();
    }
    for i in 0..300 {
        c.execute(
            "INSERT INTO plays (songId,count,lastPlayedAt) VALUES (?1,?2,?3)",
            (song_id(i), 1 + (i % 9) as i64, 1_700_000_000_000i64 + i as i64),
        )
        .unwrap();
        c.execute(
            "INSERT INTO song_years (songId,year,checkedAt) VALUES (?1,?2,5)",
            (song_id(i), (i % 5 != 0).then_some(1990 + (i % 30) as i64)),
        )
        .unwrap();
    }
    for i in 0..20 {
        c.execute(
            "INSERT INTO song_notes (songId,text,editedAt) VALUES (?1,?2,7)",
            (song_id(i), format!("Note {i}")),
        )
        .unwrap();
        for pos in 0..4 {
            c.execute(
                "INSERT INTO related (seedId,songId,position,fetchedAt) VALUES (?1,?2,?3,9)",
                (song_id(i), song_id(100 + i * 4 + pos), pos as i64),
            )
            .unwrap();
        }
    }
    c.execute_batch("COMMIT").unwrap();
    c.pragma_update(None, "user_version", d["version"].as_i64().unwrap())
        .unwrap();
}

fn count(c: &Connection, table: &str) -> i64 {
    c.query_row(&format!("SELECT COUNT(*) FROM `{table}`"), [], |r| r.get(0))
        .unwrap()
}

type Column = (String, String, bool, bool);

fn check_room_file(path: &Path, schema: &Value) {
    let c = Connection::open(path).unwrap();
    let version: i64 = c.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
    assert_eq!(version, 9);
    let hash: String = c
        .query_row("SELECT identity_hash FROM room_master_table WHERE id = 42", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(hash, ROOM_HASH);
    assert_eq!(hash, schema["database"]["identityHash"].as_str().unwrap());

    let mut want_tables = BTreeSet::from(["room_master_table".to_string()]);
    for e in schema["database"]["entities"].as_array().unwrap() {
        let table = e["tableName"].as_str().unwrap();
        want_tables.insert(table.to_string());
        let pk_cols: Vec<&str> = e["primaryKey"]["columnNames"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        let want: Vec<Column> = e["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| {
                let name = f["columnName"].as_str().unwrap();
                (
                    name.to_string(),
                    f["affinity"].as_str().unwrap().to_string(),
                    f["notNull"].as_bool().unwrap_or(false),
                    pk_cols.contains(&name),
                )
            })
            .collect();
        let mut s = c.prepare(&format!("PRAGMA table_info(`{table}`)")).unwrap();
        let got: Vec<Column> = s
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?.to_uppercase(),
                    r.get::<_, i64>(3)? != 0,
                    r.get::<_, i64>(5)? != 0,
                ))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(got, want, "columns of {table}");

        let mut s = c.prepare(&format!("PRAGMA index_list(`{table}`)")).unwrap();
        let got: BTreeSet<String> = s
            .query_map([], |r| r.get::<_, String>(1))
            .unwrap()
            .map(Result::unwrap)
            .filter(|n| !n.starts_with("sqlite_autoindex"))
            .collect();
        let want: BTreeSet<String> = e["indices"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|i| i["name"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(got, want, "indices of {table}");

        let mut s = c.prepare(&format!("PRAGMA foreign_key_list(`{table}`)")).unwrap();
        let got: BTreeSet<(String, String, String)> = s
            .query_map([], |r| Ok((r.get(2)?, r.get(3)?, r.get(4)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let mut want = BTreeSet::new();
        for fk in e["foreignKeys"].as_array().into_iter().flatten() {
            let (from, to) = (
                fk["columns"].as_array().unwrap(),
                fk["referencedColumns"].as_array().unwrap(),
            );
            for (f, t) in from.iter().zip(to) {
                want.insert((
                    fk["table"].as_str().unwrap().to_string(),
                    f.as_str().unwrap().to_string(),
                    t.as_str().unwrap().to_string(),
                ));
            }
        }
        assert_eq!(got, want, "foreign keys of {table}");
    }
    let mut s = c
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .unwrap();
    // Room ignores tables it doesn't know, and these are the Wi-Fi sync's
    want_tables.extend(["peers", "copy", "playlists", "local", "todo", "cleared", "key"].map(|t| format!("sync_{t}")));
    let got: BTreeSet<String> = s
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(Result::unwrap)
        .filter(|n| !n.starts_with("sqlite_") && n != "android_metadata")
        .collect();
    assert_eq!(got, want_tables, "no extra tables");
}

fn check_settings(dir: &Path, before: &Value, changed: &str) {
    let now = json_in(dir, "settings.json");
    for (key, v) in now.as_object().unwrap() {
        let ty = v["type"].as_str().unwrap();
        assert!(
            ["boolean", "int", "long", "float", "string", "set"].contains(&ty),
            "{key}: {ty}"
        );
        assert!(v.get("value").is_some(), "{key} has no value");
        if key != changed {
            assert_eq!(v, &before[key], "{key} changed");
        }
    }
    assert_eq!(now.as_object().unwrap().len(), before.as_object().unwrap().len());
    assert_eq!(
        now["future_key"],
        serde_json::json!({"type": "string", "value": "keep me"})
    );
    assert_eq!(
        now["old_pure_black"],
        serde_json::json!({"type": "boolean", "value": true})
    );
}

#[test]
fn carry_over_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let schema: Value = serde_json::from_str(&fixture_text("room-schema-9.json")).unwrap();
    for name in [
        "settings.json",
        "trims.json",
        "smart_trims.json",
        "last_queue.json",
        "music_folder.json",
        "change_log.json",
        "discord-bot-rules.json",
    ] {
        std::fs::write(dir.join(name), fixture_text(name)).unwrap();
    }
    build_db(&dir.join("music.db"), &schema);
    let settings_before = json_in(dir, "settings.json");

    let s = Store::open(DataPaths::at(dir.to_path_buf())).unwrap();

    // read back
    assert_eq!(s.db.all_songs().unwrap().len(), 3000);
    assert_eq!(s.db.playlists().unwrap().len(), 12);
    assert_eq!(s.db.all_playlist_songs().unwrap().len(), 60);
    assert_eq!(s.db.all_history().unwrap().len(), 5000);
    assert_eq!(s.db.listen_count().unwrap(), 5000);
    assert_eq!(s.db.all_plays().unwrap().len(), 300);
    assert_eq!(s.db.all_years().unwrap().len(), 300);
    assert_eq!(s.db.all_notes().unwrap().len(), 20);
    assert_eq!(s.db.related_for(&song_id(3)).unwrap().len(), 4);
    let local = s.db.song("local:/home/user/Music/Song 0002.flac").unwrap().unwrap();
    assert_eq!(local.title, "Song 0002");
    assert_eq!(
        local.file_path.as_deref(),
        Some(Path::new("/home/user/Music/Song 0002.flac"))
    );
    assert_eq!(s.db.song(&song_id(7)).unwrap().unwrap().artist, "Artist 07");
    assert_eq!(s.db.note(&song_id(4)).unwrap().as_deref(), Some("Note 4"));
    assert!(s.settings.discord_presence());
    assert!(!s.settings.keep_in_tray());
    assert!(!s.settings.discord_bot());
    assert_eq!(s.settings.update_checked(), 1_765_900_000_000);
    assert_eq!(s.settings.accent().0, store::Accent::Blue);
    assert_eq!(s.trims.get_string(&song_id(1)).as_deref(), Some("1500,90000"));
    assert_eq!(s.smart_trims.get_string(&song_id(2)).as_deref(), Some("off"));

    // write through the store
    s.settings.set_keep_in_tray(true);
    let new_song = Song {
        id: SongId("aaaaaaa9999".into()),
        title: "Song 9999".into(),
        artist: "Artist 99".into(),
        duration_sec: 210,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    };
    s.db.upsert_song(&new_song).unwrap();
    let list = s.db.create_playlist("Fresh list", 1_800_000_000_000).unwrap();
    s.db.add_to_playlist(list, "aaaaaaa9999", 1_800_000_000_001).unwrap();
    s.db.record_played(&new_song, 1_800_000_000_002).unwrap();
    s.db.count_play("aaaaaaa9999", 1_800_000_000_002).unwrap();
    s.db.put_note(&SongNote {
        song_id: SongId("aaaaaaa9999".into()),
        text: "New note".into(),
        edited_at: 3,
    })
    .unwrap();
    s.db.put_year(&SongYear {
        song_id: SongId("aaaaaaa9999".into()),
        year: Some(2001),
        checked_at: 4,
    })
    .unwrap();
    s.db.replace_related(
        "aaaaaaa9999",
        &[Related {
            seed_id: SongId("aaaaaaa9999".into()),
            song_id: SongId(song_id(1)),
            position: 0,
            fetched_at: 5,
        }],
    )
    .unwrap();
    s.trims
        .edit()
        .put_string("aaaaaaa9999", Some("1000,"))
        .commit()
        .unwrap();
    let mut queue = LastQueue::decode(&fixture_text("last_queue.json")).unwrap();
    queue.position_ms = 1000;
    std::fs::write(s.paths.last_queue(), queue.encode()).unwrap();

    // the other small files
    let rules = RulesStore::open(s.paths.bot_rules());
    assert_eq!(rules.get("100000000000000001").dj_roles[0].name, "DJ");
    assert_eq!(load_change_log(&s.paths.change_log()).len(), 2);
    drop(s);

    // what the Kotlin app opens
    check_room_file(&dir.join("music.db"), &schema);
    let c = Connection::open(dir.join("music.db")).unwrap();
    assert_eq!(count(&c, "songs"), 3001);
    assert_eq!(count(&c, "playlists"), 13);
    assert_eq!(count(&c, "history"), 20); // a play keeps only the newest 20, as the Kotlin app does
    drop(c);
    check_settings(dir, &settings_before, "desktop_keep_in_tray");
    assert_eq!(
        json_in(dir, "settings.json")["desktop_keep_in_tray"],
        serde_json::json!({"type": "boolean", "value": true})
    );
    let trims = json_in(dir, "trims.json");
    assert_eq!(
        trims["aaaaaaa9999"],
        serde_json::json!({"type": "string", "value": "1000,"})
    );
    assert_eq!(
        trims["aaaaaaa0001"],
        json_in(Path::new(FIXTURES), "trims.json")["aaaaaaa0001"]
    );
    for name in [
        "smart_trims.json",
        "music_folder.json",
        "change_log.json",
        "discord-bot-rules.json",
    ] {
        assert_eq!(
            std::fs::read_to_string(dir.join(name)).unwrap(),
            fixture_text(name),
            "{name}"
        );
    }
    let q = LastQueue::decode(&std::fs::read_to_string(dir.join("last_queue.json")).unwrap()).unwrap();
    assert_eq!((q.songs.len(), q.index, q.position_ms), (2, 1, 1000));
}
