mod common;
use common::{mock, serve};
use sources::{Http, SearchType, SourceError};

#[tokio::test]
async fn body_over_cap_is_refused() {
    let s = mock().await;
    serve(&s, "/big", "x".repeat(2_000_001)).await;
    let r = reqwest::get(format!("{}/big", s.uri())).await.unwrap();
    assert!(matches!(
        Http::text_capped(r, 2_000_000).await,
        Err(SourceError::Parse(_))
    ));
}

#[tokio::test]
async fn body_at_cap_is_read() {
    let s = mock().await;
    serve(&s, "/ok", "x".repeat(2_000_000)).await;
    let r = reqwest::get(format!("{}/ok", s.uri())).await.unwrap();
    assert_eq!(Http::text_capped(r, 2_000_000).await.unwrap().len(), 2_000_000);
}

#[test]
fn app_agent_names_the_app() {
    assert_eq!(
        Http::new("2.0.0").app_agent(),
        "Spotifry/2.0.0 (+https://github.com/Spotifry/spotifry-desktop)"
    );
}

#[test]
fn search_type_words() {
    assert_eq!(SearchType::Videos.label(), "Music videos");
    assert_eq!(SearchType::Albums.word(), "albums");
}

#[test]
fn statuses_map_to_errors() {
    use sources::http::status_error;
    assert_eq!(status_error(429, "x"), SourceError::Refused("HTTP 429".into()));
    assert_eq!(status_error(503, "x"), SourceError::Network("HTTP 503".into()));
}
