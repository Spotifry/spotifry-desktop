use model::AddOn;
use sources::Http;
use sources::lossless::*;
use std::collections::HashSet;
use wiremock::matchers::{header_exists, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn taken(keys: &[&str]) -> HashSet<String> {
    keys.iter().map(|k| k.to_string()).collect()
}

#[test]
fn base_is_the_same_whatever_the_pasted_form() {
    for l in [
        " https://a.example/x/manifest.json ",
        "https://a.example/x/",
        "https://a.example/x",
        "https://a.example/x/manifest.json/",
    ] {
        assert_eq!(add_on_base(l).as_deref(), Some("https://a.example/x"), "{l}");
    }
}

#[test]
fn plain_http_only_at_home() {
    for l in [
        "http://192.168.1.20:8080",
        "http://localhost:9000",
        "http://10.0.0.2",
        "http://172.20.1.1",
        "http://box.local",
    ] {
        assert!(add_on_base(l).is_some(), "{l}");
    }
    for l in ["http://172.32.1.1", "http://music.example.com", "ftp://x", "not a link"] {
        assert!(add_on_base(l).is_none(), "{l}");
    }
}

#[test]
fn links_an_add_on_hands_back() {
    assert!(is_safe_add_on_link(Some("https"), Some("cdn.example"), false));
    assert!(!is_safe_add_on_link(Some("http"), Some("cdn.example"), false));
    assert!(!is_safe_add_on_link(Some("https"), Some("192.168.1.1"), false));
    assert!(is_safe_add_on_link(Some("http"), Some("192.168.1.1"), true));
    assert!(!is_safe_add_on_link(Some("ftp"), Some("x"), true));
}

#[test]
fn key_is_safe_and_unique() {
    assert_eq!(add_on_key("com.Hi-Fi.Box!", &taken(&[])), "com-hi-fi-box");
    assert_eq!(add_on_key("box", &taken(&["box"])), "box-2");
    assert_eq!(add_on_key("box", &taken(&["box", "box-2"])), "box-3");
    let long = add_on_key(&"a".repeat(60), &taken(&[]));
    assert!(long.len() <= 24);
    assert!(add_on_key(&"a".repeat(60), &taken(&[&long])).len() <= 24);
    let odd = add_on_key("ÄÖ  ??", &taken(&[]));
    assert!(
        !odd.is_empty()
            && odd
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    );
}

async fn serve(body: &str, code: u16) -> MockServer {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/manifest.json"))
        .and(header_exists("user-agent"))
        .respond_with(ResponseTemplate::new(code).set_body_string(body))
        .mount(&s)
        .await;
    s
}

#[tokio::test]
async fn reads_a_manifest() {
    let http = Http::new("1.0");
    let s = serve(
        r#"{"id":"hifi.box","name":"Hi-Fi Box","version":"1.2","resources":["search","stream"]}"#,
        200,
    )
    .await;
    let a = read_add_on(&http, &format!("{}/manifest.json", s.uri()), &taken(&[]))
        .await
        .unwrap();
    assert_eq!(
        a,
        AddOn {
            key: "hifi-box".into(),
            base: s.uri(),
            name: "Hi-Fi Box".into(),
            version: "1.2".into(),
            on: true,
            wifi_only: false
        }
    );
    let ua = s.received_requests().await.unwrap()[0]
        .headers
        .get("user-agent")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(ua.starts_with("Spotifry/1.0"), "{ua}");
    let o = serve(
        r#"{"id":"lab","name":"Lab","resources":[{"name":"search"},{"name":"stream"},{"name":"lyrics"}]}"#,
        200,
    )
    .await;
    assert_eq!(
        read_add_on(&http, &o.uri(), &taken(&["lab"])).await.unwrap().key,
        "lab-2"
    );
}

#[tokio::test]
async fn name_falls_back_to_the_id() {
    let s = serve(r#"{"id":"plain","resources":["search","stream"]}"#, 200).await;
    assert_eq!(
        read_add_on(&Http::new("1"), &s.uri(), &taken(&[])).await.unwrap().name,
        "plain"
    );
}

#[tokio::test]
async fn refuses_with_the_right_words() {
    let http = Http::new("1.0");
    let why = |body: &'static str, code: u16| {
        let http = http.clone();
        async move {
            let s = serve(body, code).await;
            read_add_on(&http, &s.uri(), &taken(&[])).await.unwrap_err()
        }
    };
    assert_eq!(
        why("<html><body>Log in to the Wi-Fi</body></html>", 200).await,
        AddOnProblem::NotAnAddOn
    );
    assert_eq!(
        why(r#"{"id":"x","name":"X","resources":["search"]}"#, 200).await,
        AddOnProblem::Missing
    );
    assert_eq!(why("", 404).await, AddOnProblem::NotAnAddOn);
    assert_eq!(
        read_add_on(&http, "https://127.0.0.1:1", &taken(&[]))
            .await
            .unwrap_err(),
        AddOnProblem::Unreachable
    );
    assert_eq!(
        read_add_on(&http, "http://music.example.com/addon", &taken(&[]))
            .await
            .unwrap_err(),
        AddOnProblem::NotSafe
    );
    assert_eq!(
        read_add_on(&http, "not a link", &taken(&[])).await.unwrap_err(),
        AddOnProblem::NotAnAddOn
    );
    assert_eq!(AddOnProblem::NotSafe.text(), "Use an https link");
    assert_eq!(AddOnProblem::Unreachable.hint(), "");
}

fn one(key: &str, base: &str) -> AddOn {
    AddOn {
        key: key.into(),
        base: base.into(),
        name: "Box".into(),
        version: "2".into(),
        on: false,
        wifi_only: true,
    }
}

fn add_ons_json(list: &[AddOn]) -> String {
    serde_json::Value::Array(list.iter().map(add_on_json).collect()).to_string()
}

#[test]
fn add_ons_json_round_trip() {
    let list = vec![one("box", "https://a.example/x"), one("home", "http://192.168.1.2:80")];
    let json = add_ons_json(&list);
    assert!(json.contains(r#""wifiOnly":true"#) && json.contains(r#""on":false"#));
    assert_eq!(parse_add_ons(&json), list);
}

#[test]
fn bad_saved_entries_are_dropped() {
    let json = add_ons_json(&[
        one("../x", "https://a.example"),
        one("ok", "http://evil.example"),
        one("fine", "https://a.example"),
    ]);
    let got = parse_add_ons(&json);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].key, "fine");
    assert!(parse_add_ons("garbage").is_empty());
}
