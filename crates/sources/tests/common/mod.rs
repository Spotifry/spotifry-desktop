#![allow(dead_code)]
use model::{Song, SongId};
use wiremock::matchers::path;
use wiremock::{Mock, MockServer, ResponseTemplate};

pub async fn mock() -> MockServer {
    MockServer::start().await
}

/// Answers GET `at` with `body`.
pub async fn serve(s: &MockServer, at: &str, body: impl Into<Vec<u8>>) {
    Mock::given(path(at))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body.into()))
        .mount(s)
        .await;
}

pub fn fixture(name: &str) -> String {
    let p = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("fixture {p}: {e}"))
}

pub fn song(id: &str, title: &str, artist: &str, sec: u32) -> Song {
    Song {
        id: SongId(id.into()),
        title: title.into(),
        artist: artist.into(),
        duration_sec: sec,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}
