mod common;
use common::{fixture, mock};
use serde_json::{Value, json};
use sources::youtube::YouTube;
use sources::{Http, PageLink, SearchType, SourceError};
use wiremock::matchers::{body_partial_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const CHANNEL: &str = "https://www.youtube.com/channel/UCETYiBLjt2v-pcKSgf8pe6g";

fn link() -> PageLink {
    PageLink {
        kind: SearchType::Artists,
        url: CHANNEL.into(),
        name: "Frank Ocean".into(),
        by: String::new(),
        thumbnail_url: None,
        songs: None,
        year: None,
    }
}

async fn serve(s: &MockServer, artist: String, songs: Option<String>) {
    let post = || Mock::given(method("POST")).and(path("/youtubei/v1/browse"));
    post()
        .and(body_partial_json(json!({"browseId": "UCETYiBLjt2v-pcKSgf8pe6g"})))
        .respond_with(ResponseTemplate::new(200).set_body_string(artist))
        .mount(s)
        .await;
    let answer = match songs {
        Some(b) => ResponseTemplate::new(200).set_body_string(b),
        None => ResponseTemplate::new(500),
    };
    post()
        .and(body_partial_json(
            json!({"browseId": "VLOLAK5uy_mBP6woQO9oz5TWvPKcTbOJwDzz8Vk0bX4"}),
        ))
        .respond_with(answer)
        .mount(s)
        .await;
}

fn yt(s: &MockServer) -> std::sync::Arc<YouTube> {
    YouTube::new(Http::new("test"), &s.uri(), &s.uri(), std::env::temp_dir())
}

#[tokio::test]
async fn artist_page_has_every_shelf() {
    let s = mock().await;
    serve(&s, fixture("yt-browse-artist-frank-ocean.json"), None).await;
    let p = yt(&s).artist(&link()).await.unwrap();
    assert!(p.photo_url.is_some());
    assert!(!p.top_songs.is_empty());
    assert!(p.top_songs.iter().all(|t| t.album.is_some()));
    assert!(!p.albums.is_empty() && p.albums.iter().all(|a| a.year.is_some()));
    assert!(!p.singles.is_empty());
    assert!(!p.videos.is_empty());
    assert!(
        p.videos
            .iter()
            .all(|v| v.views.as_deref().is_some_and(|v| v.ends_with("views")))
    );
    assert!(!p.fans_also_like.is_empty());
    assert!(
        p.fans_also_like
            .iter()
            .all(|a| a.kind == SearchType::Artists && a.url.starts_with("https://www.youtube.com/channel/UC"))
    );
}

#[tokio::test]
async fn songs_total_from_all_songs_list() {
    let s = mock().await;
    serve(
        &s,
        fixture("yt-browse-artist-frank-ocean.json"),
        Some(fixture("yt-browse-artist-songs.json")),
    )
    .await;
    let p = yt(&s).artist(&link()).await.unwrap();
    assert_eq!(p.songs_total, Some(48));
    assert!(p.all_songs.is_some_and(|l| l.url.contains("list=OLAK5uy_")));
}

#[tokio::test]
async fn missing_shelves_are_empty_not_errors() {
    let s = mock().await;
    let mut root: Value = serde_json::from_str(&fixture("yt-browse-artist-frank-ocean.json")).unwrap();
    let sections = root
        .pointer_mut(
            "/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents",
        )
        .unwrap()
        .as_array_mut()
        .unwrap();
    sections.retain(|c| !c.to_string().contains("\"label\":\"Videos\""));
    serve(&s, root.to_string(), None).await;
    let p = yt(&s).artist(&link()).await.unwrap();
    assert!(p.videos.is_empty());
    assert!(!p.albums.is_empty());
    assert_eq!(p.songs_total, None);
}

#[tokio::test]
async fn a_playlist_link_is_not_an_artist() {
    let s = mock().await;
    let mut l = link();
    l.url = "https://www.youtube.com/playlist?list=PLx".into();
    assert_eq!(yt(&s).artist(&l).await.unwrap_err(), SourceError::NotFound);
}
