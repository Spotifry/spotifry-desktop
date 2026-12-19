use rusqlite::Connection;
use serde_json::{Value, json};
use std::path::Path;
use store::{Accent, DataPaths, ROOM_HASH, Store, load_change_log};

fn fixture(name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(format!("tests/fixtures/{name}")).unwrap()).unwrap()
}

/// `music.db` the way Room leaves it: version 9 SQL from the fixture, WAL, identity hash.
fn room_db(path: &Path) {
    let v9 = fixture("room-v9.json");
    let c = Connection::open(path).unwrap();
    c.pragma_update(None, "journal_mode", "wal").unwrap();
    for e in v9["database"]["entities"].as_array().unwrap() {
        let sql = e["createSql"].as_str().unwrap();
        c.execute_batch(&sql.replace("${TABLE_NAME}", e["tableName"].as_str().unwrap()))
            .unwrap();
    }
    c.execute_batch("CREATE TABLE room_master_table (id INTEGER PRIMARY KEY,identity_hash TEXT)")
        .unwrap();
    c.execute(
        "INSERT INTO room_master_table VALUES (42, ?1)",
        [v9["database"]["identityHash"].as_str().unwrap()],
    )
    .unwrap();
    c.execute_batch("BEGIN").unwrap();
    for i in 0..2500 {
        c.execute(
            "INSERT INTO songs (id,title,artist,durationSec) VALUES (?1,?2,'Artist',200)",
            (format!("s{i}"), format!("Song {i}")),
        )
        .unwrap();
    }
    for i in 0..1300 {
        c.execute(
            "INSERT INTO listens (startedAt,songId,secondsHeard,skipped) VALUES (?1,?2,60,0)",
            (1_700_000_000_000i64 + i, format!("s{i}")),
        )
        .unwrap();
    }
    for p in 1..=3 {
        c.execute(
            "INSERT INTO playlists (name,createdAt) VALUES (?1,5)",
            [format!("List {p}")],
        )
        .unwrap();
        c.execute(
            "INSERT INTO playlist_songs (playlistId,songId,position,addedAt) VALUES (?1,?2,0,1)",
            (p, format!("s{p}")),
        )
        .unwrap();
    }
    c.execute_batch("COMMIT").unwrap();
    c.pragma_update(None, "user_version", 9).unwrap();
}

fn typed(v: &str) -> Value {
    json!({"type": "string", "value": v})
}

fn kotlin_folder(dir: &Path) {
    let w = |name: &str, text: String| std::fs::write(dir.join(name), text).unwrap();
    w(
        "settings.json",
        std::fs::read_to_string("tests/fixtures/kotlin-settings.json").unwrap(),
    );
    room_db(&dir.join("music.db"));
    w("trims.json", "{}".into());
    let shapes = ["", "off", "12000,"];
    let smart: serde_json::Map<String, Value> = (0..200).map(|i| (format!("k{i:03}"), typed(shapes[i % 3]))).collect();
    w("smart_trims.json", Value::Object(smart).to_string());
    w(
        "restore_pending.json",
        json!({"restore_pending": typed("s9")}).to_string(),
    );
    let songs: Vec<Value> = (0..30).map(|i| json!({"id": format!("s{i}"), "title": "T"})).collect();
    w(
        "last_queue.json",
        json!({"songs": songs, "index": 2, "repeatMode": 2}).to_string(),
    );
    w("music_folder.json", json!({"a": 1, "b": 2, "c": 3}).to_string());
    w(
        "change_log.json",
        json!([{"v": "1.0", "d": "2026-01-01", "n": "a"}, {"v": "1.1", "d": "", "n": "b"}]).to_string(),
    );
    std::fs::create_dir(dir.join("songs")).unwrap();
    std::fs::create_dir(dir.join("playlist_covers")).unwrap();
}

fn read(dir: &Path, name: &str) -> Vec<u8> {
    std::fs::read(dir.join(name)).unwrap()
}

fn json_of(dir: &Path, name: &str) -> Value {
    serde_json::from_slice(&read(dir, name)).unwrap()
}

#[test]
fn a_kotlin_shaped_folder_opens_without_loss() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    kotlin_folder(dir);
    let stamp = |n: &str| {
        (
            read(dir, n),
            std::fs::metadata(dir.join(n)).unwrap().modified().unwrap(),
        )
    };
    let (queue, folder) = (stamp("last_queue.json"), stamp("music_folder.json"));
    let (trims, smart) = (read(dir, "trims.json"), read(dir, "smart_trims.json"));
    let settings_before = json_of(dir, "settings.json");

    let s = Store::open(DataPaths::at(dir.to_path_buf())).unwrap();
    assert_eq!(s.db.all_songs().unwrap().len(), 2500);
    assert_eq!(s.db.listen_count().unwrap(), 1300);
    assert_eq!(s.db.playlists().unwrap().len(), 3);
    assert_eq!(load_change_log(&s.paths.change_log()).len(), 2);
    assert_eq!(s.settings.accent().0, Accent::Ember);
    assert_eq!(s.restore.ids().len(), 1);

    s.settings.set_cache_mb(2048);
    s.settings.set_cache_mb(1024);
    s.settings.set_cache_mb(5120);
    let mut want = settings_before.clone();
    want["cache_mb"] = json!({"type": "int", "value": 5120});
    assert_eq!(json_of(dir, "settings.json"), want);

    s.smart_trims.edit().put_string("zz", Some("off")).commit().unwrap();
    s.smart_trims.edit().remove("zz").commit().unwrap();
    assert_eq!(read(dir, "smart_trims.json"), smart);
    assert_eq!(read(dir, "trims.json"), trims);
    assert_eq!(stamp("last_queue.json"), queue);
    assert_eq!(stamp("music_folder.json"), folder);
    drop(s);

    let c = Connection::open(dir.join("music.db")).unwrap();
    let v: i64 = c.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
    let h: String = c
        .query_row("SELECT identity_hash FROM room_master_table WHERE id = 42", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!((v, h.as_str()), (9, ROOM_HASH));
}
