use audio::decode::Session;
use audio::fake::FakeStreamSource;
use audio::source::StreamSource;
use audio::stream::replay::{Opened, ReplayStore};
use audio::testutil::TempFolder;
use audio::testutil::TestServer;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::runtime::Handle;

fn handle() -> Handle {
    static RT: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    Handle::try_current().unwrap_or_else(|_| {
        RT.get_or_init(|| tokio::runtime::Runtime::new().unwrap())
            .handle()
            .clone()
    })
}

fn tmp(name: &str) -> TempFolder {
    TempFolder::new(&format!("replay-{name}"))
}

fn store(dir: &Path, limit_mb: u32) -> ReplayStore {
    ReplayStore::new(
        audio::stream::http::http_client(),
        handle(),
        dir.to_path_buf(),
        Arc::new(move || limit_mb),
    )
}

fn stream(url: &str) -> model::Stream {
    model::Stream {
        url: url.into(),
        mime: "audio/flac".into(),
        bitrate: None,
        sample_rate: None,
        headers: vec![],
        origin: "monochrome".into(),
        expires_at: None,
    }
}

async fn wait_until(f: impl Fn() -> bool) {
    for _ in 0..300 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out");
}

fn copy(o: Opened) -> Arc<audio::stream::replay::Copy> {
    match o {
        Opened::Copy(c) => c,
        Opened::Kept(p) => panic!("kept {p:?}"),
    }
}

fn read_all(c: &Arc<audio::stream::replay::Copy>) -> Vec<u8> {
    let mut all = vec![];
    c.reader().read_to_end(&mut all).unwrap();
    all
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dash_stream_fills_the_copy_from_its_bytes() {
    let dir = tmp("dash");
    let flac = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sine.flac")).unwrap();
    let s = TestServer::start(vec![0; 10]);
    let src = FakeStreamSource::new(&dir);
    let mut st = stream(&s.url("/d"));
    st.mime = "application/dash+xml".into();
    src.set_dash(&st.url, flac.clone());
    let store = store(&dir, 0);
    let c = copy(store.open_dash("d1", "addon-x", src.dash_bytes(&st).unwrap()));
    assert_eq!(read_all(&c), flac);
    assert!(Session::open(Box::new(c.reader()), Some("flac"), 48_000).is_ok());
    wait_until(|| dir.join("d1.addon-x").is_file()).await;
    assert_eq!(s.requests(), 0);

    // a seek past what has arrived waits; it asks the server for nothing
    let slow: futures_util::stream::BoxStream<'static, std::io::Result<bytes::Bytes>> = Box::pin(
        futures_util::stream::iter([Ok(bytes::Bytes::from(vec![1u8; 1000]))]).chain(futures_util::stream::pending()),
    );
    let c2 = copy(store.open_dash("d2", "addon-x", slow));
    let mut r = c2.reader();
    let t = std::thread::spawn(move || {
        r.seek(SeekFrom::Start(2_000_000)).unwrap();
        r.read(&mut [0u8; 10])
    });
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!t.is_finished());
    assert_eq!(s.requests(), 0);
    store.drop_all();
    assert!(t.join().unwrap().is_err());
}

use futures_util::StreamExt;

#[tokio::test(flavor = "multi_thread")]
async fn the_copy_gives_the_same_bytes_even_after_the_server_cuts_off() {
    let dir = tmp("cut");
    let data: Vec<u8> = (0..3_000_000).map(|i| (i * 31 % 251) as u8).collect();
    let s = TestServer::builder(data.clone())
        .delay_ms(300)
        .chunk_pause_ms(20)
        .cut_first_at(1_000_000)
        .start();
    let store = store(&dir, 0);
    let c = copy(store.open("s1", "monochrome", &stream(&s.url("/song")), false));
    let mut r = c.reader();
    r.seek(SeekFrom::Start(2_500_000)).unwrap();
    let mut b = [0u8; 100];
    r.read_exact(&mut b).unwrap();
    assert_eq!(&b[..], &data[2_500_000..2_500_100]); // far ahead: fetched as a 512 KB part
    assert_eq!(read_all(&c), data);
    wait_until(|| dir.join("s1.monochrome").is_file()).await;
    let asked = s.requests();
    assert!(
        matches!(store.open("s1", "monochrome", &stream(&s.url("/song")), false), Opened::Kept(p) if std::fs::read(&p).unwrap() == data)
    );
    assert_eq!(s.requests(), asked);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_song_left_half_way_keeps_its_start_and_goes_on_from_there() {
    let dir = tmp("half");
    let data: Vec<u8> = (0..3_000_000).map(|i| (i * 7 % 253) as u8).collect();
    let s = TestServer::builder(data.clone())
        .delay_ms(300)
        .chunk_pause_ms(20)
        .start();
    let store = store(&dir, 0);
    let _ = copy(store.open("h", "youtube", &stream(&s.url("/song")), false));
    let part = dir.join("h.youtube.part");
    wait_until(|| std::fs::metadata(&part).is_ok_and(|m| m.len() >= 500_000)).await;
    store.drop_all();
    let kept = std::fs::read(&part).unwrap();
    assert!((500_000..3_000_000).contains(&kept.len()), "kept {}", kept.len());
    assert_eq!(kept[..], data[..kept.len()]);
    let asked = s.requests();
    let c = copy(store.open("h", "youtube", &stream(&s.url("/song")), false));
    assert_eq!(read_all(&c), data);
    assert_eq!(s.requests(), asked + 1);
    wait_until(|| dir.join("h.youtube").is_file()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_half_kept_song_whose_size_changed_starts_over_and_finishes() {
    let dir = tmp("resized");
    let old: Vec<u8> = (0..3_000_000).map(|i| (i * 7 % 253) as u8).collect();
    let s = TestServer::builder(old).delay_ms(300).chunk_pause_ms(20).start();
    let store = store(&dir, 0);
    let _ = copy(store.open("r", "youtube", &stream(&s.url("/song")), false));
    let part = dir.join("r.youtube.part");
    wait_until(|| std::fs::metadata(&part).is_ok_and(|m| m.len() >= 500_000)).await;
    store.drop_all();
    let new: Vec<u8> = (0..2_000_000).map(|i| (i * 11 % 251) as u8).collect();
    let s2 = TestServer::start(new.clone());
    let _ = copy(store.open("r", "youtube", &stream(&s2.url("/song")), false));
    wait_until(|| dir.join("r.youtube").is_file()).await;
    assert_eq!(std::fs::read(dir.join("r.youtube")).unwrap(), new);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_next_song_opened_alongside_leaves_the_one_still_heard() {
    let dir = tmp("alongside");
    let data: Vec<u8> = (0..1_000_000).map(|i| (i % 249) as u8).collect();
    let s = TestServer::start(data.clone());
    let store = store(&dir, 0);
    let old = copy(store.open("old", "youtube", &stream(&s.url("/a")), false));
    let new = copy(store.open("new", "youtube", &stream(&s.url("/b")), true));
    assert_eq!(read_all(&old), data);
    assert_eq!(read_all(&new), data);
    let mut r = old.reader();
    let _ = copy(store.open("after", "youtube", &stream(&s.url("/c")), false));
    assert!(r.read(&mut [0u8; 10]).is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_songs_played_longest_ago_make_room() {
    let dir = tmp("room");
    let data = vec![7u8; 1_000_000];
    let s = TestServer::start(data);
    let store = store(&dir, 2);
    let at = |s: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(s);
    let set = |p: PathBuf, t| {
        std::fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(t)
            .unwrap()
    };
    for (i, id) in ["a", "b", "c"].iter().enumerate() {
        let _ = store.open(id, "youtube", &stream(&s.url("/s")), false);
        let f = dir.join(format!("{id}.youtube"));
        wait_until(|| f.is_file()).await;
        set(f, at(1_000_000 * (i as u64 + 1)));
    }
    assert!(matches!(
        store.open("b", "youtube", &stream(&s.url("/s")), false),
        Opened::Kept(_)
    ));
    let _ = store.open("d", "youtube", &stream(&s.url("/s")), false);
    wait_until(|| dir.join("d.youtube").is_file()).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!dir.join("a.youtube").exists());
    assert!(dir.join("b.youtube").exists());
    assert!(store.used_bytes() <= 2 * 1024 * 1024);
    store.clear();
    assert_eq!(store.used_bytes(), 0);
}

#[test]
fn an_add_on_copy_is_kept_and_found() {
    let dir = tmp("addon");
    let store = store(&dir, 0);
    let put = |origin: &str, text: &str| {
        let f = store.incoming("yt:1", origin);
        std::fs::write(&f, text).unwrap();
        assert!(store.install("yt:1", origin, &f));
    };
    put("youtube", "opus");
    put("addon-hifi-box", "flac");
    assert_eq!(
        store.best("yt:1", false),
        Some((dir.join("yt_1.addon-hifi-box"), "addon-hifi-box".to_string()))
    );
    assert!(!dir.join("yt_1.youtube").exists());
}

#[test]
fn the_best_kept_copy_plays_and_a_better_one_replaces_the_poorer() {
    let dir = tmp("better");
    let store = store(&dir, 0);
    std::fs::write(dir.join("yt_1.youtube"), "opus").unwrap();
    std::fs::write(dir.join("yt_1.saavn.part"), "half").unwrap();
    assert_eq!(store.best("yt:1", false).unwrap().1, "youtube");
    let f = store.incoming("yt:1", "monochrome");
    std::fs::write(&f, "flac").unwrap();
    assert_eq!(
        store.waiting_better(),
        vec![("yt_1".to_string(), "monochrome".to_string(), f.clone())]
    );
    assert!(store.install("yt:1", "monochrome", &f));
    assert_eq!(store.best("yt:1", false).unwrap().1, "monochrome");
    for gone in ["yt_1.youtube", "yt_1.saavn.part", "yt_1.monochrome.better"] {
        assert!(!dir.join(gone).exists(), "{gone}");
    }
    assert_eq!(std::fs::read_to_string(dir.join("yt_1.monochrome")).unwrap(), "flac");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_song_before_lets_go_of_its_copy_once_it_has_faded_out() {
    let dir = tmp("faded");
    let s = TestServer::start(vec![1u8; 100_000]);
    let store = store(&dir, 0);
    let _ = store.open("a", "youtube", &stream(&s.url("/a")), false);
    let _ = store.open("b", "youtube", &stream(&s.url("/b")), true);
    let f = store.incoming("a", "monochrome");
    std::fs::write(&f, "flac").unwrap();
    assert!(!store.install("a", "monochrome", &f));
    store.faded_out();
    assert!(store.install("a", "monochrome", &f));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_that_gives_up_fails_the_read() {
    let dir = tmp("giveup");
    let s = TestServer::builder(vec![0; 1000]).status(500).start();
    let store = store(&dir, 0);
    let c = copy(store.open("x", "youtube", &stream(&s.url("/x")), false));
    let t = std::time::Instant::now();
    let mut r = c.reader();
    assert!(
        tokio::task::spawn_blocking(move || r.read(&mut [0u8; 10]))
            .await
            .unwrap()
            .is_err()
    );
    assert!(c.gone());
    assert!(t.elapsed() < Duration::from_secs(10));
}
