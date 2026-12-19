mod common;
use common::{mock, song};
use model::AddOn;
use sources::Http;
use sources::lossless::*;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const NOW: i64 = 1_000;

fn ferry() -> sources::Song {
    song("yt1", "Midnight Ferry", "The Low Tides", 200)
}

fn mpd(codecs: &str) -> String {
    format!(
        r#"<?xml version='1.0' encoding='UTF-8'?><MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static"><Period id="0"><AdaptationSet contentType="audio" mimeType="audio/mp4"><Representation id="FLAC,44100,16" codecs="{codecs}" bandwidth="1011966"><SegmentTemplate initialization="https://cdn.example/0.mp4" media="https://cdn.example/$Number$.mp4"><SegmentTimeline><S d="10"/></SegmentTimeline></SegmentTemplate></Representation></AdaptationSet></Period></MPD>"#
    )
}

fn flac_head() -> ResponseTemplate {
    ResponseTemplate::new(206)
        .insert_header("Content-Range", "bytes 0-3/40000000")
        .set_body_bytes(b"fLaC".to_vec())
}

fn source_of(s: &MockServer) -> AddOnSource {
    let add_on = AddOn {
        key: "hifi-box".into(),
        base: s.uri(),
        name: "Hi-Fi Box".into(),
        version: "1".into(),
        on: true,
        wifi_only: false,
    };
    AddOnSource::new(Http::new("9.9"), add_on, Arc::new(|_| {}))
}

async fn on(s: &MockServer, p: &str, r: ResponseTemplate) {
    Mock::given(method("GET")).and(path(p)).respond_with(r).mount(s).await;
}

fn search_ok() -> ResponseTemplate {
    ResponseTemplate::new(200)
        .set_body_string(r#"{"tracks":[{"id":"t1","title":"Midnight Ferry","artist":"The Low Tides","duration":201}]}"#)
}

fn stream_to(s: &MockServer, extra: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_string(format!(r#"{{"url":"{}/file/t1"{extra}}}"#, s.uri()))
}

async fn happy(s: &MockServer) {
    on(s, "/search", search_ok()).await;
    on(s, "/stream/t1", stream_to(s, "")).await;
    on(s, "/file/t1", flac_head()).await;
}

async fn paths(s: &MockServer) -> Vec<String> {
    s.received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| r.url.path().to_string())
        .collect()
}

#[tokio::test]
async fn finds_a_lossless_copy() {
    let s = mock().await;
    happy(&s).await;
    let a = source_of(&s);
    let found = a.find(&ferry(), NOW).await.unwrap();
    assert_eq!(found.origin, "addon-hifi-box");
    assert_eq!(found.mime, "audio/flac");
    assert_eq!(found.bitrate, Some(1592));
    assert_eq!(*a.status().borrow(), AddOnStatus::Working);
    let reqs = s.received_requests().await.unwrap();
    let stream = reqs.iter().find(|r| r.url.path() == "/stream/t1").unwrap();
    assert_eq!(stream.url.query(), Some("quality=LOSSLESS"));
    let file = reqs.iter().find(|r| r.url.path() == "/file/t1").unwrap();
    assert_eq!(file.headers.get("Range").unwrap(), "bytes=0-3");
}

#[tokio::test]
async fn dash_playlist_accepted_only_for_flac() {
    let s = mock().await;
    on(&s, "/search", search_ok()).await;
    on(
        &s,
        "/stream/t1",
        stream_to(&s, r#","format":"dash","manifest":"dash","encrypted":false"#),
    )
    .await;
    on(&s, "/file/t1", ResponseTemplate::new(200).set_body_string(mpd("flac"))).await;
    let a = source_of(&s);
    let found = a.find(&ferry(), NOW).await.unwrap();
    assert_eq!(found.mime, DASH_MIME);
    assert_eq!(found.bitrate, Some(1011));
    assert_eq!(*a.status().borrow(), AddOnStatus::Working);

    let lossy = mock().await;
    on(&lossy, "/search", search_ok()).await;
    on(&lossy, "/stream/t1", stream_to(&lossy, r#","format":"dash""#)).await;
    on(
        &lossy,
        "/file/t1",
        ResponseTemplate::new(200).set_body_string(mpd("mp4a.40.2")),
    )
    .await;
    let b = source_of(&lossy);
    assert!(b.find(&ferry(), NOW).await.is_none());
    assert_eq!(*b.status().borrow(), AddOnStatus::NoMatch);
}

#[tokio::test]
async fn a_playlist_is_known_by_its_first_bytes_too() {
    let s = mock().await;
    on(&s, "/search", search_ok()).await;
    on(&s, "/stream/t1", stream_to(&s, "")).await;
    on(&s, "/file/t1", ResponseTemplate::new(200).set_body_string(mpd("flac"))).await;
    assert_eq!(source_of(&s).find(&ferry(), NOW).await.unwrap().mime, DASH_MIME);
}

#[tokio::test]
async fn preview_is_refused() {
    let s = mock().await;
    on(
        &s,
        "/search",
        ResponseTemplate::new(200).set_body_string(
            r#"{"tracks":[{"id":"t1","title":"Midnight Ferry","artist":"The Low Tides","duration":30}]}"#,
        ),
    )
    .await;
    let a = source_of(&s);
    assert!(a.find(&ferry(), NOW).await.is_none());
    assert_eq!(*a.status().borrow(), AddOnStatus::NoMatch);
    assert_eq!(paths(&s).await, vec!["/search"]);
}

#[tokio::test]
async fn not_flac_is_refused() {
    for r in [
        ResponseTemplate::new(206).set_body_string("ID3\u{3}...."),
        ResponseTemplate::new(206).set_body_string("#EXTM3U\n#EXT-X-VERSION:3"),
        ResponseTemplate::new(200).set_body_string("fLaC and the whole file"),
    ] {
        let s = mock().await;
        on(&s, "/search", search_ok()).await;
        on(&s, "/stream/t1", stream_to(&s, "")).await;
        on(&s, "/file/t1", r).await;
        assert!(source_of(&s).find(&ferry(), NOW).await.is_none());
    }
}

#[tokio::test]
async fn encrypted_stream_refused() {
    let s = mock().await;
    on(&s, "/search", search_ok()).await;
    on(&s, "/stream/t1", stream_to(&s, r#","encrypted":true"#)).await;
    on(&s, "/file/t1", flac_head()).await;
    assert!(source_of(&s).find(&ferry(), NOW).await.is_none());
    assert!(!paths(&s).await.contains(&"/file/t1".to_string()));
}

#[tokio::test]
async fn home_add_on_may_use_http() {
    let s = mock().await;
    happy(&s).await;
    assert!(s.uri().starts_with("http://"));
    assert!(source_of(&s).find(&ferry(), NOW).await.is_some());
}

#[tokio::test]
async fn empty_clean_title_is_refused() {
    let s = mock().await;
    happy(&s).await;
    assert!(
        source_of(&s)
            .find(&song("yt2", "【】", "The Low Tides", 200), NOW)
            .await
            .is_none()
    );
    assert!(paths(&s).await.is_empty());
}

#[tokio::test]
async fn html_answer_is_no_match() {
    let s = mock().await;
    on(
        &s,
        "/search",
        ResponseTemplate::new(200).set_body_string("<html><body>Sign in to the Wi-Fi</body></html>"),
    )
    .await;
    let a = source_of(&s);
    assert!(a.find(&ferry(), NOW).await.is_none());
    assert_eq!(*a.status().borrow(), AddOnStatus::NoMatch);
}

#[tokio::test]
async fn three_failures_rest_the_add_on() {
    let s = mock().await;
    on(&s, "/search", ResponseTemplate::new(500)).await;
    let a = source_of(&s);
    for i in 0..3 {
        assert!(
            a.find(&song(&format!("yt-{i}"), "Midnight Ferry", "The Low Tides", 200), NOW)
                .await
                .is_none()
        );
    }
    assert_eq!(
        *a.status().borrow(),
        AddOnStatus::NotAnswering {
            retry_at_ms: NOW + 180_000
        }
    );
    assert!(a.skipped(NOW));
    let before = paths(&s).await.len();
    assert!(a.find(&ferry(), NOW).await.is_none());
    assert_eq!(paths(&s).await.len(), before);
    let later = NOW + 180_001;
    assert!(!a.skipped(later));
    a.find(&ferry(), later).await;
    assert_eq!(paths(&s).await.len(), before + 1);
}

#[tokio::test]
async fn one_song_failing_again_is_one_failure() {
    let s = mock().await;
    on(&s, "/search", ResponseTemplate::new(500)).await;
    let a = source_of(&s);
    for _ in 0..5 {
        assert!(a.find(&ferry(), NOW).await.is_none());
    }
    assert!(!a.skipped(NOW));
    a.find(&song("yt-b", "Midnight Ferry", "The Low Tides", 200), NOW).await;
    a.find(&song("yt-c", "Midnight Ferry", "The Low Tides", 200), NOW).await;
    assert!(a.skipped(NOW));
}

#[tokio::test]
async fn slow_is_not_broken() {
    let s = mock().await;
    on(
        &s,
        "/search",
        ResponseTemplate::new(200)
            .set_body_string(r#"{"tracks":[]}"#)
            .set_delay(Duration::from_secs(1)),
    )
    .await;
    let a = source_of(&s).with_timeout(Duration::from_millis(100));
    for i in 0..3 {
        assert!(
            a.find(&song(&format!("yt-{i}"), "Midnight Ferry", "The Low Tides", 200), NOW)
                .await
                .is_none()
        );
    }
    assert!(!a.skipped(NOW));
    assert_eq!(*a.status().borrow(), AddOnStatus::Unknown);
}

#[tokio::test]
async fn sends_nothing_extra() {
    let s = mock().await;
    happy(&s).await;
    source_of(&s).find(&ferry(), NOW).await;
    let reqs = s.received_requests().await.unwrap();
    let r = &reqs[0];
    let own: Vec<String> = r
        .headers
        .iter()
        .map(|(k, _)| k.as_str().to_lowercase())
        .filter(|k| !["host", "connection", "accept-encoding", "accept"].contains(&k.as_str()))
        .collect();
    assert_eq!(own, vec!["user-agent"]);
    assert!(
        r.headers
            .get("user-agent")
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("Spotifry/")
    );
    let q: Vec<(String, String)> = r.url.query_pairs().map(|(k, v)| (k.into(), v.into())).collect();
    assert_eq!(q, vec![("q".to_string(), "midnight ferry The Low Tides".to_string())]);
}

#[tokio::test]
async fn same_song_is_asked_once() {
    let s = mock().await;
    happy(&s).await;
    let a = source_of(&s);
    let song = ferry();
    let (x, y) = tokio::join!(a.find(&song, NOW), a.find(&song, NOW));
    assert!(x.is_some());
    assert_eq!(x, y);
    a.find(&song, NOW).await;
    assert_eq!(paths(&s).await.iter().filter(|p| *p == "/search").count(), 1);
}

#[tokio::test]
async fn log_names_the_add_on() {
    let s = mock().await;
    on(
        &s,
        "/search",
        ResponseTemplate::new(200).set_body_string(r#"{"tracks":[]}"#),
    )
    .await;
    let lines = Arc::new(Mutex::new(Vec::new()));
    let l = lines.clone();
    let add_on = AddOn {
        key: "k".into(),
        base: s.uri(),
        name: "n".into(),
        version: "1".into(),
        on: true,
        wifi_only: false,
    };
    let a = AddOnSource::new(Http::new("1"), add_on, Arc::new(move |x| l.lock().unwrap().push(x)));
    a.find(&ferry(), NOW).await;
    assert!(lines.lock().unwrap()[0].starts_with("k: yt1"));
}
