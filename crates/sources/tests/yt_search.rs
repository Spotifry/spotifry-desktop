mod common;
use common::fixture;
use serde_json::json;
use sources::SearchType;
use sources::youtube::Json;
use sources::youtube::links::*;
use sources::youtube::parse::*;

fn fixture_json(name: &str) -> Json {
    Json::from_str(&fixture(name)).unwrap()
}

/// A search answer with one song row per (id, duration text).
fn rows(items: &[(&str, &str)]) -> Json {
    let rows: Vec<_> = items
        .iter()
        .map(|(id, clock)| {
            json!({"musicResponsiveListItemRenderer": {
                "playlistItemData": {"videoId": id},
                "flexColumns": [
                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "T"}]}}},
                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "A"}, {"text": " • "}, {"text": clock}]}}}
                ]}})
        })
        .collect();
    Json(
        json!({"contents": {"tabbedSearchResultsRenderer": {"tabs": [{"tabRenderer": {"content": {"sectionListRenderer":
        {"contents": [{"musicShelfRenderer": {"contents": rows}}]}}}}]}}}),
    )
}

#[test]
fn song_rows() {
    let t = parse_search_tracks(&fixture_json("yt-search-songs-get-lucky.json"));
    assert_eq!(t[0].song.id.0, "4D7u5KF7SP8");
    assert_eq!(t[0].song.artist, "Daft Punk, Pharrell Williams & Nile Rodgers");
    assert_eq!(t[0].song.duration_sec, 370);
    assert!(t[0].song.thumbnail_url.as_deref().unwrap().starts_with("https://"));
    assert!(t[0].album.is_some());
    assert!(!t[0].is_video);
}

#[test]
fn long_and_live_are_dropped() {
    let t = parse_search_tracks(&rows(&[
        ("aaaaaaaaaaa", "0:00"),
        ("bbbbbbbbbbb", "20:00"),
        ("ccccccccccc", "20:01"),
        ("ddddddddddd", "LIVE"),
    ]));
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].song.id.0, "bbbbbbbbbbb");
    assert_eq!(t[0].song.duration_sec, 1200);
    assert_eq!(
        t[0].song.thumbnail_url.as_deref(),
        Some("https://i.ytimg.com/vi/bbbbbbbbbbb/mqdefault.jpg")
    );
}

#[test]
fn clocks() {
    assert_eq!(parse_clock("6:10"), 370);
    assert_eq!(parse_clock("1:02:03"), 3723);
    assert_eq!(parse_clock("12M views"), 0);
}

#[test]
fn video_rows_are_videos() {
    let t = parse_search_tracks(&fixture_json("yt-search-videos-frank-ocean.json"));
    assert!(!t.is_empty());
    assert!(t.iter().all(|t| t.is_video));
}

#[test]
fn album_links_keep_playlist_url() {
    let l = parse_search_pages(&fixture_json("yt-search-albums-frank-ocean.json"), SearchType::Albums);
    assert_eq!(l[0].kind, SearchType::Albums);
    assert_eq!(l[0].name, "Blonde");
    assert_eq!(l[0].by, "Frank Ocean");
    assert_eq!(l[0].year, Some(2016));
    assert!(l[0].url.starts_with("https://www.youtube.com/playlist?list=OLAK5uy_"));
}

#[test]
fn artist_links_lose_topic() {
    let l = parse_search_pages(&fixture_json("yt-search-artists-frank-ocean.json"), SearchType::Artists);
    assert!(l[0].url.starts_with("https://www.youtube.com/channel/UC"));
    assert_eq!(l[0].name, "Frank Ocean");
    assert_eq!(l[0].by, "");
}

#[test]
fn playlist_links_count_songs() {
    // The recorded community playlists only show views; a "N songs" row is built by hand.
    let l = parse_search_pages(
        &fixture_json("yt-search-playlists-chill-hits.json"),
        SearchType::Playlists,
    );
    assert_eq!(l[0].by, "Redlist - Music Tops");
    assert!(l[0].url.starts_with("https://www.youtube.com/playlist?list=PL"));
    assert_eq!(l[0].songs, None);
    let row = json!({"musicResponsiveListItemRenderer": {
    "navigationEndpoint": {"browseEndpoint": {"browseId": "VLPLabc"}},
    "flexColumns": [
        {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Mix"}]}}},
        {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Playlist"}, {"text": " • "}, {"text": "YouTube Music"}, {"text": " • "}, {"text": "42 songs"}]}}}
    ]}});
    let root = Json(
        json!({"contents": {"tabbedSearchResultsRenderer": {"tabs": [{"tabRenderer": {"content": {"sectionListRenderer":
        {"contents": [{"musicShelfRenderer": {"contents": [row]}}]}}}}]}}}),
    );
    let l = parse_search_pages(&root, SearchType::Playlists);
    assert_eq!(
        (l[0].songs, l[0].by.as_str(), l[0].url.as_str()),
        (Some(42), "YouTube Music", "https://www.youtube.com/playlist?list=PLabc")
    );
}

#[test]
fn suggestions() {
    let s = parse_suggestions(&fixture("suggest-bon-jo.json"));
    assert_eq!(
        s.words,
        [
            "bon jovi",
            "bon jovi always",
            "bon jovi bed of roses",
            "bon jovi it's my life",
            "bon jovi livin on a prayer",
            "bon jovi full album"
        ]
    );
    let a = s.artist.as_ref().unwrap();
    assert_eq!(a.name, "Bon Jovi");
    assert_eq!(a.kind, SearchType::Artists);
    assert_eq!(a.url, "https://www.youtube.com/channel/UCCL-yoaPLR-7bxZM1xlcQcQ");
    assert_eq!(s.artist_line, "52.9M monthly audience");
    let titles: Vec<_> = s.songs.iter().map(|x| x.title.as_str()).collect();
    assert_eq!(titles, ["Always", "Bed Of Roses", "It's My Life", "Livin' On A Prayer"]);
    assert!(s.songs.iter().all(|x| x.artist == "Bon Jovi" && x.id.0.len() == 11));
    assert_eq!(s.plays[&s.songs[0].id.0], "1.5B plays");
    assert!(parse_suggestions("{}").is_empty());
    assert!(parse_suggestions("not json").is_empty());
}

#[test]
fn album_kind_splits() {
    assert_eq!(
        album_kind("Single – Moon River"),
        ("Single".into(), "Moon River".into())
    );
    assert_eq!(album_kind("Blonde"), ("Album".into(), "Blonde".into()));
}

#[test]
fn art_sizes() {
    assert_eq!(
        art_at("https://i.ytimg.com/vi/abc/hqdefault.jpg", true),
        "https://i.ytimg.com/vi/abc/hq720.jpg"
    );
    assert_eq!(
        art_at("https://lh3.googleusercontent.com/x=w60-h60-l90", false),
        "https://lh3.googleusercontent.com/x=w160-h160-l90"
    );
}

#[test]
fn ids_and_urls() {
    assert!(is_youtube_id("4D7u5KF7SP8") && !is_youtube_id("local:abc") && !is_youtube_id("short"));
    assert_eq!(browse_to_url("UCabc"), "https://www.youtube.com/channel/UCabc");
    assert_eq!(browse_to_url("VLPLx"), "https://www.youtube.com/playlist?list=PLx");
    assert_eq!(
        url_to_browse("https://www.youtube.com/channel/UCabc").as_deref(),
        Some("UCabc")
    );
    assert_eq!(
        url_to_browse("https://www.youtube.com/playlist?list=PLx").as_deref(),
        Some("VLPLx")
    );
}

#[tokio::test]
async fn search_sends_the_filter_and_suggestions_swallow_errors() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, ResponseTemplate};
    let s = common::mock().await;
    Mock::given(method("POST"))
        .and(path("/youtubei/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_string(fixture("yt-search-songs-get-lucky.json")))
        .mount(&s)
        .await;
    Mock::given(path("/youtubei/v1/music/get_search_suggestions"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&s)
        .await;
    let yt = sources::youtube::YouTube::new(sources::Http::new("test"), &s.uri(), &s.uri(), std::env::temp_dir());
    let t = yt.search("get lucky", SearchType::Songs).await.unwrap();
    assert_eq!(t[0].song.id.0, "4D7u5KF7SP8");
    let body: serde_json::Value = serde_json::from_slice(&s.received_requests().await.unwrap()[0].body).unwrap();
    assert_eq!(body["query"], "get lucky");
    assert_eq!(body["params"], "EgWKAQIIAWoKEAkQBRAKEAMQBA==");
    assert!(yt.suggestions("bon").await.is_empty());
}
