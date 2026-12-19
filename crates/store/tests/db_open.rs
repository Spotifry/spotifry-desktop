use rusqlite::Connection;
use serde_json::Value;
use store::{Db, ROOM_HASH, STEPS, StoreError, is_path_safe_id};

fn fixture(name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(format!("tests/fixtures/{name}")).unwrap()).unwrap()
}

fn entities(v: &Value) -> Vec<Value> {
    v["database"]["entities"].as_array().unwrap().clone()
}

fn create_sqls(name: &str) -> Vec<String> {
    entities(&fixture(name))
        .iter()
        .map(|e| {
            e["createSql"]
                .as_str()
                .unwrap()
                .replace("${TABLE_NAME}", e["tableName"].as_str().unwrap())
        })
        .collect()
}

/// (name, type, notnull, default, pk position) per column.
type Cols = Vec<(String, String, bool, Option<String>, i64)>;

fn table_info(c: &Connection, table: &str) -> Cols {
    let mut st = c.prepare(&format!("PRAGMA table_info(`{table}`)")).unwrap();
    st.query_map([], |r| {
        Ok((r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? != 0, r.get(4)?, r.get(5)?))
    })
    .unwrap()
    .map(|r| r.unwrap())
    .collect()
}

fn expect_schema(c: &Connection) {
    for e in entities(&fixture("room-v9.json")) {
        let table = e["tableName"].as_str().unwrap();
        let pk: Vec<&str> = e["primaryKey"]["columnNames"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        let mut want: Cols = e["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| {
                let name = f["columnName"].as_str().unwrap();
                (
                    name.to_string(),
                    f["affinity"].as_str().unwrap().to_string(),
                    f["notNull"].as_bool().unwrap_or(false),
                    f["defaultValue"].as_str().map(String::from),
                    pk.iter().position(|p| *p == name).map_or(0, |i| i as i64 + 1),
                )
            })
            .collect();
        let mut got = table_info(c, table);
        want.sort();
        got.sort();
        assert_eq!(got, want, "table {table}");
    }
}

fn pragma(c: &Connection, name: &str) -> i64 {
    c.pragma_query_value(None, name, |r| r.get(0)).unwrap()
}

fn hash(c: &Connection) -> String {
    c.query_row("SELECT identity_hash FROM room_master_table WHERE id = 42", [], |r| {
        r.get(0)
    })
    .unwrap()
}

/// An old file: version 1 tables, then the first `v - 1` upgrades.
fn old_file(path: &std::path::Path, v: usize) {
    let c = Connection::open(path).unwrap();
    for s in create_sqls("room-v1.json") {
        c.execute_batch(&s).unwrap();
    }
    for (_, sql) in &STEPS[..v - 1] {
        for s in sql.iter() {
            c.execute_batch(s).unwrap();
        }
    }
    c.execute_batch("CREATE TABLE room_master_table (id INTEGER PRIMARY KEY,identity_hash TEXT)")
        .unwrap();
    let v1 = fixture("room-v1.json")["database"]["identityHash"]
        .as_str()
        .unwrap()
        .to_string();
    c.execute("INSERT INTO room_master_table VALUES (42, ?1)", [&v1])
        .unwrap();
    c.execute_batch("INSERT INTO songs (id,title,artist,durationSec) VALUES ('s1','T','A',10)")
        .unwrap();
    c.execute_batch("INSERT INTO playlists (name,createdAt) VALUES ('P',5)")
        .unwrap();
    c.pragma_update(None, "user_version", v as i64).unwrap();
}

#[test]
fn a_new_file_matches_room_version_9() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("music.db");
    drop(Db::open(&path).unwrap());
    let c = Connection::open(&path).unwrap();
    expect_schema(&c);
    let (id, h): (i64, String) = c
        .query_row("SELECT id, identity_hash FROM room_master_table", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!((id, h.as_str()), (42, ROOM_HASH));
    assert_eq!(pragma(&c, "user_version"), 9);
    let mode: String = c.pragma_query_value(None, "journal_mode", |r| r.get(0)).unwrap();
    assert_eq!(mode, "wal");
    let on_delete: String = c
        .query_row(
            "SELECT \"on_delete\" FROM pragma_foreign_key_list('playlist_songs')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(on_delete, "CASCADE");
}

#[test]
fn every_old_version_upgrades() {
    for v in 1..=8 {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("music.db");
        old_file(&path, v);
        drop(Db::open(&path).unwrap());
        let c = Connection::open(&path).unwrap();
        assert_eq!(pragma(&c, "user_version"), 9, "from {v}");
        assert_eq!(hash(&c), ROOM_HASH);
        assert_eq!(
            c.query_row("SELECT count(*) FROM songs WHERE id='s1'", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            c.query_row("SELECT count(*) FROM playlists WHERE name='P'", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        expect_schema(&c);
    }
}

#[test]
fn version_2_rows_get_added_at_from_position() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("music.db");
    old_file(&path, 2);
    let c = Connection::open(&path).unwrap();
    c.execute_batch("INSERT INTO playlist_songs VALUES (1,'a',0),(1,'b',1)")
        .unwrap();
    drop(c);
    drop(Db::open(&path).unwrap());
    let c = Connection::open(&path).unwrap();
    let mut st = c
        .prepare("SELECT position, addedAt FROM playlist_songs ORDER BY position")
        .unwrap();
    let rows: Vec<(i64, i64)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert_eq!(rows, vec![(0, 0), (1, 1)]);
}

#[test]
fn newer_database_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("music.db");
    drop(Db::open(&path).unwrap());
    let c = Connection::open(&path).unwrap();
    c.pragma_update(None, "wal_checkpoint", "TRUNCATE").ok();
    c.pragma_update(None, "user_version", 10).unwrap();
    c.pragma_update(None, "journal_mode", "DELETE").unwrap();
    drop(c);
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(Db::open(&path), Err(StoreError::NewerDatabase(10))));
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn path_safe_ids() {
    for id in ["..\\..\\x", "C:x", "a/b", "..", "", "a\u{1}b"] {
        assert!(!is_path_safe_id(id), "{id:?}");
    }
    assert!(is_path_safe_id("dQw4w9WgXcQ"));
}
