use audio::fake::{FakeStreamSource, MemorySaved};
use audio::saving::{DownloadState, Downloads};
use audio::testutil::TempFolder;
use audio::testutil::TestServer;
use audio::{SavedSongs, StreamSource};
use model::{Song, SongId};
use std::sync::Arc;
use std::time::Duration;

fn tmp(name: &str) -> TempFolder {
    TempFolder::new(&format!("downloads-{name}"))
}

fn song(id: &str) -> Song {
    Song {
        id: SongId(id.into()),
        title: id.into(),
        artist: "A".into(),
        duration_sec: 169,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

struct Rig {
    dl: Downloads,
    src: Arc<FakeStreamSource>,
    db: Arc<MemorySaved>,
    dir: TempFolder,
}

fn rig(name: &str) -> Rig {
    let dir = tmp(name);
    let src = Arc::new(FakeStreamSource::new(&dir));
    let db = Arc::new(MemorySaved::default());
    let dl = Downloads::new(
        dir.join("songs"),
        audio::stream::http::http_client(),
        src.clone() as Arc<dyn StreamSource>,
        db.clone() as Arc<dyn SavedSongs>,
        tokio::runtime::Handle::current(),
        Arc::new(|| false),
        Arc::new(|| "youtube".to_string()),
    );
    dl.set_retries(3);
    dl.set_retry_pause_ms(5);
    Rig { dl, src, db, dir }
}

fn body(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i % 251) as u8).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_saved_song_has_its_file_and_cover_and_counts_once_whole() {
    let r = rig("whole");
    let data = body(50_000);
    let audio_srv = TestServer::start(data.clone());
    let big = TestServer::builder(vec![0]).status(404).start();
    let cover = TestServer::start(vec![9u8; 300]);
    r.src.set_links("a", vec![audio_srv.url("/a")]);
    r.src.set_mime("a", "audio/webm");
    r.src.set_covers("a", vec![big.url("/large.jpg"), cover.url("/c.jpg")]);
    r.dl.save(song("a"), false, false).await;
    let file = r.dir.join("songs/a.webm");
    assert_eq!(std::fs::read(&file).unwrap(), data);
    assert_eq!(std::fs::read(r.dir.join("songs/a.jpg")).unwrap(), vec![9u8; 300]);
    let row = r.db.get(&SongId("a".into())).unwrap();
    assert_eq!(row.file_path.as_deref(), Some(file.as_path()));
    assert_eq!(row.thumb_path.as_deref(), Some(r.dir.join("songs/a.jpg").as_path()));
    assert!(row.saved_at.is_some());
    assert_eq!(*r.dl.state("a").borrow(), DownloadState::Saved);
    assert_eq!(r.dl.done_since_idle(), 1);
    assert!(r.dl.pending().is_empty());
    let parts = std::fs::read_dir(r.dir.join("songs"))
        .unwrap()
        .filter(|e| e.as_ref().unwrap().path().extension().is_some_and(|x| x == "part"))
        .count();
    assert_eq!(parts, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_connection_goes_on_and_a_403_gets_a_fresh_link_from_the_start() {
    let r = rig("drop");
    let data = body(200_000);
    let cut = TestServer::builder(data.clone()).cut_first_at(60_000).start();
    r.src.set_links("a", vec![cut.url("/a")]);
    r.dl.save(song("a"), false, false).await;
    assert_eq!(std::fs::read(r.dir.join("songs/a.m4a")).unwrap(), data);
    let ranges = cut.ranges();
    assert_eq!(ranges.len(), 2);
    assert_eq!(ranges[1], "bytes=60000-");

    let denied = TestServer::builder(vec![0]).status(403).start();
    let good = TestServer::start(data.clone());
    r.src.set_links("b", vec![denied.url("/b"), good.url("/b")]);
    r.dl.save(song("b"), false, false).await;
    assert_eq!(std::fs::read(r.dir.join("songs/b.m4a")).unwrap(), data);
    assert_eq!(r.src.invalidated(), 1);
    assert_eq!(good.ranges(), vec!["bytes=0-".to_string()]);
}

#[tokio::test(flavor = "multi_thread")]
async fn three_drops_fail_the_save_and_try_again_uses_the_same_quality() {
    let r = rig("fail");
    let bad = TestServer::builder(vec![0]).status(500).start();
    let mut failures = r.dl.failures();
    r.src.set_links("a", vec![bad.url("/a")]);
    r.dl.save(song("a"), true, false).await;
    assert!(matches!(&*r.dl.state("a").borrow(), DownloadState::Failed(m) if m == "HTTP 500"));
    assert_eq!(bad.requests(), 4);
    assert_eq!(r.dl.failed().len(), 1);
    assert_eq!(failures.try_recv().unwrap().id.0, "a");
    assert!(!r.dir.join("songs/a.m4a").exists());

    let good = TestServer::start(body(1000));
    r.src.set_links("a", vec![good.url("/a")]);
    r.dl.retry(song("a"));
    let mut st = r.dl.state("a");
    tokio::time::timeout(Duration::from_secs(10), st.wait_for(|s| *s == DownloadState::Saved))
        .await
        .unwrap()
        .unwrap();
    let asked = r.src.asked();
    assert_eq!(asked.len(), 2);
    assert!(
        asked
            .iter()
            .all(|o| o.prefer.as_deref() == Some("youtube") && o.patient)
    );
    assert!(r.dl.failed().is_empty());

    // a quiet failure is not announced
    let bad2 = TestServer::builder(vec![0]).status(500).start();
    r.src.set_links("q", vec![bad2.url("/q")]);
    r.dl.save(song("q"), false, true).await;
    assert!(failures.try_recv().is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_drops_what_was_fetched_and_a_second_tap_starts_no_second_writer() {
    let r = rig("cancel");
    let slow = TestServer::builder(body(400_000)).chunk_pause_ms(40).start();
    r.src.set_links("a", vec![slow.url("/a")]);
    let d = r.dl.clone();
    let first = tokio::spawn(async move { d.save(song("a"), false, false).await });
    let mut st = r.dl.state("a");
    tokio::time::timeout(
        Duration::from_secs(10),
        st.wait_for(|s| matches!(s, DownloadState::Downloading(p) if *p > 0.0)),
    )
    .await
    .unwrap()
    .unwrap();
    r.dl.save(song("a"), false, false).await; // returns at once
    assert_eq!(slow.requests(), 1);
    r.dl.cancel("a");
    first.await.unwrap();
    assert_eq!(*r.dl.state("a").borrow(), DownloadState::Idle);
    assert!(r.dl.pending().is_empty() && r.dl.failed().is_empty());
    tokio::time::sleep(Duration::from_millis(200)).await;
    let left: Vec<_> = std::fs::read_dir(r.dir.join("songs")).unwrap().collect();
    assert!(left.is_empty(), "{left:?}");
    assert!(r.db.get(&SongId("a".into())).unwrap().saved_at.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn local_songs_and_unsafe_ids_are_never_saved() {
    let r = rig("unsafe");
    for id in ["local:/x", "a/../b"] {
        r.dl.save(song(id), false, false).await;
        assert_eq!(*r.dl.state(id).borrow(), DownloadState::Idle);
    }
    assert!(r.dl.pending().is_empty());
    assert!(r.db.get(&SongId("a/../b".into())).is_none());
    assert_eq!(std::fs::read_dir(r.dir.join("songs")).unwrap().count(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn leftover_parts_are_cleared_at_start() {
    let dir = tmp("leftover");
    std::fs::create_dir_all(dir.join("songs")).unwrap();
    for f in ["x.part", "x.jpg.part", "keep.m4a"] {
        std::fs::write(dir.join("songs").join(f), b"1").unwrap();
    }
    let src = Arc::new(FakeStreamSource::new(&dir));
    let _ = Downloads::new(
        dir.join("songs"),
        audio::stream::http::http_client(),
        src as Arc<dyn StreamSource>,
        Arc::new(MemorySaved::default()) as Arc<dyn SavedSongs>,
        tokio::runtime::Handle::current(),
        Arc::new(|| false),
        Arc::new(|| "youtube".to_string()),
    );
    let mut left: Vec<_> = std::fs::read_dir(dir.join("songs"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(left, ["keep.m4a"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn states_lists_every_song_in_flight() {
    let r = rig("states");
    let srv = TestServer::builder(body(300_000)).chunk_pause_ms(30).start();
    r.src.set_links("a", vec![srv.url("/a")]);
    r.src.set_links("b", vec![srv.url("/b")]);
    let mut map = r.dl.states();
    let (d1, d2) = (r.dl.clone(), r.dl.clone());
    let ta = tokio::spawn(async move { d1.save(song("a"), false, false).await });
    let tb = tokio::spawn(async move { d2.save(song("b"), false, false).await });
    tokio::time::timeout(
        Duration::from_secs(10),
        map.wait_for(|m| {
            m.len() == 2
                && m.values()
                    .all(|s| matches!(s, DownloadState::Waiting | DownloadState::Downloading(_)))
        }),
    )
    .await
    .unwrap()
    .unwrap();
    ta.await.unwrap();
    tb.await.unwrap();
    assert_eq!(map.borrow().get("a"), Some(&DownloadState::Saved));
    r.dl.remove("a").await;
    assert!(!map.borrow().contains_key("a"));
    assert!(!r.dir.join("songs/a.m4a").exists());
    assert!(r.db.get(&SongId("a".into())).unwrap().saved_at.is_none());
}

#[tokio::test]
async fn cancel_right_after_save_lets_the_song_be_saved_again() {
    let r = rig("cancel-early");
    let ok = TestServer::builder(body(1000)).start();
    let cover = TestServer::start(vec![9u8; 300]);
    r.src.set_links("a", vec![ok.url("/a"), ok.url("/a")]);
    r.src.set_covers("a", vec![cover.url("/c.jpg")]);
    // one poll: save queues its task, which cannot run before this test task yields
    let _ = futures_util::FutureExt::now_or_never(r.dl.save(song("a"), false, false));
    r.dl.cancel_all();
    tokio::task::yield_now().await;
    assert_eq!(*r.dl.state("a").borrow(), DownloadState::Idle);
    tokio::time::timeout(Duration::from_secs(10), r.dl.save(song("a"), false, false))
        .await
        .unwrap();
    assert_eq!(*r.dl.state("a").borrow(), DownloadState::Saved);
}
