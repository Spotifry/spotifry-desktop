use model::{PlaylistId, Song, SongId};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use store::*;

const PEER: &str = "ab12";
const UID: &str = "11111111111111111111111111111111";
const A: &str = "aaaaaaaaaaa";
const B: &str = "bbbbbbbbbbb";
const LOCAL: &str = "local:/music/x.mp3";
const JPEG: [u8; 6] = [0xFF, 0xD8, 0xFF, 0xE0, 1, 2];
const LOGO: [u8; 12] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4];
const ARTIST_LOGO: &[u8] = b"\x89PNG\r\n\x1a\nartist";

/// A store on a temp folder, so the sync tables can be filled with plain SQL.
struct Lib {
    store: Store,
    _dir: tempfile::TempDir,
}

impl Lib {
    fn new() -> Lib {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(DataPaths::at(dir.path().to_path_buf())).unwrap();
        Lib { store, _dir: dir }
    }

    fn sql(&self) -> Connection {
        Connection::open(self.store.paths.music_db()).unwrap()
    }

    fn map_uid(&self, id: PlaylistId, uid: &str) {
        self.sql()
            .execute(
                "INSERT INTO sync_playlists (peer, uid, localId) VALUES (?,?,?)",
                params![PEER, uid, id.0],
            )
            .unwrap();
    }

    fn set_copy(&self, items: &Items) {
        let c = self.sql();
        c.execute("DELETE FROM sync_copy", []).unwrap();
        for ((kind, key), v) in items {
            c.execute(
                "INSERT INTO sync_copy (peer, kind, key, value) VALUES (?,?,?,?)",
                params![PEER, kind, key, v.to_string()],
            )
            .unwrap();
        }
    }

    fn items(&self) -> Items {
        self.store.sync_library(PEER).unwrap().items
    }
}

fn song(id: &str, title: &str, secs: u32, thumb: Option<&str>) -> Song {
    Song {
        id: SongId(id.into()),
        title: title.into(),
        artist: "Daft Punk".into(),
        duration_sec: secs,
        thumbnail_url: thumb.map(Into::into),
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

fn write(dir: std::path::PathBuf, name: &str, bytes: &[u8]) {
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(name), bytes).unwrap();
}

fn listen(at: i64, id: &str) -> Listen {
    Listen {
        started_at: at,
        song_id: SongId(id.into()),
        seconds_heard: 40,
        skipped: false,
    }
}

fn note(id: &str, text: &str, at: i64) -> SongNote {
    SongNote {
        song_id: SongId(id.into()),
        text: text.into(),
        edited_at: at,
    }
}

/// The library `items.json` lists: one of everything.
fn everything() -> (Lib, PlaylistId) {
    let lib = Lib::new();
    let (s, db) = (&lib.store, &lib.store.db);
    let a = song(A, "First", 100, Some("https://img.example/a.jpg"));
    db.upsert_song(&a).unwrap();
    db.upsert_song(&song(B, "Second", 200, None)).unwrap();
    db.mark_saved(A, Path::new("/music/a.m4a"), None, 500).unwrap();

    let p = db.create_playlist("Road  trip", 7).unwrap();
    db.add_to_playlist(p, A, 11).unwrap();
    db.add_to_playlist(p, B, 12).unwrap();
    db.set_name_style(p, "neon").unwrap();
    write(s.paths.playlist_covers(), "c.jpg", &JPEG);
    write(s.paths.playlist_logos(), "l.png", &LOGO);
    db.set_cover(p, Some("c.jpg")).unwrap();
    db.set_name_logo(p, Some("l.png")).unwrap();
    lib.map_uid(p, UID);

    db.record_played(&a, 10).unwrap();
    db.count_play(A, 10).unwrap();
    db.insert_listen(&listen(9000, A)).unwrap();
    db.put_note(&note(A, "  first  dance\n", 600)).unwrap();
    lib.sql()
        .execute(
            "INSERT INTO sync_cleared (id, at) VALUES (?, 5)",
            ["cccccccccccccccccccccccccccccccc"],
        )
        .unwrap();

    write(s.paths.artist_logos(), "d.png", ARTIST_LOGO);
    s.trims.edit().put_string(A, Some("1000,2000")).commit().unwrap();
    let station = json!([{"stationuuid": "961a0000-0000-0000-0000-000000000001", "name": "Harbor FM",
        "url_resolved": "https://radio.example/harbor"}]);
    let add_on = json!([{"key": "one", "base": "https://addon.example/one", "name": "One", "on": false}]);
    s.prefs
        .edit()
        .put_string("user_name", Some("Sam"))
        .put_string("user_bio", Some("Plays   loud"))
        .put_string("user_frame", Some("vinyl"))
        .put_string("picked_artists", Some("Daft Punk\thttps://music.example/daft-punk\t"))
        .put_string("artist_names", Some("daft punk\town\tcomic\td.png\t1"))
        .put_set("not_suggested", &[B.to_string()])
        .put_string("add_ons", Some(&add_on.to_string()))
        .put_string("radio_favourites", Some(&station.to_string()))
        .put_int(&format!("lyrics_shift_{A}"), -250)
        .put_string(&format!("lyrics_pick_{A}"), Some("Deezer"))
        .commit()
        .unwrap();
    (lib, p)
}

fn fixture(name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(format!("tests/fixtures/sync/{name}")).unwrap()).unwrap()
}

fn key(v: &Value) -> (String, String) {
    (v["kind"].as_str().unwrap().into(), v["key"].as_str().unwrap().into())
}

fn items_of(v: &Value) -> Items {
    v.as_array()
        .unwrap()
        .iter()
        .map(|i| (key(i), i["value"].clone()))
        .collect()
}

fn counts(v: &Value) -> BTreeMap<String, u32> {
    serde_json::from_value(v.clone()).unwrap()
}

fn item(kind: &str, k: &str, v: Value) -> ((String, String), Value) {
    ((kind.into(), k.into()), v)
}

fn library(items: Items) -> Library {
    Library {
        items,
        ..Library::default()
    }
}

fn diff(copy: &Items, now: Items) -> Changes {
    differences(copy, &library(now), &BTreeMap::new())
}

#[test]
fn every_kind_is_listed() {
    let (lib, _) = everything();
    assert_eq!(lib.items(), items_of(&fixture("items.json")));
}

#[test]
fn changes_match_the_sample() {
    let want = fixture("changes.json");
    let (lib, p) = everything();
    lib.store.db.add_to_playlist(p, LOCAL, 13).unwrap();
    lib.set_copy(&items_of(&want["copy"]));
    for (uid, n) in counts(&want["localBefore"]) {
        lib.sql()
            .execute(
                "INSERT INTO sync_local (peer, uid, count) VALUES (?,?,?)",
                params![PEER, uid, n],
            )
            .unwrap();
    }
    assert_eq!(
        lib.store.sync_library(PEER).unwrap().local_counts,
        counts(&want["localNow"])
    );
    let got = lib.store.sync_changes(PEER).unwrap();
    assert_eq!(got.set, items_of(&want["set"]));
    let gone: BTreeSet<_> = want["gone"].as_array().unwrap().iter().map(key).collect();
    assert_eq!(got.gone, gone);
    assert_eq!(json!(got.keep), want["keep"]);
    let mut songs: Vec<Value> = got
        .songs
        .iter()
        .map(|s| {
            assert!(s.file_path.is_none() && s.saved_at.is_none());
            json!({"id": s.id.0, "title": s.title, "artist": s.artist, "durationSec": s.duration_sec,
                "thumbnailUrl": s.thumbnail_url})
        })
        .collect();
    songs.sort_by_key(|s| s["id"].to_string());
    assert_eq!(json!(songs), want["songs"]);
}

#[test]
fn local_songs_never_appear() {
    let lib = Lib::new();
    let (s, db) = (&lib.store, &lib.store.db);
    let local = song(LOCAL, "Mine", 10, None);
    let p = db.create_playlist("Mine", 1).unwrap();
    db.record_played(&local, 10).unwrap();
    db.mark_saved(LOCAL, Path::new("/music/x.mp3"), None, 5).unwrap();
    db.add_to_playlist(p, LOCAL, 11).unwrap();
    db.count_play(LOCAL, 10).unwrap();
    db.insert_listen(&listen(1, LOCAL)).unwrap();
    db.put_note(&note(LOCAL, "n", 1)).unwrap();
    s.trims.edit().put_string(LOCAL, Some("1,2")).commit().unwrap();
    s.prefs
        .edit()
        .put_set("not_suggested", &[LOCAL.to_string()])
        .put_int(&format!("lyrics_shift_{LOCAL}"), 100)
        .put_string(&format!("lyrics_pick_{LOCAL}"), Some("Deezer"))
        .commit()
        .unwrap();
    let library = s.sync_library(PEER).unwrap();
    let uid = format!("new:{}", p.0);
    assert_eq!(library.local_counts, BTreeMap::from([(uid.clone(), 1)]));
    assert_eq!(library.items[&("order".to_string(), uid)], json!([]));
    for ((kind, key), v) in &library.items {
        assert!(
            !key.contains("local:") && !v.to_string().contains("local:"),
            "{kind} {key} {v}"
        );
    }
}

#[test]
fn differences_find_add_edit_remove() {
    let copy = Items::from([
        item("note", "keep", json!({"text": "k", "editedAt": 1})),
        item("note", "edit", json!({"text": "a", "editedAt": 1})),
        item("note", "drop", json!({"text": "d", "editedAt": 1})),
    ]);
    let now = Items::from([
        item("note", "keep", json!({"editedAt": 1, "text": "k"})),
        item("note", "edit", json!({"text": "b", "editedAt": 2})),
        item("note", "add", json!({"text": "n", "editedAt": 3})),
    ]);
    let c = diff(&copy, now);
    assert_eq!(c.set.keys().map(|k| k.1.as_str()).collect::<Vec<_>>(), ["add", "edit"]);
    assert_eq!(c.gone, BTreeSet::from([("note".to_string(), "drop".to_string())]));
    assert!(c.keep.is_empty());
}

#[test]
fn an_absent_field_equals_null() {
    let copy = Items::from([item("artist", "x", json!({"name": "X", "url": ""}))]);
    let now = Items::from([item(
        "artist",
        "x",
        json!({"name": "X", "url": "", "thumbnailUrl": null}),
    )]);
    assert!(diff(&copy, now).set.is_empty());
}

#[test]
fn trimmed_history_is_not_gone() {
    for kind in ["history", "saved", "play", "listen"] {
        let all: Items = (0..21).map(|i| item(kind, &i.to_string(), json!({"at": i}))).collect();
        let now: Items = all.clone().into_iter().take(20).collect();
        let c = diff(&all, now);
        assert!(c.gone.is_empty() && c.set.is_empty(), "{kind}");
    }
}

#[test]
fn download_time_is_not_a_change() {
    let copy = Items::from([item("saved", A, json!({"savedAt": 1}))]);
    let now = Items::from([item("saved", A, json!({"savedAt": 2}))]);
    assert!(diff(&copy, now).set.is_empty());
}

#[test]
fn a_clear_sends_all_listening() {
    let lib = Lib::new();
    let db = &lib.store.db;
    for _ in 0..7 {
        db.count_play(A, 10).unwrap();
        db.count_play(B, 10).unwrap();
    }
    db.clear_listening().unwrap();
    lib.set_copy(&lib.items());
    db.count_play(B, 10).unwrap();
    lib.set_copy(&lib.items());
    db.clear_listening().unwrap();
    db.count_play(B, 10).unwrap();
    let c = lib.store.sync_changes(PEER).unwrap();
    let kinds: Vec<_> = c.set.keys().map(|(k, key)| (k.as_str(), key.as_str())).collect();
    assert_eq!(kinds, [("cleared", "listening"), ("play", B)]);
    assert!(c.gone.is_empty());
}

#[test]
fn a_marker_with_the_same_id_is_not_a_clear() {
    let with = |at: i64| {
        Items::from([
            item("cleared", "listening", json!({"id": "m", "at": at})),
            item("play", A, json!({"count": 1, "lastPlayedAt": 1})),
        ])
    };
    assert_eq!(diff(&with(0), with(1000)), Changes::default());
}

#[test]
fn values_are_read_raw() {
    let lib = Lib::new();
    lib.store.db.create_playlist("Two  spaces ", 1).unwrap();
    lib.store
        .prefs
        .edit()
        .put_string(
            "artist_names",
            Some("X\tposter\tcomic\t\t\nX\ttext\tneon\t\t0\nbad line"),
        )
        .put_string("picked_artists", Some(" Two  Spaces \tu\tt\ntwo  spaces\tv\tw"))
        .commit()
        .unwrap();
    let items = lib.items();
    assert_eq!(
        items[&("artistName".to_string(), "X".to_string())],
        json!({"show": "poster", "style": "comic", "logoFile": null, "tint": null})
    );
    assert_eq!(
        items[&("artist".to_string(), "two  spaces".to_string())]["name"],
        " Two  Spaces "
    );
    let playlist = items.iter().find(|((k, _), _)| k == "playlist").unwrap().1;
    assert_eq!(playlist["name"], "Two  spaces ");
}

#[test]
fn bad_old_row_is_left_out() {
    let lib = Lib::new();
    let db = &lib.store.db;
    let p = db.create_playlist("P", 1).unwrap();
    db.add_to_playlist(p, "../etc", 1).unwrap();
    db.add_to_playlist(p, A, 2).unwrap();
    db.count_play("a/b", 1).unwrap();
    db.insert_listen(&listen(1, "a/b")).unwrap();
    let long = "x".repeat(17 * 1024);
    db.put_note(&note(A, &long, 1)).unwrap();
    lib.store
        .prefs
        .edit()
        .put_string("user_name", Some(&"n".repeat(4 * 1024 + 1)))
        .commit()
        .unwrap();
    // synced before the row went bad
    lib.set_copy(&Items::from([
        item("note", A, json!({"text": "short", "editedAt": 0})),
        item("profile", "user_name", json!("Sam")),
    ]));
    let c = lib.store.sync_changes(PEER).unwrap();
    let kinds: Vec<_> = c.set.keys().map(|(k, _)| k.as_str()).collect();
    assert_eq!(kinds, ["member", "order", "playlist"]);
    assert_eq!(c.set[&("order".to_string(), format!("new:{}", p.0))], json!([A]));
    assert!(c.gone.is_empty());
}

#[test]
fn a_playlist_that_fails_is_left_out_whole() {
    let lib = Lib::new();
    let db = &lib.store.db;
    let p = db.create_playlist(&"x".repeat(17 * 1024), 1).unwrap();
    db.add_to_playlist(p, A, 2).unwrap();
    lib.map_uid(p, UID);
    // synced while the name still passed, with a song removed since
    lib.set_copy(&Items::from([
        item("playlist", UID, json!({"name": "Short"})),
        item("member", &format!("{UID}/{A}"), json!({"addedAt": 1})),
        item("member", &format!("{UID}/{B}"), json!({"addedAt": 1})),
        item("order", UID, json!([B, A])),
    ]));
    let c = lib.store.sync_changes(PEER).unwrap();
    assert!(c.set.is_empty() && c.gone.is_empty(), "{:?} {:?}", c.set, c.gone);
}

/// The kinds reported gone when `key` holds `value` and the copy has two items of `kind`.
fn gone_with(key: &str, value: PrefValue, kind: &str) -> usize {
    let lib = Lib::new();
    lib.store.prefs.edit().put(key, value).commit().unwrap();
    lib.set_copy(&Items::from([
        item(kind, "one", json!("v")),
        item(kind, "two", json!("v")),
    ]));
    lib.store.sync_changes(PEER).unwrap().gone.len()
}

#[test]
fn unreadable_settings_are_not_removals() {
    let text = |s: &str| PrefValue::Str(s.into());
    let lists = [
        ("add_ons", "addOn"),
        ("radio_favourites", "station"),
        ("picked_artists", "artist"),
        ("artist_names", "artistName"),
    ];
    for (key, kind) in lists {
        assert_eq!(gone_with(key, text("[{broken"), kind), 0, "{key}");
        assert_eq!(gone_with(key, PrefValue::Int(1), kind), 0, "{key}");
        assert_eq!(gone_with(key, text(""), kind), 2, "{key}");
    }
    assert_eq!(gone_with("add_ons", text("[]"), "addOn"), 2);
    assert_eq!(gone_with("not_suggested", text("x"), "notSuggested"), 0);
    assert_eq!(gone_with("not_suggested", PrefValue::Set(vec![]), "notSuggested"), 2);
    assert_eq!(gone_with("user_name", PrefValue::Int(1), "profile"), 0);
}

#[test]
fn empty_artist_fields_are_null() {
    let lib = Lib::new();
    lib.store
        .prefs
        .edit()
        .put_string("artist_names", Some("X\t\t\t\t"))
        .put_string("picked_artists", Some("X\t\t"))
        .commit()
        .unwrap();
    let items = lib.items();
    assert_eq!(
        items[&("artistName".to_string(), "X".to_string())],
        json!({"show": null, "style": "", "logoFile": null, "tint": null})
    );
    assert_eq!(
        items[&("artist".to_string(), "x".to_string())],
        json!({"name": "X", "url": "", "thumbnailUrl": null})
    );
}

#[test]
fn one_unreadable_entry_stops_removals_of_its_kind_only() {
    let text = |s: &str| PrefValue::Str(s.into());
    let lib = Lib::new();
    let s = &lib.store;
    s.trims
        .edit()
        .put("old", PrefValue::Int(1))
        .put_string("new", Some("1,2"))
        .commit()
        .unwrap();
    s.prefs
        .edit()
        .put("lyrics_shift_old", text("x"))
        .put_int("lyrics_shift_new", 5)
        .put("lyrics_pick_old", PrefValue::Int(1))
        .put_string("lyrics_pick_new", Some("Deezer"))
        .put("add_ons", text(r#"[{"base": "old"}, {"base": "new", "name": "N"}]"#))
        .put("radio_favourites", text(r#"[{"name": "old"}, {"stationuuid": "new"}]"#))
        .put("picked_artists", text("old\tu\n\nnew\tu\tt"))
        .put("artist_names", text("old\ttext\n\nnew\ttext\tneon\t\t"))
        .commit()
        .unwrap();
    let kinds = [
        "addOn",
        "artist",
        "artistName",
        "lyricsPick",
        "lyricsShift",
        "station",
        "trim",
    ];
    lib.set_copy(&kinds.iter().map(|k| item(k, "old", json!("v"))).collect());
    let c = s.sync_changes(PEER).unwrap();
    let set: Vec<_> = c.set.keys().map(|(k, key)| (k.as_str(), key.as_str())).collect();
    assert_eq!(set, kinds.map(|k| (k, "new")));
    assert!(c.gone.is_empty(), "{:?}", c.gone);
}

#[test]
fn blank_lines_are_not_unreadable_entries() {
    let text = PrefValue::Str("\n  \nA\tu\tt\n\n".into());
    assert_eq!(gone_with("picked_artists", text, "artist"), 2);
}

#[test]
fn only_name_and_bio_have_the_short_limit() {
    let lib = Lib::new();
    let long = "x".repeat(5 * 1024);
    lib.store
        .prefs
        .edit()
        .put_string("user_name", Some(&long))
        .put_string("user_bio", Some(&long))
        .put_string("user_frame", Some(&long))
        .commit()
        .unwrap();
    let c = lib.store.sync_changes(PEER).unwrap();
    assert_eq!(c.set.keys().map(|k| k.1.as_str()).collect::<Vec<_>>(), ["user_frame"]);
}

#[test]
fn an_unchanged_picture_is_not_read_again() {
    let (lib, _) = everything();
    let file = lib.store.paths.playlist_covers().join("c.jpg");
    let cover = || lib.items()[&("playlist".to_string(), UID.to_string())]["cover"].clone();
    let first = cover();
    let stamp = std::fs::metadata(&file).unwrap().modified().unwrap();
    let rewrite = |bytes: &[u8], at| {
        std::fs::write(&file, bytes).unwrap();
        let f = std::fs::File::options().write(true).open(&file).unwrap();
        f.set_modified(at).unwrap();
    };
    // same name, size and time: only a second read could tell the bytes differ
    rewrite(&[0xFF, 0xD8, 0xFF, 0xE0, 3, 4], stamp);
    assert_eq!(cover(), first);
    rewrite(
        &[0xFF, 0xD8, 0xFF, 0xE0, 3, 4],
        stamp + std::time::Duration::from_secs(1),
    );
    let changed = cover();
    assert!(changed.is_string() && changed != first);
}

#[test]
fn missing_picture_sends_the_old_hash() {
    let (lib, _) = everything();
    let paths = &lib.store.paths;
    std::fs::remove_file(paths.playlist_covers().join("c.jpg")).unwrap();
    std::fs::remove_file(paths.artist_logos().join("d.png")).unwrap();
    let playlist = ("playlist".to_string(), UID.to_string());
    let artist = ("artistName".to_string(), "daft punk".to_string());
    let without = lib.items();
    assert_eq!(without[&playlist]["cover"], Value::Null);
    assert_eq!(without[&artist]["logoFile"], Value::Null);
    lib.set_copy(&Items::from([
        item("playlist", UID, json!({"cover": "0ld"})),
        item("artistName", "daft punk", json!({"logoFile": "0ld2"})),
    ]));
    let with = lib.items();
    assert_eq!(with[&playlist]["cover"], "0ld");
    assert_eq!(with[&artist]["logoFile"], "0ld2");
}

#[test]
fn gained_local_song_sets_keep() {
    let at = |n: u32| BTreeMap::from([(UID.to_string(), n)]);
    for (before, now, want) in [(0, 1, true), (1, 1, false), (1, 0, false)] {
        let library = Library {
            items: Items::new(),
            local_counts: at(now),
            ..Library::default()
        };
        let keep = differences(&Items::new(), &library, &at(before)).keep;
        assert_eq!(keep.contains(UID), want, "{before} -> {now}");
    }
}

#[test]
fn clearing_makes_a_new_marker() {
    let lib = Lib::new();
    let marker = || lib.items()[&("cleared".to_string(), "listening".to_string())].clone();
    lib.store.db.clear_listening().unwrap();
    let one = marker();
    lib.store.db.clear_listening().unwrap();
    let two = marker();
    assert_ne!(one["id"], two["id"]);
    assert_eq!(two["id"].as_str().unwrap().len(), 32);
    assert!(two["at"].as_i64().unwrap() > 1_700_000_000_000);
    // a clear that can't save its marker clears nothing
    lib.store.db.count_play(A, 1).unwrap();
    lib.sql().execute("DROP TABLE sync_cleared", []).unwrap();
    assert!(lib.store.db.clear_listening().is_err());
    assert_eq!(lib.store.db.all_plays().unwrap().len(), 1);
}

#[test]
fn old_database_still_opens() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("music.db");
    drop(Db::open(&file).unwrap());
    let tables = [
        "sync_peers",
        "sync_copy",
        "sync_playlists",
        "sync_local",
        "sync_todo",
        "sync_cleared",
    ];
    let c = Connection::open(&file).unwrap();
    for t in tables {
        c.execute(&format!("DROP TABLE {t}"), []).unwrap();
    }
    drop(c);
    drop(Db::open(&file).unwrap());
    let c = Connection::open(&file).unwrap();
    let version: i64 = c.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
    let hash: String = c
        .query_row("SELECT identity_hash FROM room_master_table", [], |r| r.get(0))
        .unwrap();
    assert_eq!((version, hash.as_str()), (DB_VERSION, ROOM_HASH));
    for t in tables {
        c.prepare(&format!("SELECT * FROM {t}")).unwrap();
    }
}
