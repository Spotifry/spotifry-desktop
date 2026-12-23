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
    s.settings
        .set_add_ons_raw(r#"[{"key":"a","base":"https://a.example","name":"A","later":1}]"#);
    s.settings.change_add_ons(|l| l.push(json!({"key": "b"})));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&s.settings.add_ons_raw().unwrap()).unwrap(),
        json!([{"key":"a","base":"https://a.example","name":"A","later":1}, {"key": "b"}])
    );
    s.radio_favourites.change(|l| l.push(json!({"stationuuid": "u"})));
    assert_eq!(s.radio_favourites.raw().unwrap(), r#"[{"stationuuid":"u"}]"#);
    // a list that can't be read is not replaced, or sync would remove its entries from the phone
    s.radio_favourites.set_raw("{broken");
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
