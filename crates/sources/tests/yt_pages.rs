mod common;
use common::{fixture, mock};
use serde_json::{Value, json};
use sources::youtube::YouTube;
use sources::{Http, PageLink, SearchType, SourceError};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const BLONDE: &str = "https://www.youtube.com/playlist?list=OLAK5uy_kR5nATUuJR0fuXd5XabH2VFwT63oVlaMM";
const LIST: &str = "https://www.youtube.com/playlist?list=PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI";

fn link(kind: SearchType, url: &str, name: &str) -> PageLink {
    PageLink {
        kind,
        url: url.into(),
        name: name.into(),
        by: String::new(),
        thumbnail_url: None,
        songs: None,
        year: None,
    }
}

fn yt(s: &MockServer) -> std::sync::Arc<YouTube> {
    YouTube::new(Http::new("test"), &s.uri(), &s.uri(), std::env::temp_dir())
}

async fn first(s: &MockServer, body: String) {
    Mock::given(method("POST"))
        .and(path("/youtubei/v1/browse"))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .mount(s)
        .await;
}

async fn continuation(s: &MockServer, body: String) {
    Mock::given(method("POST"))
        .and(path("/youtubei/v1/browse"))
        .and(|r: &Request| r.url.query().is_some_and(|q| q.contains("ctoken=")))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .with_priority(1)
        .mount(s)
        .await;
}

async fn browse_calls(s: &MockServer) -> usize {
    s.received_requests().await.unwrap().len()
}

#[tokio::test]
async fn album_page() {
    let s = mock().await;
    first(&s, fixture("yt-browse-album-blonde.json")).await;
    // The answer carries no header for an album, so the search row's details stand in.
    let mut l = link(SearchType::Albums, BLONDE, "Blonde");
    (l.by, l.year) = ("Frank Ocean".into(), Some(2016));
    let c = yt(&s).page(&l).await.unwrap();
    assert_eq!(
        (c.name.as_str(), c.by.as_str(), c.kind.as_str()),
        ("Blonde", "Frank Ocean", "Album")
    );
    assert_eq!(c.year, Some(2016));
    assert_eq!(c.songs.len(), 17);
    assert!(c.songs.iter().all(|t| t.album.as_deref() == Some("Blonde")));
    assert!(c.thumbnail_url.is_none());
    let body: Value = serde_json::from_slice(&s.received_requests().await.unwrap()[0].body).unwrap();
    assert_eq!(body["browseId"], "VLOLAK5uy_kR5nATUuJR0fuXd5XabH2VFwT63oVlaMM");
}

#[tokio::test]
async fn playlist_page_follows_continuations() {
    let s = mock().await;
    first(&s, fixture("yt-browse-playlist-first.json")).await;
    continuation(&s, fixture("yt-browse-playlist-continuation.json")).await;
    let c = yt(&s).page(&link(SearchType::Playlists, LIST, "")).await.unwrap();
    assert_eq!(c.name, "Popular Music Videos");
    assert_eq!(
        (c.by.as_str(), c.kind.as_str(), c.year),
        ("Music", "Playlist", Some(2026))
    );
    assert!(c.thumbnail_url.as_deref().unwrap().ends_with("=s1200"));
    assert_eq!(c.songs.len(), 40);
    let ids: Vec<_> = c.songs.iter().map(|t| t.song.id.0.as_str()).collect();
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 40);
    assert_eq!(ids[0], "fOT0BUpITw8");
    assert_eq!(browse_calls(&s).await, 2);
    let reqs = s.received_requests().await.unwrap();
    assert!(reqs[1].url.query().unwrap().contains("ctoken="));
    assert!(c.songs[0].is_video);
}

/// A continuation answer with one short song and a token for the next page.
fn endless() -> String {
    json!({"onResponseReceivedActions": [{"appendContinuationItemsAction": {"continuationItems": [
        {"musicResponsiveListItemRenderer": {
            "playlistItemData": {"videoId": "aaaaaaaaaaa"},
            "fixedColumns": [{"musicResponsiveListItemFixedColumnRenderer": {"text": {"runs": [{"text": "3:00"}]}}}],
            "flexColumns": [{"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "T"}]}}}]}},
        {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "more%3D"}}}}
    ]}}]})
    .to_string()
}

#[tokio::test]
async fn playlist_stops_at_ten_pages() {
    let s = mock().await;
    first(&s, fixture("yt-browse-playlist-first.json")).await;
    continuation(&s, endless()).await;
    let (title, tracks, _, more) = yt(&s).playlist_all("PLx", 10, usize::MAX).await.unwrap();
    assert_eq!(browse_calls(&s).await, 10);
    assert_eq!(title, "Popular Music Videos");
    assert!(more);
    assert_eq!(tracks.len(), 20 + 9);
    let reqs = s.received_requests().await.unwrap();
    assert!(reqs[9].url.query().unwrap().contains("ctoken=more%3D"));
}

#[tokio::test]
async fn playlist_limit_cuts_and_reports_more() {
    let s = mock().await;
    first(&s, fixture("yt-browse-playlist-first.json")).await;
    let (_, tracks, dropped, more) = yt(&s).playlist_all("PLx", 10, 5).await.unwrap();
    assert_eq!((tracks.len(), dropped, more), (5, 0, true));
    assert_eq!(browse_calls(&s).await, 1);
}

#[tokio::test]
async fn playable_songs_reads_one_page() {
    let s = mock().await;
    first(&s, fixture("yt-browse-playlist-first.json")).await;
    continuation(&s, fixture("yt-browse-playlist-continuation.json")).await;
    let n = yt(&s)
        .playable_songs(&link(SearchType::Playlists, LIST, ""))
        .await
        .unwrap();
    assert_eq!(browse_calls(&s).await, 1);
    // 20 rows, minus those over 20 minutes or without a clock.
    let json: Value = serde_json::from_str(&fixture("yt-browse-playlist-first.json")).unwrap();
    let kept = json.to_string().matches("\"playlistItemData\"").count();
    assert!(n > 0 && n <= kept);
    let (_, tracks, dropped, _) = yt(&s).playlist_all("x", 1, usize::MAX).await.unwrap();
    assert_eq!((tracks.len(), tracks.len() + dropped), (n, kept));
}

#[tokio::test]
async fn link_name_wins_over_page_title() {
    let s = mock().await;
    first(&s, fixture("yt-browse-playlist-first.json")).await;
    let mut l = link(SearchType::Playlists, LIST, "X");
    (l.by, l.thumbnail_url) = ("Me".into(), Some("https://example.com/c.jpg".into()));
    let c = yt(&s).page(&l).await.unwrap();
    assert_eq!((c.name.as_str(), c.by.as_str()), ("X", "Me"));
    assert_eq!(c.thumbnail_url.as_deref(), Some("https://example.com/c.jpg"));
}

#[tokio::test]
async fn a_channel_link_is_not_a_page() {
    let s = mock().await;
    let l = link(SearchType::Artists, "https://www.youtube.com/channel/UCabc", "A");
    assert_eq!(yt(&s).page(&l).await.unwrap_err(), SourceError::NotFound);
    assert_eq!(browse_calls(&s).await, 0);
}
