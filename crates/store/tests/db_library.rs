use model::{PlaylistId, Song, SongId};
use std::path::Path;
use store::{Db, NameShow, NameStyle, playlist_look};

fn song(id: &str, title: &str) -> Song {
    Song {
        id: SongId(id.into()),
        title: title.into(),
        artist: "Artist".into(),
        duration_sec: 100,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

fn ids(v: &[Song]) -> Vec<&str> {
    v.iter().map(|s| s.id.0.as_str()).collect()
}

fn setup(names: &[&str]) -> (Db, PlaylistId) {
    let db = Db::open_in_memory();
    for n in names {
        db.upsert_song(&song(n, n)).unwrap();
    }
    let p = db.create_playlist("Road trip", 1).unwrap();
    (db, p)
}

fn rows(db: &Db) -> Vec<String> {
    db.all_playlist_songs()
        .unwrap()
        .into_iter()
        .map(|r| r.song_id.0)
        .collect()
}

#[test]
fn playlists_keep_songs_in_order() {
    let (db, p) = setup(&["a", "b"]);
    db.add_to_playlist(p, "b", 1).unwrap();
    db.add_to_playlist(p, "a", 2).unwrap();
    assert_eq!(rows(&db), ["b", "a"]);
    assert_eq!(ids(&db.playlist_songs(p).unwrap()), ["b", "a"]);
}

#[test]
fn upsert_refreshes_names_but_not_saves() {
    let (db, _) = setup(&["a"]);
    db.mark_saved("a", Path::new("/x/a.opus"), None, 5).unwrap();
    db.upsert_song(&song("a", "New title")).unwrap();
    let s = db.song("a").unwrap().unwrap();
    assert_eq!(s.title, "New title");
    assert_eq!(s.file_path.as_deref(), Some(Path::new("/x/a.opus")));
    assert_eq!(s.saved_at, Some(5));
    db.clear_saved("a").unwrap();
    assert_eq!(db.saved_count().unwrap(), 0);
}

#[test]
fn adding_twice_keeps_one_row() {
    let (db, p) = setup(&["a"]);
    db.add_to_playlist(p, "a", 1).unwrap();
    db.add_to_playlist(p, "a", 2).unwrap();
    let r = db.all_playlist_songs().unwrap();
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].position, 0);
}

#[test]
fn put_back_restores_the_old_place() {
    let (db, p) = setup(&["a", "b", "c"]);
    for (i, s) in ["a", "b", "c"].iter().enumerate() {
        db.add_to_playlist(p, s, i as i64).unwrap();
    }
    let row = db.playlist_song(p, "b").unwrap().unwrap();
    db.remove_from_playlist(p, "b").unwrap();
    assert_eq!(rows(&db), ["a", "c"]);
    db.put_back(&row).unwrap();
    assert_eq!(rows(&db), ["a", "b", "c"]);
    let before = db.all_playlist_songs().unwrap();
    db.put_back(&row).unwrap();
    assert_eq!(db.all_playlist_songs().unwrap(), before);
}

#[test]
fn set_order_saves_hand_order() {
    let (db, p) = setup(&["a", "b", "c"]);
    for (i, s) in ["a", "b", "c"].iter().enumerate() {
        db.add_to_playlist(p, s, i as i64).unwrap();
    }
    db.set_playlist_order(p, &["c", "a", "b"].map(|s| SongId(s.into())))
        .unwrap();
    assert_eq!(ids(&db.playlist_songs(p).unwrap()), ["c", "a", "b"]);
    assert_eq!(ids(&db.playlist_songs_newest_first(p).unwrap()), ["c", "b", "a"]);
}

#[test]
fn counts_and_saved_counts() {
    let (db, p) = setup(&["a", "b"]);
    db.add_to_playlist(p, "a", 1).unwrap();
    db.add_to_playlist(p, "b", 2).unwrap();
    db.mark_saved("a", Path::new("/x/a.opus"), Some(Path::new("/x/a.jpg")), 9)
        .unwrap();
    let list = db.playlists().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!((list[0].song_count, list[0].saved_count), (2, 1));
    assert_eq!(db.cover_rows().unwrap().len(), 2);
    assert_eq!(db.saved_ids().unwrap(), [SongId("a".into())]);
    assert_eq!(db.playlists_with("a").unwrap(), std::slice::from_ref(&p));
    assert_eq!(db.song_ids_in_playlists().unwrap().len(), 2);
}

#[test]
fn name_look_columns() {
    let (db, p) = setup(&[]);
    db.set_name_style(p, "gothic").unwrap();
    let pl = db.playlist(p).unwrap().unwrap();
    let look = playlist_look(&pl);
    assert_eq!(
        (look.show, look.style, look.tint),
        (Some(NameShow::Text), NameStyle::Gothic, Some(true))
    );
    db.set_name_logo(p, Some("l.png")).unwrap();
    assert_eq!(
        playlist_look(&db.playlist(p).unwrap().unwrap()).show,
        Some(NameShow::Own)
    );
    assert_eq!(db.name_logo_of(p).unwrap().as_deref(), Some("l.png"));
    db.set_logo_tint(p, false).unwrap();
    assert!(!db.playlists().unwrap()[0].playlist.logo_tint);
    db.set_name_logo(p, None).unwrap();
    assert_eq!(db.playlist(p).unwrap().unwrap().name_show.as_deref(), Some("text"));
    db.set_cover(p, Some("c.jpg")).unwrap();
    assert_eq!(db.cover_of(p).unwrap().as_deref(), Some("c.jpg"));
    db.rename_playlist(p, "Trip").unwrap();
    assert_eq!(db.playlist(p).unwrap().unwrap().name, "Trip");
}

#[test]
fn deleting_a_playlist_removes_its_rows() {
    let (db, p) = setup(&["a"]);
    db.add_to_playlist(p, "a", 1).unwrap();
    db.delete_playlist(p).unwrap();
    assert!(db.all_playlist_songs().unwrap().is_empty());
    assert!(db.all_playlists().unwrap().is_empty());
}

#[test]
fn ids_query_handles_more_than_999() {
    let db = Db::open_in_memory();
    let all: Vec<SongId> = (0..1200).map(|i| SongId(format!("s{i}"))).collect();
    for i in &all {
        db.upsert_song(&song(&i.0, "t")).unwrap();
    }
    assert_eq!(db.songs_by_ids(&all).unwrap().len(), 1200);
    assert_eq!(db.all_songs().unwrap().len(), 1200);
}

#[test]
fn changes_counter_moves() {
    let (db, p) = setup(&["a"]);
    let rx = db.changes();
    let before = *rx.borrow();
    db.add_to_playlist(p, "a", 1).unwrap();
    assert!(*rx.borrow() > before);
}

#[test]
fn local_file_follows_the_id_or_the_saved_copy() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("a.mp3");
    std::fs::write(&f, b"x").unwrap();
    let db = Db::open_in_memory();
    let local = song(&format!("local:{}", f.display()), "l");
    assert_eq!(db.local_file(&local).unwrap(), Some(f.clone()));
    assert_eq!(db.local_file(&song("local:/nope", "l")).unwrap(), None);
    db.upsert_song(&song("a", "a")).unwrap();
    assert_eq!(db.local_file(&song("a", "a")).unwrap(), None);
    db.mark_saved("a", &f, None, 1).unwrap();
    assert_eq!(db.local_file(&song("a", "a")).unwrap(), Some(f));
}
