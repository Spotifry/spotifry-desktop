use audio::fake::FakeStreamSource;
use audio::stream::better::BetterCopies;
use audio::stream::replay::ReplayStore;
use audio::testutil::TempFolder;
use audio::testutil::TestServer;
use model::{Song, SongId, Stream};
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

fn tmp(name: &str) -> TempFolder {
    TempFolder::new(&format!("better-{name}"))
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

fn flac(url: &str) -> Stream {
    Stream {
        url: url.into(),
        mime: "audio/flac".into(),
        bitrate: None,
        sample_rate: None,
        headers: vec![],
        origin: "monochrome".into(),
        expires_at: None,
    }
}

fn store(dir: &Path) -> Arc<ReplayStore> {
    Arc::new(ReplayStore::new(
        audio::stream::http::http_client(),
        tokio::runtime::Handle::current(),
        dir.to_path_buf(),
        Arc::new(|| 0),
    ))
}

fn better(source: Arc<FakeStreamSource>, store: Arc<ReplayStore>, buffered: u64) -> (BetterCopies, Arc<AtomicU64>) {
    let buf = Arc::new(AtomicU64::new(buffered));
    let b = BetterCopies::new(
        audio::stream::http::http_client(),
        source,
        store,
        buf.clone(),
        tokio::runtime::Handle::current(),
        Arc::new(|| 0),
    );
    (b, buf)
}

#[tokio::test(start_paused = true)]
async fn a_look_that_found_nothing_is_asked_again_after_90_s_and_not_a_third_time() {
    let dir = tmp("again");
    let source = Arc::new(FakeStreamSource::new(&dir));
    source.set_best_rank(3);
    // "not now" once, then found
    source.set_better(vec![None, Some(flac("http://127.0.0.1:1/x"))]);
    let (b, _) = better(source.clone(), store(&dir), u64::MAX);
    b.on_heard(&song("yt1"), Some("youtube")).await;
    assert_eq!(source.better_calls(), 1);
    tokio::time::sleep(Duration::from_secs(91)).await;
    assert_eq!(source.better_calls(), 2, "asked again after 90 s");
    tokio::time::sleep(Duration::from_secs(11 * 60)).await;
    assert_eq!(source.better_calls(), 2, "found: not asked a third time");
}

#[tokio::test]
async fn a_copy_finished_before_the_app_closed_goes_in_place_after_it() {
    let dir = tmp("left");
    std::fs::write(dir.join("abc.youtube"), "opus").unwrap();
    std::fs::write(dir.join("abc.monochrome.better"), "flac").unwrap();
    std::fs::write(dir.join("def.monochrome.better.part"), "half").unwrap();
    let st = store(&dir);
    let (b, _) = better(Arc::new(FakeStreamSource::new(&dir)), st.clone(), u64::MAX);
    b.upgrade_when_free(HashSet::from(["abc".to_string()]));
    assert!(dir.join("abc.monochrome.better").exists(), "busy: waits");
    b.upgrade_when_free(HashSet::new());
    assert_eq!(
        st.best("abc", false),
        Some((dir.join("abc.monochrome"), "monochrome".into()))
    );
    assert!(!dir.join("abc.youtube").exists());
    // a download cut off when the app closed is not taken as whole
    assert_eq!(st.best("def", false), None);
}

#[tokio::test]
async fn a_waiting_copy_goes_in_place_right_before_its_song_plays() {
    let dir = tmp("before");
    std::fs::write(dir.join("abc.youtube"), "opus").unwrap();
    std::fs::write(dir.join("abc.monochrome.better"), "flac").unwrap();
    let st = store(&dir);
    let (b, _) = better(Arc::new(FakeStreamSource::new(&dir)), st.clone(), u64::MAX);
    b.upgrade_when_free(HashSet::from(["abc".to_string()]));
    b.install_before_play("abc");
    assert_eq!(
        st.best("abc", false),
        Some((dir.join("abc.monochrome"), "monochrome".into()))
    );
}

#[tokio::test]
async fn low_buffer_holds_the_download() {
    let dir = tmp("low");
    let server = TestServer::start(vec![7u8; 100_000]);
    let source = Arc::new(FakeStreamSource::new(&dir));
    let (b, buf) = better(source, store(&dir), 10_000);
    let s = song("yt2");
    b.offer(&s, flac(&server.url("/a.flac")));
    b.download(&s);
    let part = dir.join("yt2.monochrome.better.part");
    let size = || std::fs::metadata(&part).map_or(0, |m| m.len());
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(size(), 0, "no progress while the song heard has little ready");
    assert!(b.coming().borrow().contains_key("yt2"));
    buf.store(30_000, Ordering::Relaxed);
    let done = dir.join("yt2.monochrome.better");
    for _ in 0..100 {
        if done.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(std::fs::metadata(&done).unwrap().len(), 100_000);
}
