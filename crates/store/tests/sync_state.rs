//! What the app asks the store about sync besides planning and applying, and edits that meet a sync.

use model::{Song, SongId};
use serde_json::json;
use store::*;

const PHONE: &str = "a1a1";
const PC: &str = "d0d0";

fn device(dir: &tempfile::TempDir) -> Store {
    Store::open(DataPaths::at(dir.path().to_path_buf())).unwrap()
}

fn song(id: &str) -> Song {
    Song {
        id: SongId(id.into()),
        title: format!("Title {id}"),
        artist: "Artist".into(),
        duration_sec: 100,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

fn note(s: &Store, id: &str) {
    s.db.upsert_song(&song(id)).unwrap();
    s.db.put_note(&SongNote {
        song_id: SongId(id.into()),
        text: "hi".into(),
        edited_at: 5,
    })
    .unwrap();
}

fn plan(phone: &Store, pc: &Store) -> (String, Outgoing) {
    let out = phone.sync_send(PC, false).unwrap();
    match pc
        .sync_plan(PHONE, out.sync_id.as_deref(), out.changes.clone(), None, 7)
        .unwrap()
    {
        Plan::Apply(r) => {
            phone.sync_receive(PC, (*r).clone(), out.clone()).unwrap();
            (r.sync_id, out)
        }
        other => panic!("{other:?}"),
    }
}

fn synced() -> (Store, Store, [tempfile::TempDir; 2]) {
    let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let (phone, pc) = (device(&dirs[0]), device(&dirs[1]));
    phone.sync_add_peer(PC, "pc").unwrap();
    pc.sync_add_peer(PHONE, "Pixel").unwrap();
    note(&pc, "aaa");
    let (id, _) = plan(&phone, &pc);
    phone.sync_done(PC, &id, 7).unwrap();
    pc.sync_done(PHONE, &id, 7).unwrap();
    (phone, pc, dirs)
}

#[test]
fn peers_have_a_name_and_the_time_of_their_last_sync() {
    let (_, pc, _dirs) = synced();
    pc.sync_add_peer("b2b2", "Old phone").unwrap();
    let peers: Vec<_> = pc
        .sync_peers()
        .unwrap()
        .into_iter()
        .map(|p| (p.peer, p.name, p.last_at))
        .collect();
    assert_eq!(
        peers,
        [
            (PHONE.into(), "Pixel".into(), Some(7)),
            ("b2b2".into(), "Old phone".into(), None)
        ]
    );
}

#[test]
fn news_is_only_what_the_phone_does_not_know() {
    let (phone, pc, _dirs) = synced();
    let (id, news) = pc.sync_news(PHONE).unwrap();
    assert!(id.is_some() && !news);
    note(&pc, "bbb");
    assert_eq!(pc.sync_news(PHONE).unwrap(), (id.clone(), true));

    // planned and not applied here yet: the desktop has something to finish
    let (new, _) = plan(&phone, &pc);
    pc.db.delete_note("bbb").unwrap();
    assert_eq!(pc.sync_news(PHONE).unwrap(), (id, true));
    phone.sync_done(PC, &new, 8).unwrap();
    pc.sync_done(PHONE, &new, 8).unwrap();
    assert_eq!(pc.sync_news(PHONE).unwrap().0, Some(new));
    assert!(pc.sync_news("nobody").is_err());
}

#[test]
fn news_when_a_record_is_left_or_a_stamp_is_gone() {
    let (_, pc, dirs) = synced();
    let sql = rusqlite::Connection::open(dirs[1].path().join("music.db")).unwrap();
    sql.execute(
        r#"INSERT INTO sync_todo (body) VALUES ('{"ops":[],"logos":{},"waiting":[],"files":[]}')"#,
        [],
    )
    .unwrap();
    assert!(pc.sync_news(PHONE).unwrap().1);
    pc.sync_finish_leftovers().unwrap();
    assert!(!pc.sync_news(PHONE).unwrap().1);
    pc.trims.edit().remove(&format!("sync_stamp_{PHONE}")).commit().unwrap();
    assert_eq!(pc.sync_news(PHONE).unwrap(), (None, true));
}

#[test]
fn another_key_deletes_every_sync_row() {
    let (_, pc, dirs) = synced();
    pc.db.clear_listening().unwrap();
    let sql = rusqlite::Connection::open(dirs[1].path().join("music.db")).unwrap();
    let rows = || -> i64 {
        [
            "sync_peers",
            "sync_copy",
            "sync_playlists",
            "sync_local",
            "sync_todo",
            "sync_cleared",
        ]
        .iter()
        .map(|t| {
            sql.query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get::<_, i64>(0))
                .unwrap()
        })
        .sum()
    };
    // no key was kept yet, so nothing says these rows belong to this one
    pc.sync_use_key("k1").unwrap();
    assert_eq!(rows(), 0);
    assert!(
        pc.prefs
            .all()
            .keys()
            .chain(pc.trims.all().keys())
            .all(|k| !k.starts_with("sync_stamp_"))
    );

    pc.sync_add_peer(PHONE, "Pixel").unwrap();
    pc.db.clear_listening().unwrap();
    pc.sync_use_key("k1").unwrap();
    assert_eq!(rows(), 2);
    pc.sync_use_key("k2").unwrap();
    assert_eq!(rows(), 0);
    assert_eq!(pc.db.note("aaa").unwrap().as_deref(), Some("hi"));
}

#[test]
fn only_a_first_sync_marks_badges_seen() {
    let (phone, pc, _dirs) = synced();
    assert_eq!(pc.settings.badges_seen().as_deref(), Some("*"));
    pc.settings.set_badges_seen("FIRST_NOTE");
    note(&phone, "bbb");
    let (id, _) = plan(&phone, &pc);
    phone.sync_done(PC, &id, 9).unwrap();
    pc.sync_done(PHONE, &id, 9).unwrap();
    assert_eq!(pc.settings.badges_seen().as_deref(), Some("FIRST_NOTE"));
}

fn artist(name: &str) -> PickedArtist {
    PickedArtist {
        name: name.into(),
        url: String::new(),
        thumbnail_url: None,
    }
}

#[test]
fn artist_picks_change_only_what_was_changed() {
    let s = Store::in_memory();
    // the list on screen was read before a sync added Synced and removed Gone
    let shown = [artist("Kept"), artist("Dropped"), artist("Gone")];
    let stored = "Kept\tu\t\nDropped\t\t\nodd line\nSynced\t\t";
    s.prefs
        .edit()
        .put_string("picked_artists", Some(stored))
        .commit()
        .unwrap();
    s.settings
        .change_picked_artists(&shown, &[artist("Kept"), artist("Gone"), artist("New")]);
    assert_eq!(
        s.prefs.get_string("picked_artists").unwrap(),
        "Kept\tu\t\nodd line\nSynced\t\t\nNew\t\t"
    );
}

#[test]
fn an_artist_name_leaves_the_other_lines() {
    let s = Store::in_memory();
    let theirs = "abba\tfuture\tneon\t\t";
    s.prefs
        .edit()
        .put_string("artist_names", Some(theirs))
        .commit()
        .unwrap();
    let look = NameLook {
        show: None,
        style: NameStyle::Pixel,
        logo_file: None,
        tint: None,
    };
    s.settings.set_artist_name("x", look);
    let raw = s.prefs.get_string("artist_names").unwrap();
    assert!(raw.starts_with(&format!("{theirs}\nx\t")), "{raw}");
}

#[test]
fn stored_lists_change_in_place() {
    let s = Store::in_memory();
    let stored = r#"[{"key":"a","base":"https://a.example","name":"A","later":1}]"#;
    s.prefs.edit().put_string("add_ons", Some(stored)).commit().unwrap();
    s.settings.change_add_ons(|l| l.push(json!({"key": "b"})));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&s.settings.add_ons_raw().unwrap()).unwrap(),
        json!([{"key":"a","base":"https://a.example","name":"A","later":1}, {"key": "b"}])
    );
    s.radio_favourites.change(|l| l.push(json!({"stationuuid": "u"})));
    assert_eq!(s.radio_favourites.raw().unwrap(), r#"[{"stationuuid":"u"}]"#);
    // a list that can't be read is not replaced, or sync would remove its entries from the phone
    s.prefs
        .edit()
        .put_string("radio_favourites", Some("{broken"))
        .commit()
        .unwrap();
    s.radio_favourites.change(|l| l.clear());
    assert_eq!(s.radio_favourites.raw().unwrap(), "{broken");
}

/// Edits from the app and writes from a sync on two threads: none may be lost.
#[test]
fn edits_at_the_same_moment_are_all_kept() {
    let s = Store::in_memory();
    std::thread::scope(|t| {
        for side in ["x", "y"] {
            let s = &s;
            t.spawn(move || {
                for i in 0..200 {
                    s.settings.set_not_suggested(&format!("{side}{i}"), true);
                    s.radio_favourites
                        .change(|l| l.push(json!({"stationuuid": format!("{side}{i}")})));
                }
            });
        }
    });
    assert_eq!(s.settings.not_suggested().len(), 400);
    let stations: Vec<serde_json::Value> = serde_json::from_str(&s.radio_favourites.raw().unwrap()).unwrap();
    assert_eq!(stations.len(), 400);
}

const JPEG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 1];

/// A write that doesn't come through the app's own connection.
fn sql(s: &Store, statement: &str) {
    let c = rusqlite::Connection::open(s.paths.music_db()).unwrap();
    c.execute_batch(statement).unwrap();
}

#[test]
fn every_change_after_no_news_is_news() {
    type Change = fn(&Store, model::PlaylistId);
    fn text(s: &Store, key: &str, value: &str) {
        s.prefs.edit().put_string(key, Some(value)).commit().unwrap();
    }
    let changes: &[(&str, Change)] = &[
        ("playlist", |s, _| _ = s.db.create_playlist("New", 1).unwrap()),
        ("playlist name", |s, p| s.db.rename_playlist(p, "Renamed").unwrap()),
        ("playlist gone", |s, p| s.db.delete_playlist(p).unwrap()),
        ("member", |s, p| s.db.add_to_playlist(p, "bbb", 1).unwrap()),
        ("order", |s, p| {
            let ids = [SongId("ccc".into()), SongId("aaa".into())];
            s.db.set_playlist_order(p, &ids).unwrap()
        }),
        ("saved", |s, _| {
            s.db.mark_saved("aaa", "/m/a.m4a".as_ref(), None, 5).unwrap()
        }),
        ("note", |s, _| note(s, "bbb")),
        ("note gone", |s, _| s.db.delete_note("aaa").unwrap()),
        ("play", |s, _| s.db.count_play("aaa", 5).unwrap()),
        ("listen", |s, _| {
            let l = Listen {
                started_at: 5,
                song_id: SongId("aaa".into()),
                seconds_heard: 50,
                skipped: false,
            };
            s.db.insert_listen(&l).unwrap()
        }),
        ("history", |s, _| s.db.record_played(&song("aaa"), 10).unwrap()),
        ("cleared", |s, _| s.db.clear_listening().unwrap()),
        ("name", |s, _| text(s, "user_name", "Ana")),
        ("bio", |s, _| text(s, "user_bio", "Loud")),
        ("frame", |s, _| text(s, "user_frame", "vinyl")),
        ("artist", |s, _| s.settings.change_picked_artists(&[], &[artist("New")])),
        ("artist name", |s, _| text(s, "artist_names", "abba\tposter\tcomic\t\t")),
        ("not suggested", |s, _| s.settings.set_not_suggested("bbb", true)),
        ("add-on", |s, _| {
            s.settings
                .change_add_ons(|l| l.push(json!({"key": "one", "base": "https://a.example/one", "name": "One"})))
        }),
        ("station", |s, _| {
            s.radio_favourites
                .change(|l| l.push(json!({"stationuuid": "s1", "name": "FM", "url": "https://r.example/h"})))
        }),
        ("lyrics shift", |s, _| s.settings.set_lyrics_shift("aaa", -250)),
        ("lyrics pick", |s, _| s.settings.set_lyrics_pick("aaa", Some("Deezer"))),
        ("trim", |s, _| {
            s.trims.edit().put_string("aaa", Some("1000,2000")).commit().unwrap()
        }),
        ("other cover", |s, p| {
            std::fs::write(s.paths.playlist_covers().join("d.jpg"), [JPEG, b"d"].concat()).unwrap();
            s.db.set_cover(p, Some("d.jpg")).unwrap()
        }),
        ("cover file replaced", |s, _| {
            std::fs::write(s.paths.playlist_covers().join("c.jpg"), [JPEG, b"new"].concat()).unwrap()
        }),
        ("missing cover file comes back", |s, _| {
            std::fs::write(s.paths.playlist_covers().join("late.jpg"), [JPEG, b"late"].concat()).unwrap()
        }),
        ("another connection", |s, _| {
            sql(s, "UPDATE song_notes SET text = 'other'")
        }),
        ("copy", |s, _| sql(s, "DELETE FROM sync_copy WHERE kind = 'note'")),
        ("left-over record", |s, _| {
            sql(s, "INSERT INTO sync_todo (body) VALUES ('{}')")
        }),
        ("planned sync", |s, _| sql(s, "UPDATE sync_peers SET pending = '{}'")),
        ("settings stamp", |s, _| {
            s.prefs.edit().remove(&format!("sync_stamp_{PHONE}")).commit().unwrap()
        }),
        ("trims stamp", |s, _| {
            s.trims.edit().remove(&format!("sync_stamp_{PHONE}")).commit().unwrap()
        }),
    ];
    for (what, change) in changes {
        let (phone, pc, _dirs) = synced();
        let p = pc.db.create_playlist("Trip", 1).unwrap();
        for id in ["aaa", "bbb", "ccc"] {
            pc.db.upsert_song(&song(id)).unwrap();
        }
        for id in ["aaa", "ccc"] {
            pc.db.add_to_playlist(p, id, 1).unwrap();
        }
        std::fs::create_dir_all(pc.paths.playlist_covers()).unwrap();
        std::fs::write(pc.paths.playlist_covers().join("c.jpg"), JPEG).unwrap();
        pc.db.set_cover(p, Some("c.jpg")).unwrap();
        let q = pc.db.create_playlist("Lost cover", 1).unwrap();
        pc.db.set_cover(q, Some("late.jpg")).unwrap();
        let (id, _) = plan(&phone, &pc);
        phone.sync_done(PC, &id, 8).unwrap();
        pc.sync_done(PHONE, &id, 8).unwrap();
        for _ in 0..2 {
            assert_eq!(pc.sync_news(PHONE).unwrap(), (Some(id.clone()), false), "{what}");
        }
        change(&pc, p);
        for _ in 0..2 {
            assert!(pc.sync_news(PHONE).unwrap().1, "{what}");
        }
    }
}

#[test]
fn no_news_is_remembered_for_one_phone_and_ends_with_its_pairing() {
    let (_, pc, _dirs) = synced();
    pc.sync_use_key("k1").unwrap();
    assert!(pc.sync_news(PHONE).is_err(), "another key");

    let (_, pc, _dirs) = synced();
    pc.sync_add_peer("b2b2", "Other").unwrap();
    assert!(!pc.sync_news(PHONE).unwrap().1);
    assert!(pc.sync_news("b2b2").unwrap().1);
    assert!(!pc.sync_news(PHONE).unwrap().1);
    pc.sync_forget_peer(PHONE).unwrap();
    assert!(pc.sync_news(PHONE).is_err());
    pc.sync_add_peer(PHONE, "Pixel").unwrap();
    assert_eq!(pc.sync_news(PHONE).unwrap(), (None, true));
}
