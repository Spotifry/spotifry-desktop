mod common;
use common::{fixture, mock};
use serde_json::{Value, json};
use sources::youtube::{Json, PLAYER_CLIENTS, YouTube, pick_stream};
use sources::{Http, SourceError};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn audio(mime: &str, avg: u64, url: &str) -> Value {
    json!({"mimeType": mime, "averageBitrate": avg, "bitrate": avg + 1000, "audioSampleRate": "44100", "url": url})
}

fn player(formats: Vec<Value>, hls: Option<&str>) -> Json {
    let mut data = json!({"adaptiveFormats": formats});
    if let Some(h) = hls {
        data["hlsManifestUrl"] = json!(h);
    }
    Json(json!({"playabilityStatus": {"status": "OK"}, "streamingData": data}))
}

fn pick(a: &Json, low: bool, now: i64) -> sources::Result<Option<(sources::Stream, Option<u64>)>> {
    pick_stream(a, &PLAYER_CLIENTS[0], low, now)
}

#[test]
fn picks_best_m4a() {
    let a = player(
        vec![
            audio("audio/mp4; codecs=\"mp4a.40.2\"", 48000, "https://x/low"),
            audio("audio/mp4; codecs=\"mp4a.40.2\"", 128000, "https://x/high"),
        ],
        None,
    );
    let (s, _) = pick(&a, false, 0).unwrap().unwrap();
    assert_eq!(
        (s.url.as_str(), s.mime.as_str(), s.bitrate),
        ("https://x/high", "audio/mp4", Some(128))
    );
    assert_eq!(s.sample_rate, Some(44100));
    assert_eq!(s.origin, "youtube");
}

#[test]
fn picks_highest_any_audio() {
    let a = player(
        vec![
            audio("audio/mp4; codecs=\"mp4a.40.2\"", 128000, "https://x/m"),
            audio("audio/webm; codecs=\"opus\"", 160000, "https://x/w"),
            audio("audio/mp4; codecs=\"mp4a.40.5\"", 48000, "https://x/l"),
        ],
        None,
    );
    let (s, _) = pick(&a, false, 0).unwrap().unwrap();
    assert_eq!((s.mime.as_str(), s.bitrate), ("audio/webm", Some(160)));
    let (s, _) = pick(&a, true, 0).unwrap().unwrap();
    assert_eq!((s.mime.as_str(), s.bitrate), ("audio/mp4", Some(48)));
}

#[test]
fn ignores_formats_without_url() {
    let mut no_url = audio("audio/mp4", 256000, "");
    no_url.as_object_mut().unwrap().remove("url");
    let a = player(vec![no_url, audio("audio/mp4", 64000, "https://x/ok")], None);
    assert_eq!(pick(&a, false, 0).unwrap().unwrap().0.url, "https://x/ok");
}

#[test]
fn hls_only_is_none() {
    let a = player(
        vec![json!({"mimeType": "video/mp4", "url": "https://x/v"})],
        Some("https://x/live.m3u8"),
    );
    assert_eq!(pick(&a, false, 0), Ok(None));
}

#[test]
fn refusal_carries_reason() {
    let a = Json(
        json!({"playabilityStatus": {"status": "LOGIN_REQUIRED", "reason": "Sign in to confirm you’re not a bot"}}),
    );
    match pick(&a, false, 0) {
        Err(SourceError::Refused(m)) => assert!(m.contains("not a bot"), "{m}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn expiry_from_url_then_lifetime() {
    let a = player(
        vec![audio("audio/mp4", 1000, "https://x/a?id=1&expire=1796810468&z=1")],
        None,
    );
    assert_eq!(pick(&a, false, 5).unwrap().unwrap().0.expires_at, Some(1796810468000));
    let mut a = player(vec![audio("audio/mp4", 1000, "https://x/a")], None);
    a.0["streamingData"]["expiresInSeconds"] = json!("21540");
    assert_eq!(
        pick(&a, false, 0).unwrap().unwrap().0.expires_at,
        Some((21540 - 60) * 1000)
    );
    let a = player(vec![audio("audio/mp4", 1000, "https://x/a")], None);
    assert_eq!(
        pick(&a, false, 7).unwrap().unwrap().0.expires_at,
        Some(7 + 5 * 3600 * 1000)
    );
}

#[test]
fn stream_headers_carry_client_agent() {
    let a = player(vec![audio("audio/mp4", 1000, "https://x/a")], None);
    let (s, _) = pick(&a, false, 0).unwrap().unwrap();
    assert_eq!(
        s.headers,
        vec![("User-Agent".to_string(), PLAYER_CLIENTS[0].user_agent.to_string())]
    );
}

#[test]
fn real_fixture() {
    let a = Json::from_str(&fixture("yt-player-ios-producer.json")).unwrap();
    let (s, len) = pick(&a, false, 0).unwrap().unwrap();
    assert_eq!(s.mime, "audio/mp4");
    assert_eq!(s.bitrate, Some(129));
    assert_eq!(len, Some(3449447));
    assert_eq!(s.expires_at, Some(1797533350000));
    let (low, _) = pick(&a, true, 0).unwrap().unwrap();
    assert_eq!(low.bitrate, Some(48));
}

fn yt(s: &MockServer) -> std::sync::Arc<YouTube> {
    YouTube::new(Http::new("test"), &s.uri(), &s.uri(), std::env::temp_dir())
}

async fn visitor_route(s: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/youtubei/v1/visitor_id"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"responseContext": {"visitorData": "V"}})))
        .mount(s)
        .await;
}

fn refusal(status: &str, reason: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({"playabilityStatus": {"status": status, "reason": reason}}))
}

fn ok_answer(url: &str, len: u64) -> ResponseTemplate {
    let mut f = audio("audio/mp4", 128000, url);
    f["contentLength"] = json!(len.to_string());
    ResponseTemplate::new(200)
        .set_body_json(json!({"playabilityStatus": {"status": "OK"}, "streamingData": {"adaptiveFormats": [f]}}))
}

async fn count(s: &MockServer, p: &str) -> usize {
    s.received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == p)
        .count()
}

#[tokio::test]
async fn bot_check_retries_with_fresh_visitor() {
    let s = mock().await;
    visitor_route(&s).await;
    Mock::given(path("/media"))
        .respond_with(ResponseTemplate::new(206))
        .mount(&s)
        .await;
    Mock::given(path("/youtubei/v1/player"))
        .respond_with(refusal("LOGIN_REQUIRED", "Sign in to confirm you’re not a bot"))
        .up_to_n_times(1)
        .mount(&s)
        .await;
    Mock::given(path("/youtubei/v1/player"))
        .respond_with(ok_answer(&format!("{}/media", s.uri()), 1000))
        .mount(&s)
        .await;
    let stream = yt(&s).resolve_direct("dQw4w9WgXcQ", false).await.unwrap();
    assert!(stream.url.ends_with("/media"));
    assert_eq!(count(&s, "/youtubei/v1/visitor_id").await, 2);
    assert_eq!(count(&s, "/youtubei/v1/player").await, 2);
}

#[tokio::test]
async fn all_clients_refused_is_no_audio() {
    let s = mock().await;
    visitor_route(&s).await;
    Mock::given(path("/youtubei/v1/player"))
        .respond_with(refusal("UNPLAYABLE", "Video unavailable"))
        .mount(&s)
        .await;
    match yt(&s).resolve_direct("dQw4w9WgXcQ", false).await {
        Err(SourceError::NoAudio(m)) => {
            assert!(m.contains("ANDROID_VR") && m.contains("Video unavailable"), "{m}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(count(&s, "/youtubei/v1/player").await, 3);
}

#[tokio::test]
async fn short_serving_client_is_skipped() {
    let s = mock().await;
    visitor_route(&s).await;
    Mock::given(path("/short"))
        .and(header("Range", "bytes=1999-1999"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&s)
        .await;
    Mock::given(path("/whole"))
        .respond_with(ResponseTemplate::new(206))
        .mount(&s)
        .await;
    let uri = s.uri();
    let n = std::sync::atomic::AtomicUsize::new(0);
    Mock::given(path("/youtubei/v1/player"))
        .respond_with(move |_: &Request| {
            let first = n.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0;
            ok_answer(&format!("{uri}/{}", if first { "short" } else { "whole" }), 2000)
        })
        .mount(&s)
        .await;
    let stream = yt(&s).resolve_direct("dQw4w9WgXcQ", false).await.unwrap();
    assert!(stream.url.ends_with("/whole"));
    assert_eq!(count(&s, "/youtubei/v1/player").await, 2);
}

#[tokio::test]
async fn locked_streams_are_unlocked_with_the_saved_player() {
    let s = MockServer::start().await;
    // a saved cut-down player: n reverses, the signature upper-cases
    let dir = tempfile::tempdir().unwrap();
    let players = dir.path().join("yt-player");
    std::fs::create_dir_all(&players).unwrap();
    std::fs::write(
        players.join("abcd1234.js"),
        r#"_result.n = (x) => x.split("").reverse().join(""); _result.sig = (x) => x.toUpperCase();"#,
    )
    .unwrap();
    std::fs::write(players.join("abcd1234.sts"), "20802001").unwrap();
    Mock::given(method("GET"))
        .and(path("/iframe_api"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r"var u='https:\/\/www.youtube.com\/s\/player\/abcd1234\/www-widgetapi.vflset\/www-widgetapi.js';",
        ))
        .mount(&s)
        .await;
    let media = format!("{}/media?n=xyz&id=1", s.uri());
    let cipher = format!("s=abc&sp=sig&url={}", urlencode(&media));
    Mock::given(method("POST"))
        .and(path("/youtubei/v1/player"))
        .and(|r: &Request| {
            let b: Value = serde_json::from_slice(&r.body).unwrap();
            b["context"]["client"]["clientName"] == "TVHTML5"
                && b["playbackContext"]["contentPlaybackContext"]["signatureTimestamp"] == 20802001
        })
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "playabilityStatus": {"status": "OK"},
            "streamingData": {"adaptiveFormats": [
                {"mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "averageBitrate": 128000, "contentLength": "100", "signatureCipher": cipher},
            ]},
        })))
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/media"))
        .and(|r: &Request| r.url.query() == Some("n=zyx&id=1&sig=ABC"))
        .respond_with(ResponseTemplate::new(206))
        .mount(&s)
        .await;
    let yt = YouTube::new(Http::new("test"), &s.uri(), &s.uri(), dir.path());
    let stream = yt.resolve_ciphered("dQw4w9WgXcQ", false).await.unwrap();
    assert_eq!(stream.url, format!("{}/media?n=zyx&id=1&sig=ABC", s.uri()));
    assert_eq!(stream.mime, "audio/mp4");
}

fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}
