mod common;
use common::mock;
use sources::updates::Releases;
use sources::{Http, SourceError};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, ResponseTemplate};

fn releases(base: &str) -> Releases {
    Releases::new(Http::new("2.0.0"), format!("{base}/releases?per_page=30"))
}

#[tokio::test]
async fn fetch_sends_headers() {
    let s = mock().await;
    let body = r#"[{"tag_name":"v2.0.1"}]"#;
    Mock::given(method("GET"))
        .and(path("/releases"))
        .and(header("Accept", "application/vnd.github+json"))
        .and(header("User-Agent", Http::new("2.0.0").app_agent().as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .expect(1)
        .mount(&s)
        .await;
    assert_eq!(releases(&s.uri()).fetch().await.unwrap(), body);
}

#[tokio::test]
async fn fetch_caps_body() {
    let s = mock().await;
    common::serve(&s, "/releases", "x".repeat(2 * 1024 * 1024 + 1)).await;
    assert!(matches!(releases(&s.uri()).fetch().await, Err(SourceError::Parse(_))));
}

#[tokio::test]
async fn fetch_error_is_refused() {
    for (code, refused) in [(403, true), (503, false)] {
        let s = mock().await;
        Mock::given(path("/releases"))
            .respond_with(ResponseTemplate::new(code))
            .mount(&s)
            .await;
        let r = releases(&s.uri()).fetch().await;
        if refused {
            assert!(matches!(r, Err(SourceError::Refused(_))), "{r:?}");
        } else {
            assert!(matches!(r, Err(SourceError::Network(_))), "{r:?}");
        }
    }
}
