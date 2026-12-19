use model::{Song, SongId};
use std::path::Path;
use store::{Db, PrefsFile, RestoreQueue, RestoreStatus};

fn sid(s: &str) -> SongId {
    SongId(s.into())
}

fn song(id: &str) -> Song {
    Song {
        id: sid(id),
        title: id.into(),
        artist: "A".into(),
        duration_sec: 1,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

fn db_with(ids: &[&str]) -> Db {
    let db = Db::open_in_memory();
    for i in ids {
        db.upsert_song(&song(i)).unwrap();
    }
    db
}

#[test]
fn add_keeps_order_without_doubles_and_writes_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("restore_pending.json");
    let q = RestoreQueue::new(PrefsFile::open(f.clone()));
    q.add(&[sid("a"), sid("b")]).unwrap();
    q.add(&[sid("b"), sid("c")]).unwrap();
    assert_eq!(q.ids(), vec![sid("a"), sid("b"), sid("c")]);
    assert_eq!(
        RestoreQueue::new(PrefsFile::open(f)).ids(),
        vec![sid("a"), sid("b"), sid("c")]
    );
}

#[tokio::test]
async fn run_saves_each_and_drops_done_ones() {
    let db = db_with(&["a", "b"]);
    db.mark_saved("b", Path::new("/m/b.mp3"), None, 1).unwrap();
    let q = RestoreQueue::new(PrefsFile::in_memory());
    q.add(&[sid("a"), sid("b"), sid("x")]).unwrap();
    let d = db.clone();
    let st = q
        .run(
            &db,
            async |s: Song| d.mark_saved(&s.id.0, Path::new("/m/a.mp3"), None, 2).unwrap(),
            false,
            || false,
        )
        .await;
    assert_eq!(st, RestoreStatus::Idle);
    assert!(q.ids().is_empty());
}

#[tokio::test]
async fn three_failures_in_a_row_stop_the_run() {
    let db = db_with(&["a", "b", "c", "d", "e"]);
    let q = RestoreQueue::new(PrefsFile::in_memory());
    q.add(&["a", "b", "c", "d", "e"].map(sid)).unwrap();
    let st = q.run(&db, async |_s: Song| {}, false, || false).await;
    assert_eq!(st, RestoreStatus::Failed(3));
    assert_eq!(q.ids().len(), 5);
}

#[tokio::test]
async fn metered_with_wifi_only_waits() {
    let db = db_with(&["a"]);
    let q = RestoreQueue::new(PrefsFile::in_memory());
    q.add(&[sid("a")]).unwrap();
    let st = q
        .run(&db, async |_s: Song| panic!("must not save"), true, || true)
        .await;
    assert_eq!(st, RestoreStatus::NeedsWifi);
    assert_eq!(q.ids().len(), 1);
}

#[test]
fn forget_empties_it() {
    let q = RestoreQueue::new(PrefsFile::in_memory());
    q.add(&[sid("a")]).unwrap();
    q.forget();
    assert!(q.ids().is_empty());
}

#[tokio::test]
async fn status_watch_follows_a_run() {
    let db = db_with(&["a"]);
    let q = RestoreQueue::new(PrefsFile::in_memory());
    let rx = q.status();
    assert_eq!(*rx.borrow(), RestoreStatus::Idle);
    q.add(&[sid("a")]).unwrap();
    let seen = q.clone().run(&db, async |_s: Song| {}, true, || true).await;
    assert_eq!(seen, RestoreStatus::NeedsWifi);
    assert_eq!(*rx.borrow(), RestoreStatus::NeedsWifi);
}
