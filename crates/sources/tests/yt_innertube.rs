mod common;
use common::mock;
use serde_json::json;
use sources::youtube::{InnerTube, Json, PLAYER_CLIENTS};
use sources::{Http, SourceError};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, ResponseTemplate};

fn tube(uri: &str) -> InnerTube {
    InnerTube::new(Http::new("test"), uri, uri)
}

#[tokio::test]
async fn context_carries_client_and_extras() {
    let s = mock().await;
    Mock::given(method("POST"))
        .and(path("/youtubei/v1/player"))
        .and(header("User-Agent", PLAYER_CLIENTS[2].user_agent))
        .and(header("X-YouTube-Client-Name", "28"))
        .and(header("X-YouTube-Client-Version", "1.65.10"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&s)
        .await;
    tube(&s.uri())
        .post("player", &PLAYER_CLIENTS[2], json!({"videoId":"x"}))
        .await
        .unwrap();
    let reqs = s.received_requests().await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&reqs[0].body).unwrap();
    assert_eq!(body["videoId"], "x");
    assert_eq!(
        body["context"]["client"],
        json!({"clientName":"ANDROID_VR","clientVersion":"1.65.10","hl":"en","gl":"US",
               "deviceMake":"Oculus","deviceModel":"Quest 3","androidSdkVersion":32,
               "osName":"Android","osVersion":"12L"})
    );
}

#[tokio::test]
async fn visitor_id_is_sent_back() {
    let s = mock().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"responseContext":{"visitorData":"VID1"}})))
        .mount(&s)
        .await;
    let t = tube(&s.uri());
    t.post("player", &PLAYER_CLIENTS[0], json!({})).await.unwrap();
    t.post("player", &PLAYER_CLIENTS[0], json!({})).await.unwrap();
    let reqs = s.received_requests().await.unwrap();
    assert!(reqs[0].headers.get("X-Goog-Visitor-Id").is_none());
    assert_eq!(reqs[1].headers.get("X-Goog-Visitor-Id").unwrap(), "VID1");
    let body: serde_json::Value = serde_json::from_slice(&reqs[1].body).unwrap();
    assert_eq!(body["context"]["client"]["visitorData"], "VID1");
    t.reset_visitor();
    assert!(t.visitor().is_none());
}

#[tokio::test]
async fn error_status_is_network_error() {
    let s = mock().await;
    Mock::given(path("/youtubei/v1/a"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&s)
        .await;
    Mock::given(path("/youtubei/v1/b"))
        .respond_with(ResponseTemplate::new(429))
        .mount(&s)
        .await;
    let t = tube(&s.uri());
    let c = &PLAYER_CLIENTS[0];
    assert!(matches!(t.post("a", c, json!({})).await, Err(SourceError::Network(_))));
    assert!(matches!(t.post("b", c, json!({})).await, Err(SourceError::Refused(_))));
}

#[test]
fn json_walker_is_null_safe() {
    let j =
        Json::from_str(r#"{"a":[{"b":"c"}],"t":{"runs":[{"text":"x"},{"text":"y"}]},"n":{"d":{"simpleText":"s"}}}"#)
            .unwrap();
    assert_eq!(j.get("a").at(0).get("b").str(), Some("c"));
    assert_eq!(j.get("x").at(3).get("y").str(), None);
    assert_eq!(j.get("t").text().as_deref(), Some("xy"));
    assert_eq!(j.find_key("simpleText").str(), Some("s"));
    assert!(!j.find_key("nope").exists());
}
