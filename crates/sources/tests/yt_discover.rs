mod common;
use common::fixture;
use sources::SearchType;
use sources::youtube::Json;
use sources::youtube::discover::{parse_charts, parse_fresh, parse_home_mixes};

fn json(name: &str) -> Json {
    Json::from_str(&fixture(name)).unwrap()
}

#[test]
fn country_charts_have_the_three_playlists_and_ranked_artists() {
    let c = parse_charts(&json("yt-charts-id.json"));
    let trending = c.trending.unwrap();
    assert_eq!(trending.name, "Trending 20 Indonesia");
    assert!(trending.url.contains("list=OLAK5uy_"));
    assert!(c.daily.unwrap().name.starts_with("Daily Top Music Videos"));
    assert!(c.top100.unwrap().thumbnail_url.is_some());
    assert_eq!(c.artists.len(), 4);
    assert_eq!(c.artists[0].kind, SearchType::Artists);
    assert!(c.artists[0].url.contains("/channel/UC"));
    assert!(c.artists[0].by.ends_with("subscribers"));
}

#[test]
fn global_chart_has_no_trending_list() {
    let c = parse_charts(&json("yt-charts-global.json"));
    assert!(c.trending.is_none());
    assert!(c.daily.unwrap().name.ends_with("Global"));
    assert!(c.top100.is_some());
}

#[test]
fn new_releases_give_albums_with_their_kind_and_videos() {
    let f = parse_fresh(&json("yt-new-releases.json"));
    assert!(!f.albums.is_empty());
    assert!(f.albums.iter().all(|a| a.url.contains("list=OLAK5uy_")));
    assert!(f.albums.iter().any(|a| a.by.starts_with("Single · ")));
    assert!(!f.videos.is_empty());
    assert!(f.videos.iter().all(|v| v.song.id.0.len() == 11));
}

#[test]
fn signed_out_home_gives_song_mixes_and_the_themed_shelf() {
    let h = parse_home_mixes(&json("yt-home-signed-out.json"));
    assert_eq!(h.songs.len(), 5);
    assert!(h.songs.iter().all(|s| !s.artist.contains('•') && !s.title.is_empty()));
    let (title, lists) = h.themed.unwrap();
    assert!(!title.is_empty() && title != "Song mixes");
    assert!(
        lists
            .iter()
            .all(|l| l.kind == SearchType::Playlists && l.url.contains("list="))
    );
}
