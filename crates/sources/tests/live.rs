//! Checks against the real services. Not in CI: `cargo test -p sources --test live -- --ignored`.
use sources::lossless::{MONOCHROME_BASE, Monochrome};
use sources::{
    Catalog, Http, LyricsLookup, RadioLookup, ResolveRequest, SearchType, SourceSettings, Sources, SourcesConfig,
    Streams, fetch_spotify,
};
use tokio::sync::{mpsc, watch};

fn live() -> (Sources, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let cfg = SourcesConfig {
        app_version: "live-test".into(),
        data_dir: dir.path().join("data"),
        cache_dir: dir.path().join("cache"),
    };
    let (_tx, rx) = watch::channel(SourceSettings::default());
    let (better, _) = mpsc::unbounded_channel();
    (Sources::new(cfg, rx, better), dir)
}

async fn first_song(src: &Sources, query: &str) -> sources::Song {
    let found = src.youtube.search(query, SearchType::Songs).await.expect("search");
    found.into_iter().next().expect("a result").song
}

#[tokio::test]
#[ignore]
async fn live_youtube_search_and_play() {
    let (src, _d) = live();
    let song = first_song(&src, "daft punk get lucky").await;
    let stream = src.streams.get(&song, ResolveRequest::default()).await.expect("stream");
    let mut req = reqwest::Client::new().get(&stream.url).header("Range", "bytes=0-65535");
    for (k, v) in &stream.headers {
        req = req.header(k, v);
    }
    let resp = req.send().await.expect("request");
    let code = resp.status().as_u16();
    assert!(code == 200 || code == 206, "stream answered {code}");
    let body = resp.bytes().await.expect("body");
    assert!(!body.is_empty());
}

#[tokio::test]
#[ignore]
async fn live_related() {
    let (src, _d) = live();
    let song = first_song(&src, "daft punk get lucky").await;
    let list = src.youtube.related(&song).await.expect("related");
    assert!(!list.is_empty());
}

#[tokio::test]
#[ignore]
async fn live_artist_page() {
    let (src, _d) = live();
    let artists = src
        .youtube
        .search_pages("daft punk", SearchType::Artists)
        .await
        .expect("artist search");
    let page = src
        .youtube
        .artist(artists.first().expect("an artist"))
        .await
        .expect("artist page");
    assert!(!page.top_songs.is_empty());
}

#[tokio::test]
#[ignore]
async fn live_lyrics_some_source() {
    let (src, _d) = live();
    let song = first_song(&src, "daft punk get lucky").await;
    let lyrics = src.lyrics.get(&song, None).await.expect("lyrics lookup");
    assert!(lyrics.is_some(), "no source had lyrics");
}

#[tokio::test]
#[ignore]
async fn live_radio_search() {
    let (src, _d) = live();
    let list = src.radio.search("bbc", "", "", 5).await.expect("radio search");
    assert!(!list.is_empty());
}

#[tokio::test]
#[ignore]
async fn live_monochrome_or_skip() {
    let (src, _d) = live();
    let song = first_song(&src, "daft punk get lucky").await;
    let mono = Monochrome::new(
        src.http.clone(),
        MONOCHROME_BASE,
        std::sync::Arc::new(|m| println!("{m}")),
    );
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    match mono.find(&song, now).await {
        Some(s) => println!("monochrome: {} kbps {:?}", s.bitrate.unwrap_or(0), s.mime),
        None => println!("monochrome: nothing found or server down, skipped"),
    }
}

#[tokio::test]
#[ignore]
async fn live_spotify_embed() {
    let http = Http::new("live-test");
    // A public editorial playlist.
    let list = fetch_spotify(&http, "37i9dQZF1DXcBWIGoYBM5M")
        .await
        .expect("spotify embed");
    assert!(!list.tracks.is_empty());
}
