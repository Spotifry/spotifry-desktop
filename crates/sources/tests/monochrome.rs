mod common;
use common::{mock, song};
use sources::Http;
use sources::lossless::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

fn creep() -> sources::Song {
    song("yt", "Creep", "Radiohead", 238)
}

fn long() -> sources::Song {
    song("yt", "Creep", "Radiohead", 250)
}

fn track(id: &str, title: &str, ms: i64, playable: bool) -> String {
    format!(
        r#"{{"trackId":"{id}","title":"{title}","artistNames":["Radiohead"],"duration":{ms},"playable":{playable}}}"#
    )
}

fn answer(tracks: &[String]) -> String {
    format!(r#"{{"tracks":[{}]}}"#, tracks.join(","))
}

fn good() -> String {
    answer(&[track("9", "Creep", 238640, true)])
}

fn flac(body: &str, code: u16, total: i64) -> ResponseTemplate {
    ResponseTemplate::new(code)
        .insert_header("Content-Range", format!("bytes 0-3/{total}").as_str())
        .set_body_bytes(body.as_bytes().to_vec())
}

fn source(s: &MockServer) -> (Monochrome, Arc<Mutex<Vec<String>>>) {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let l = lines.clone();
    let m = Monochrome::new(Http::new("t"), &s.uri(), Arc::new(move |x| l.lock().unwrap().push(x)));
    (m, lines)
}

async fn search(s: &MockServer, r: ResponseTemplate) {
    Mock::given(method("GET"))
        .and(path("/search/tracks"))
        .respond_with(r)
        .mount(s)
        .await;
}

async fn file(s: &MockServer, r: ResponseTemplate) {
    Mock::given(method("GET"))
        .and(path("/track/9"))
        .respond_with(r)
        .mount(s)
        .await;
}

async fn count(s: &MockServer) -> usize {
    s.received_requests().await.unwrap().len()
}

#[test]
fn reads_the_search_answer() {
    let r = parse_monochrome_results(&answer(&[
        track("1", "Creep", 238640, true),
        track("2", "Creep - Acoustic", 258640, false),
    ]))
    .unwrap();
    assert_eq!(
        (r[0].id.as_str(), r[0].title.as_str(), r[0].duration_ms, r[0].playable),
        ("1", "Creep", 238640, true)
    );
    assert!(!r[1].playable);
    assert!(parse_monochrome_results("{}").unwrap().is_empty());
    assert!(parse_monochrome_results("<html>").is_err());
}

#[tokio::test]
async fn found_flac_gives_bitrate() {
    let s = mock().await;
    search(
        &s,
        ResponseTemplate::new(200).set_body_string(answer(&[track("9", "Creep", 250_000, true)])),
    )
    .await;
    Mock::given(path("/track/9"))
        .and(header("Range", "bytes=0-3"))
        .respond_with(flac("fLaC", 206, 31_250_000))
        .mount(&s)
        .await;
    let (m, _) = source(&s);
    let st = m.find(&long(), 1_000).await.unwrap();
    assert!(st.url.ends_with("/track/9"));
    assert_eq!(
        (st.mime.as_str(), st.origin.as_str(), st.bitrate),
        ("audio/flac", "monochrome", Some(1000))
    );
    assert_eq!(st.expires_at, Some(1_000 + 3_600_000));
    let q = s.received_requests().await.unwrap()[0].url.query().unwrap().to_string();
    assert!(
        q.contains("q=creep+Radiohead") || q.contains("q=creep%20Radiohead"),
        "{q}"
    );
    // asked again: the same link, no request
    assert!(m.find(&long(), 2_000).await.is_some());
    assert_eq!(count(&s).await, 2);
}

#[tokio::test]
async fn only_a_sure_match_counts() {
    let s = mock().await;
    search(
        &s,
        ResponseTemplate::new(200).set_body_string(answer(&[
            track("1", "Creep - Acoustic", 238640, true),
            track("2", "Creep", 258000, true),
            track("3", "Creep", 238640, false),
        ])),
    )
    .await;
    let (m, lines) = source(&s);
    assert!(m.find(&creep(), 0).await.is_none());
    assert_eq!(count(&s).await, 1);
    assert!(lines.lock().unwrap()[0].starts_with("no match for yt"));
}

#[tokio::test]
async fn not_flac_is_remembered() {
    let s = mock().await;
    search(&s, ResponseTemplate::new(200).set_body_string(good())).await;
    file(&s, flac("ID3x", 206, 100)).await;
    let (m, _) = source(&s);
    assert!(m.find(&creep(), 0).await.is_none());
    assert!(m.find(&creep(), 9 * 60_000).await.is_none());
    assert_eq!(count(&s).await, 2);
    assert!(m.find(&creep(), 11 * 60_000).await.is_none());
    assert_eq!(count(&s).await, 4);
}

#[tokio::test]
async fn rate_limit_pauses_a_minute() {
    let s = mock().await;
    search(&s, ResponseTemplate::new(429)).await;
    let (m, _) = source(&s);
    assert!(m.find(&creep(), 1_000).await.is_none());
    assert!(m.find(&creep(), 31_000).await.is_none());
    assert_eq!(count(&s).await, 1);
    s.reset().await;
    search(&s, ResponseTemplate::new(200).set_body_string(good())).await;
    file(&s, flac("fLaC", 206, 29_390_678)).await;
    assert!(m.find(&creep(), 71_000).await.is_some());
}

#[tokio::test]
async fn error_page_pauses_server() {
    let s = mock().await;
    search(&s, ResponseTemplate::new(200).set_body_string("<html>oops</html>")).await;
    let (m, _) = source(&s);
    assert!(m.find(&creep(), 0).await.is_none());
    assert!(m.find(&creep(), 4 * 60_000).await.is_none());
    assert_eq!(count(&s).await, 1);
    assert!(m.find(&creep(), 6 * 60_000).await.is_none());
    assert_eq!(count(&s).await, 2);
}

#[tokio::test]
async fn refused_without_pass_pauses_five_minutes() {
    let s = mock().await;
    search(&s, ResponseTemplate::new(401)).await;
    let (m, _) = source(&s);
    assert!(m.find(&creep(), 0).await.is_none());
    assert!(m.find(&creep(), 60_000).await.is_none());
    assert_eq!(count(&s).await, 1);
    assert!(m.find(&creep(), 6 * 60_000).await.is_none());
    assert_eq!(count(&s).await, 2);
}

#[tokio::test]
async fn refused_file_check_pauses_five_minutes() {
    let s = mock().await;
    search(&s, ResponseTemplate::new(200).set_body_string(good())).await;
    file(&s, ResponseTemplate::new(401)).await;
    let (m, _) = source(&s);
    assert!(m.find(&creep(), 0).await.is_none());
    assert!(m.find(&creep(), 60_000).await.is_none());
    assert_eq!(count(&s).await, 2);
}

struct SlowFirst(Arc<AtomicUsize>, String);
impl Respond for SlowFirst {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        if self.0.fetch_add(1, Ordering::SeqCst) == 0 {
            ResponseTemplate::new(200)
                .set_body_string(self.1.clone())
                .set_delay(Duration::from_millis(800))
        } else {
            ResponseTemplate::new(200).set_body_string(self.1.clone())
        }
    }
}

#[tokio::test]
async fn slow_search_is_asked_twice() {
    let s = mock().await;
    Mock::given(path("/search/tracks"))
        .respond_with(SlowFirst(Arc::new(AtomicUsize::new(0)), good()))
        .mount(&s)
        .await;
    file(&s, flac("fLaC", 206, 29_390_678)).await;
    let (m, lines) = source(&s);
    let m = m.with_timeout(Duration::from_millis(300));
    assert!(m.find(&creep(), 0).await.is_some());
    assert!(lines.lock().unwrap()[0].contains("asking once more"));
}

#[tokio::test]
async fn same_song_asked_at_once_is_one_lookup() {
    let s = mock().await;
    search(
        &s,
        ResponseTemplate::new(200)
            .set_body_string(good())
            .set_delay(Duration::from_millis(200)),
    )
    .await;
    file(&s, flac("fLaC", 206, 29_390_678)).await;
    let (m, _) = source(&s);
    let c = creep();
    let (a, b) = tokio::join!(m.find(&c, 0), m.find(&c, 0));
    assert!(a.is_some() && b.is_some());
    assert_eq!(count(&s).await, 2);
}

#[tokio::test]
async fn only_two_at_once() {
    let s = mock().await;
    search(
        &s,
        ResponseTemplate::new(200)
            .set_body_string(r#"{"tracks":[]}"#)
            .set_delay(Duration::from_millis(300)),
    )
    .await;
    let (m, _) = source(&s);
    let m = Arc::new(m);
    let started = std::time::Instant::now();
    let mut tasks = Vec::new();
    for i in 0..5 {
        let m = m.clone();
        tasks.push(tokio::spawn(async move {
            m.find(&song(&format!("s{i}"), "Creep", "Radiohead", 238), 0).await
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }
    // 5 searches of 300 ms, two at a time: at least 3 rounds
    assert!(
        started.elapsed() >= Duration::from_millis(850),
        "{:?}",
        started.elapsed()
    );
}
