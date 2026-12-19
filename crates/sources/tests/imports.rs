mod common;
use common::{fixture, mock, song};
use serde_json::{Value, json};
use sources::imports::spotify::fetch_spotify_at;
use sources::youtube::{MIX_LIMIT, YouTube, youtube_playlist_url};
use sources::{
    FakeSources, Http, SourceError, SpotifyTrack, Track, fetch_spotify, match_track, parse_spotify_embed,
    parse_spotify_page, pick_match, spotify_playlist_id,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

// ---------- Spotify ----------

fn st(title: &str, artist: &str, sec: u32) -> SpotifyTrack {
    SpotifyTrack {
        title: title.into(),
        artist: artist.into(),
        duration_sec: sec,
    }
}

fn tr(id: &str, title: &str, artist: &str, sec: u32) -> Track {
    Track {
        song: song(id, title, artist, sec),
        album: None,
        is_video: false,
    }
}

fn id_of(t: &SpotifyTrack, r: &[Track]) -> Option<String> {
    pick_match(t, r).map(|s| s.id.0)
}

#[test]
fn reads_playlist_id_from_share_link() {
    let id = Some("2wauuVc0v7DBWGylJ6nFFr".to_string());
    assert_eq!(
        spotify_playlist_id("https://open.spotify.com/playlist/2wauuVc0v7DBWGylJ6nFFr?si=abc&pi=x"),
        id
    );
    assert_eq!(
        spotify_playlist_id("https://open.spotify.com/intl-id/playlist/2wauuVc0v7DBWGylJ6nFFr"),
        id
    );
    assert_eq!(spotify_playlist_id("https://youtube.com/watch?v=1"), None);
}

#[test]
fn picks_same_title_over_same_length() {
    let t = st("Into The Night", "YOASOBI", 259);
    let r = [
        tr("jp", "夜に駆ける", "YOASOBI", 262),
        tr("en", "Into The Night", "YOASOBI", 260),
        tr("long", "Into The Night (Extended)", "YOASOBI", 400),
    ];
    assert_eq!(id_of(&t, &r).as_deref(), Some("en"));
}

#[test]
fn unknown_length_still_matches() {
    assert_eq!(
        id_of(&st("A", "B", 0), &[tr("x", "A", "YOASOBI", 260)]).as_deref(),
        Some("x")
    );
}

#[test]
fn no_match_when_length_is_off() {
    assert_eq!(id_of(&st("A", "B", 200), &[tr("x", "A", "YOASOBI", 260)]), None);
}

#[test]
fn karaoke_and_other_artists_lose() {
    let t = st("Shot Me Down", "David Guetta, Skylar Grey", 191);
    let r = [
        tr("k", "Shot Me Down (Karaoke Version)", "Karaoke Crew", 191),
        tr("h", "Shot Me Down", "Hip Hop Nation", 190),
        tr("d", "Shot Me Down (feat. Skylar Grey)", "David Guetta", 192),
    ];
    assert_eq!(id_of(&t, &r).as_deref(), Some("d"));
    // asked for by name, a karaoke copy stays
    let k = st("Shot Me Down (Karaoke)", "Karaoke Crew", 191);
    assert_eq!(id_of(&k, &r[..1]).as_deref(), Some("k"));
}

#[test]
fn artist_alone_beats_title_alone_then_search_order() {
    let t = st("Song", "Band", 100);
    let r = [tr("t", "Song", "Other", 100), tr("a", "Different", "Band", 100)];
    assert_eq!(id_of(&t, &r).as_deref(), Some("a"));
    let r = [tr("x", "Else", "Other", 100), tr("y", "More", "Another", 100)];
    assert_eq!(id_of(&t, &r).as_deref(), Some("x"));
}

#[test]
fn reads_embed_page() {
    let p = parse_spotify_embed(&fixture("spotify-embed.html")).unwrap();
    assert_eq!(p.name, "Road trip");
    assert_eq!(p.tracks.len(), 3);
    assert_eq!(p.tracks[0], st("Into The Night", "YOASOBI", 259));
    assert_eq!(p.tracks[1].artist, "David Guetta, Skylar Grey");
    assert!(matches!(
        parse_spotify_embed("<html></html>"),
        Err(SourceError::Parse(_))
    ));
}

#[test]
fn reads_later_page() {
    let (tracks, total) = parse_spotify_page(&fixture("spotify-page.json")).unwrap();
    assert_eq!(total, 250);
    assert_eq!(tracks, vec![st("A", "X, Y", 200), st("B", "", 0)]);
}

fn embed_html(n: usize, token: &str) -> String {
    let list: Vec<Value> = (0..n)
        .map(|i| json!({"title": format!("T{i}"), "subtitle": "Band", "duration": 180000}))
        .collect();
    let data = json!({"props": {"pageProps": {"state": {
        "data": {"entity": {"name": "Big", "trackList": list}},
        "settings": {"session": {"accessToken": token}}}}}});
    format!("<script id=\"__NEXT_DATA__\" type=\"application/json\">{data}</script>")
}

fn page_of(names: &[&str], total: usize) -> Value {
    let items: Vec<Value> = names
        .iter()
        .map(|n| json!({"itemV2": {"data": {"name": n, "artists": {"items": []}}}}))
        .collect();
    json!({"data": {"playlistV2": {"content": {"totalCount": total, "items": items}}}})
}

#[tokio::test]
async fn small_playlist_is_one_request() {
    let s = mock().await;
    Mock::given(path("/embed/playlist/abc"))
        .and(header("User-Agent", "Mozilla/5.0"))
        .respond_with(ResponseTemplate::new(200).set_body_string(fixture("spotify-embed.html")))
        .mount(&s)
        .await;
    let p = fetch_spotify_at(&Http::new("t"), &s.uri(), &s.uri(), "abc")
        .await
        .unwrap();
    assert_eq!(p.tracks.len(), 3);
    assert_eq!(s.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn hundred_songs_read_on_with_the_token() {
    let s = mock().await;
    Mock::given(path("/embed/playlist/abc"))
        .respond_with(ResponseTemplate::new(200).set_body_string(embed_html(100, "tok")))
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/pathfinder/v1/query"))
        .and(header("Authorization", "Bearer tok"))
        .and(header("App-platform", "WebPlayer"))
        .and(query_param("operationName", "fetchPlaylist"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page_of(&["X", "Y"], 102)))
        .mount(&s)
        .await;
    let p = fetch_spotify_at(&Http::new("t"), &s.uri(), &s.uri(), "abc")
        .await
        .unwrap();
    assert_eq!(p.tracks.len(), 102);
    assert_eq!(p.tracks[101].title, "Y");
    let req = &s.received_requests().await.unwrap()[1];
    let vars = req
        .url
        .query_pairs()
        .find(|(k, _)| k == "variables")
        .unwrap()
        .1
        .to_string();
    assert_eq!(
        vars,
        r#"{"uri":"spotify:playlist:abc","offset":100,"limit":100,"enableWatchFeedEntrypoint":false}"#
    );
}

#[tokio::test]
async fn failed_later_pages_keep_the_first_hundred() {
    let s = mock().await;
    Mock::given(path("/embed/playlist/abc"))
        .respond_with(ResponseTemplate::new(200).set_body_string(embed_html(100, "tok")))
        .mount(&s)
        .await;
    Mock::given(path("/pathfinder/v1/query"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&s)
        .await;
    let p = fetch_spotify_at(&Http::new("t"), &s.uri(), &s.uri(), "abc")
        .await
        .unwrap();
    assert_eq!(p.tracks.len(), 100);
}

#[tokio::test]
async fn missing_playlist_is_not_found() {
    let s = mock().await;
    Mock::given(path("/embed/playlist/abc"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&s)
        .await;
    let e = fetch_spotify_at(&Http::new("t"), &s.uri(), &s.uri(), "abc").await;
    assert_eq!(e.unwrap_err(), SourceError::NotFound);
    // the public entry point compiles against the real hosts; it is not called here
    let _ = fetch_spotify;
}

#[tokio::test]
async fn match_track_searches_title_and_artist() {
    let mut fake = FakeSources::default();
    fake.tracks = vec![tr("en", "Into The Night", "YOASOBI", 260)];
    let hit = match_track(&fake, &st("Into The Night", "YOASOBI", 259)).await.unwrap();
    assert_eq!(hit.unwrap().id.0, "en");
    assert!(
        match_track(&fake, &st("Nothing", "Nobody", 10))
            .await
            .unwrap()
            .is_none()
    );
}

// ---------- YouTube ----------

const PL: &str = "PLrAXtmErZgOeiKm4sgNOknGvNjby9efdf";

fn url(s: &str) -> Option<String> {
    youtube_playlist_url(s)
}

#[test]
fn reads_every_kind_of_link() {
    let plain = Some(format!("https://www.youtube.com/playlist?list={PL}"));
    assert_eq!(url(&format!("https://www.youtube.com/playlist?list={PL}")), plain);
    assert_eq!(
        url(&format!("https://music.youtube.com/playlist?list={PL}&si=abc")),
        plain
    );
    assert_eq!(
        url(&format!("https://m.youtube.com/watch?v=dQw4w9WgXcQ&list={PL}&index=3")),
        plain
    );
    assert_eq!(url(&format!("https://youtu.be/dQw4w9WgXcQ?list={PL}")), plain);
    assert_eq!(url(&format!("  {PL} ")), plain);
    assert_eq!(
        url(&format!("Check this out https://youtube.com/playlist?list={PL}")),
        plain
    );
    let album = "OLAK5uy_kXyPUm2nREgfqLnqX9VNq3xSdkFV4zA2c";
    assert_eq!(
        url(album),
        Some(format!("https://www.youtube.com/playlist?list={album}"))
    );
}

#[test]
fn mix_keeps_its_song() {
    let mix = Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=RDdQw4w9WgXcQ".to_string());
    assert_eq!(
        url("https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=RDdQw4w9WgXcQ&start_radio=1"),
        mix
    );
    assert_eq!(
        url("https://youtu.be/dQw4w9WgXcQ?list=RDAMVMdQw4w9WgXcQ"),
        Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=RDAMVMdQw4w9WgXcQ".into())
    );
    assert_eq!(
        url("RDdQw4w9WgXcQ"),
        Some("https://www.youtube.com/playlist?list=RDdQw4w9WgXcQ".into())
    );
}

#[test]
fn sign_in_lists_are_still_recognised() {
    assert_eq!(
        url("https://www.youtube.com/playlist?list=LL").as_deref(),
        Some("https://www.youtube.com/playlist?list=LL")
    );
    assert_eq!(
        url("https://music.youtube.com/playlist?list=LM").as_deref(),
        Some("https://www.youtube.com/playlist?list=LM")
    );
}

#[test]
fn rejects_what_is_not_a_playlist() {
    for bad in [
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
        "https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M",
        &format!("https://example.com/playlist?list={PL}"),
        "PL",
        "hello",
        "",
    ] {
        assert_eq!(url(bad), None, "{bad}");
    }
}

fn yt(s: &MockServer) -> Arc<YouTube> {
    YouTube::new(Http::new("test"), &s.uri(), &s.uri(), std::env::temp_dir())
}

fn row(id: &str, sec: u32) -> Value {
    json!({"playlistPanelVideoRenderer": {
        "videoId": id,
        "title": {"runs": [{"text": format!("Song {id}")}]},
        "longBylineText": {"runs": [{"text": "Artist"}]},
        "lengthText": {"runs": [{"text": format!("{}:{:02}", sec / 60, sec % 60)}]},
        "thumbnail": {"thumbnails": [{"url": "https://t/a"}]}}})
}

fn first_panel(rows: Vec<Value>, token: Option<&str>) -> Value {
    let mut panel = json!({"title": {"runs": [{"text": "My Mix"}]}, "contents": rows});
    if let Some(t) = token {
        panel["continuations"] = json!([{"nextContinuationData": {"continuation": t}}]);
    }
    json!({"contents": {"singleColumnMusicWatchNextResultsRenderer": {"tabbedRenderer": {
        "watchNextTabbedResultsRenderer": {"tabs": [{"tabRenderer": {"content": {"musicQueueRenderer": {"content": {
            "playlistPanelRenderer": panel}}}}}]}}}}})
}

fn more_panel(rows: Vec<Value>, token: Option<&str>) -> Value {
    let mut panel = json!({"contents": rows});
    if let Some(t) = token {
        panel["continuations"] = json!([{"nextRadioContinuationData": {"continuation": t}}]);
    }
    json!({"continuationContents": {"playlistPanelContinuation": panel}})
}

async fn next_with(s: &MockServer, body: Value, priority: u8, ans: Value) {
    Mock::given(method("POST"))
        .and(path("/youtubei/v1/next"))
        .and(wiremock::matchers::body_partial_json(body))
        .respond_with(ResponseTemplate::new(200).set_body_json(ans))
        .with_priority(priority)
        .mount(s)
        .await;
}

const MIX: &str = "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=RDdQw4w9WgXcQ";

#[tokio::test]
async fn plain_list_reads_all_pages_and_counts_skipped() {
    let s = mock().await;
    Mock::given(method("POST"))
        .and(path("/youtubei/v1/browse"))
        .respond_with(ResponseTemplate::new(200).set_body_string(fixture("yt-browse-playlist-import.json")))
        .mount(&s)
        .await;
    let p = yt(&s).import_playlist(&url(PL).unwrap()).await.unwrap();
    assert_eq!(p.name, "Road songs");
    let ids: Vec<&str> = p.songs.iter().map(|x| x.id.0.as_str()).collect();
    assert_eq!(ids, ["aaaaaaaaaaa", "bbbbbbbbbbb"]);
    // the over-long row and the row without an id; the repeat is not counted
    assert_eq!(p.skipped, 2);
    assert!(!p.capped);
}

#[tokio::test]
async fn nameless_list_gets_a_default_name() {
    let s = mock().await;
    let mut j: Value = serde_json::from_str(&fixture("yt-browse-playlist-import.json")).unwrap();
    j.as_object_mut().unwrap().remove("header");
    Mock::given(method("POST"))
        .and(path("/youtubei/v1/browse"))
        .respond_with(ResponseTemplate::new(200).set_body_json(j))
        .mount(&s)
        .await;
    let p = yt(&s).import_playlist(&url(PL).unwrap()).await.unwrap();
    assert_eq!(p.name, "YouTube playlist");
}

#[tokio::test]
async fn sign_in_lists_refused() {
    let s = mock().await;
    for id in ["LL", "WL", "LM"] {
        let e = yt(&s)
            .import_playlist(&format!("https://www.youtube.com/playlist?list={id}"))
            .await;
        assert_eq!(e.unwrap_err(), SourceError::Refused("needs sign-in".into()));
    }
    assert!(s.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn empty_page_ends_paging() {
    let s = mock().await;
    let rows: Vec<Value> = (1..=3)
        .map(|i| {
            json!({"musicResponsiveListItemRenderer": {
                "playlistItemData": {"videoId": format!("vvvvvvvvvv{i}")},
                "flexColumns": [
                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "T"}]}}},
                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "A"}]}}}],
                "fixedColumns": [{"musicResponsiveListItemFixedColumnRenderer": {"text": {"runs": [{"text": "3:00"}]}}}]}})
        })
        .chain([json!({"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "t1"}}}})])
        .collect();
    let first = json!({"contents": {"twoColumnBrowseResultsRenderer": {"secondaryContents": {"sectionListRenderer": {
        "contents": [{"musicPlaylistShelfRenderer": {"contents": rows}}]}}}}});
    // every continuation is empty but names another token
    let empty = json!({"onResponseReceivedActions": [{"appendContinuationItemsAction": {"continuationItems": [
        {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "t1"}}}}]}}]});
    Mock::given(method("POST"))
        .and(path("/youtubei/v1/browse"))
        .respond_with(ResponseTemplate::new(200).set_body_json(first))
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/youtubei/v1/browse"))
        .and(|r: &Request| r.url.query().is_some_and(|q| q.contains("ctoken=")))
        .respond_with(ResponseTemplate::new(200).set_body_json(empty))
        .with_priority(1)
        .mount(&s)
        .await;
    let p = yt(&s).import_playlist(&url(PL).unwrap()).await.unwrap();
    assert_eq!(p.songs.len(), 3);
    assert!(!p.capped);
    assert_eq!(s.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn mix_follows_continuations_and_drops_repeats() {
    let s = mock().await;
    next_with(
        &s,
        json!({"playlistId": "RDdQw4w9WgXcQ", "videoId": "dQw4w9WgXcQ"}),
        5,
        first_panel(vec![row("aaaaaaaaaaa", 200), row("bbbbbbbbbbb", 200)], Some("tok1")),
    )
    .await;
    next_with(
        &s,
        json!({"continuation": "tok1"}),
        5,
        serde_json::from_str(&fixture("yt-next-mix-page.json")).unwrap(),
    )
    .await;
    next_with(&s, json!({"continuation": "tok2"}), 5, more_panel(vec![], Some("tok3"))).await;
    let p = yt(&s).import_playlist(MIX).await.unwrap();
    assert_eq!(p.name, "My Mix");
    let ids: Vec<&str> = p.songs.iter().map(|x| x.id.0.as_str()).collect();
    assert_eq!(ids, ["aaaaaaaaaaa", "bbbbbbbbbbb", "ddddddddddd", "eeeeeeeeeee"]);
    // the zero-length "live" row only; the repeat is not counted
    assert_eq!(p.skipped, 1);
    assert!(!p.capped);
    assert_eq!(s.received_requests().await.unwrap().len(), 3);
}

#[tokio::test]
async fn repeats_dropped_not_counted() {
    let s = mock().await;
    next_with(
        &s,
        json!({}),
        5,
        first_panel(vec![row("aaaaaaaaaaa", 200), row("aaaaaaaaaaa", 200)], None),
    )
    .await;
    let p = yt(&s).import_playlist(MIX).await.unwrap();
    assert_eq!((p.songs.len(), p.skipped), (1, 0));
}

#[tokio::test]
async fn mix_is_capped_at_500() {
    let s = mock().await;
    let n = Arc::new(AtomicUsize::new(0));
    let count = n.clone();
    Mock::given(method("POST"))
        .and(path("/youtubei/v1/next"))
        .respond_with(move |_: &Request| {
            let page = count.fetch_add(1, Ordering::SeqCst);
            let rows = (0..100)
                .map(|i| row(&format!("v{:010}", page * 100 + i), 200))
                .collect();
            ResponseTemplate::new(200).set_body_json(if page == 0 {
                first_panel(rows, Some("more"))
            } else {
                more_panel(rows, Some("more"))
            })
        })
        .mount(&s)
        .await;
    let p = yt(&s).import_playlist(MIX).await.unwrap();
    assert_eq!(p.songs.len(), MIX_LIMIT);
    assert!(p.capped);
    assert_eq!(n.load(Ordering::SeqCst), 5);
}
