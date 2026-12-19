use model::{Song, SongId};
use std::time::{Duration, Instant};
use store::{Db, Listen, ListenLog, ListenWrite, Related, SongNote, SongYear};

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

fn listen(at: i64, id: &str, secs: u32) -> Listen {
    Listen {
        started_at: at,
        song_id: sid(id),
        seconds_heard: secs,
        skipped: false,
    }
}

fn rel(seed: &str, id: &str, position: i32) -> Related {
    Related {
        seed_id: sid(seed),
        song_id: sid(id),
        position,
        fetched_at: 1,
    }
}

#[test]
fn history_keeps_the_latest_20() {
    let db = Db::open_in_memory();
    for i in 1..=25 {
        db.record_played(&song(&format!("s{i}")), i).unwrap();
    }
    let r = db.recent().unwrap();
    assert_eq!(r.len(), 20);
    assert_eq!(r[0].id.0, "s25");
    assert_eq!(db.all_history().unwrap().len(), 20);
}

#[test]
fn record_played_saves_the_song_row() {
    let db = Db::open_in_memory();
    let s = song("a");
    db.record_played(&s, 1).unwrap();
    assert!(db.song("a").unwrap().is_some());
    assert_eq!(db.recent().unwrap()[0], s);
}

#[test]
fn play_counts_add_up() {
    let db = Db::open_in_memory();
    db.upsert_song(&song("a")).unwrap();
    db.count_play("a", 1).unwrap();
    db.count_play("a", 5).unwrap();
    assert_eq!(db.play_counts(&[sid("a"), sid("zz")]).unwrap()[&sid("a")], 2);
    assert_eq!(db.played_since(3).unwrap(), [sid("a")]);
    assert!(db.played_since(6).unwrap().is_empty());
    assert_eq!(db.most_played(1).unwrap()[0].0.id.0, "a");
    assert_eq!(db.all_plays().unwrap()[0].last_played_at, 5);
}

#[test]
fn listen_update_after_clear_does_not_bring_it_back() {
    let db = Db::open_in_memory();
    db.insert_listen(&listen(10, "a", 3)).unwrap();
    db.clear_listening().unwrap();
    db.update_listen(10, 20, true).unwrap();
    assert_eq!(db.listen_count().unwrap(), 0);
}

#[test]
fn clear_listening_empties_three_tables() {
    let db = Db::open_in_memory();
    db.record_played(&song("a"), 1).unwrap();
    db.count_play("a", 1).unwrap();
    db.insert_listen(&listen(1, "a", 40)).unwrap();
    assert!(db.any_listens().unwrap());
    db.clear_listening().unwrap();
    assert!(db.all_history().unwrap().is_empty());
    assert!(db.all_plays().unwrap().is_empty());
    assert!(!db.any_listens().unwrap());
    assert!(db.song("a").unwrap().is_some());
}

#[test]
fn listen_rows_join_songs_or_none() {
    let db = Db::open_in_memory();
    db.upsert_song(&song("a")).unwrap();
    db.insert_listen(&listen(1, "a", 5)).unwrap();
    db.insert_listen(&listen(2, "ghost", 5)).unwrap();
    let rows = db.all_listens().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].song.as_ref().unwrap().id.0, "a");
    assert!(rows[1].song.is_none());
    assert_eq!(db.listens_since(2).unwrap().len(), 1);
    assert_eq!(db.plain_listens().unwrap().len(), 2);
}

#[test]
fn listen_play_counts_need_30_seconds() {
    let db = Db::open_in_memory();
    db.upsert_song(&song("a")).unwrap();
    db.insert_listen(&listen(1, "a", 29)).unwrap();
    db.insert_listen(&listen(2, "a", 30)).unwrap();
    assert_eq!(db.listen_play_counts().unwrap(), [(sid("a"), 1)]);
}

#[test]
fn related_replace_keeps_only_the_new_list() {
    let db = Db::open_in_memory();
    db.replace_related("s", &[rel("s", "a", 0), rel("s", "b", 1), rel("s", "c", 2)])
        .unwrap();
    db.replace_related("s", &[rel("s", "y", 1), rel("s", "x", 0)]).unwrap();
    let ids: Vec<_> = db.related_for("s").unwrap().into_iter().map(|r| r.song_id.0).collect();
    assert_eq!(ids, ["x", "y"]);
}

#[test]
fn notes_and_years() {
    let db = Db::open_in_memory();
    db.put_note(&SongNote {
        song_id: sid("a"),
        text: "hi".into(),
        edited_at: 1,
    })
    .unwrap();
    assert_eq!(db.note("a").unwrap().as_deref(), Some("hi"));
    assert_eq!(db.all_notes().unwrap().len(), 1);
    db.delete_note("a").unwrap();
    assert_eq!(db.note("a").unwrap(), None);
    db.put_year(&SongYear {
        song_id: sid("a"),
        year: None,
        checked_at: 2,
    })
    .unwrap();
    let years = db.all_years().unwrap();
    assert_eq!(years.len(), 1);
    assert_eq!(years[0].year, None);
}

#[test]
fn listen_log_writes_in_order() {
    let db = Db::open_in_memory();
    let log = ListenLog::start(db.clone());
    log.write(ListenWrite::New(listen(7, "a", 0)));
    log.write(ListenWrite::Heard {
        started_at: 7,
        seconds: 42,
        skipped: true,
    });
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        let rows = db.plain_listens().unwrap();
        if rows.first().is_some_and(|l| l.seconds_heard == 42) {
            assert!(rows[0].skipped);
            break;
        }
        assert!(Instant::now() < end, "listen never updated");
        std::thread::sleep(Duration::from_millis(10));
    }
}
