mod common;
use model::RadioStation;
use sources::radio::*;
use sources::{Http, RadioLookup};
use std::sync::Arc;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const JSON: &str = r#"[
  {"stationuuid":"a1","name":" Hits FM ","url_resolved":"http://s.example/live.mp3","url":"http://old","favicon":"https://x/y.png","country":"Indonesia","tags":"pop, hits,top40,extra","codec":"MP3","bitrate":128},
  {"stationuuid":"a2","name":"No address","url_resolved":"","url":"","country":"X"},
  {"stationuuid":"a3","name":"","url_resolved":"http://z","country":"X"},
  {"stationuuid":"a4","name":"Plain","url_resolved":"","url":"https://p.example/stream","favicon":"","country":"","tags":""}
]"#;

fn browser(hosts: Vec<String>) -> RadioBrowser {
    RadioBrowser::new(Http::new("test"), Arc::new(move || hosts.clone()))
}

#[test]
fn keeps_playable_stations_only() {
    let s = parse_stations(JSON).unwrap();
    assert_eq!(s.iter().map(|x| x.uuid.as_str()).collect::<Vec<_>>(), ["a1", "a4"]);
    assert_eq!(s[0].name, "Hits FM");
    assert_eq!(s[0].tags, "pop,hits,top40");
    assert_eq!(s[1].logo, None);
    assert_eq!(s[1].url, "https://p.example/stream");
}

#[test]
fn a_station_is_a_song_with_no_length() {
    let st = parse_stations(JSON).unwrap();
    let song = station_song(&st[0]);
    assert_eq!(song.id.0, "radio:a1");
    assert_eq!(song.duration_sec, 0);
    assert_eq!(song.artist, "Indonesia \u{b7} pop");
    assert_eq!(song.thumbnail_url.as_deref(), Some("https://x/y.png"));
    let back = station_from_song(&song, &st[0].url);
    assert_eq!(
        (back.uuid.as_str(), back.country.as_str(), back.tags.as_str()),
        ("a1", "Indonesia", "pop")
    );
}

#[test]
fn stations_json_reads_back() {
    let st = parse_stations(JSON).unwrap();
    let back = parse_stations(&serde_json::Value::Array(st.iter().map(station_json).collect()).to_string()).unwrap();
    assert_eq!(back, st);
    assert_eq!(station_json(&st[1])["favicon"], "");
}

#[test]
fn keeps_only_the_lists_own_servers_once_each() {
    let names: Vec<String> = [
        "de1.api.radio-browser.info.",
        "95.217.1.2",
        "fi1.api.radio-browser.info",
        "de1.api.radio-browser.info",
        "example.com",
    ]
    .map(String::from)
    .to_vec();
    let found = server_names(&names, &mut rand::rng());
    let mut sorted = found.clone();
    sorted.sort();
    assert_eq!(sorted, ["de1.api.radio-browser.info", "fi1.api.radio-browser.info"]);
    assert!(server_names(&["1.2.3.4".to_string()], &mut rand::rng()).is_empty());
}

#[test]
fn initials() {
    assert_eq!(station_initials("Prambors FM"), "PF");
    assert_eq!(station_initials("98.7 Gen FM"), "98");
    assert_eq!(station_initials("!!!"), "");
}

#[test]
fn genres_in_order() {
    assert_eq!(
        RADIO_GENRES,
        [
            "pop",
            "rock",
            "hip hop",
            "dance",
            "electronic",
            "jazz",
            "classical",
            "country",
            "chill",
            "news"
        ]
    );
}

#[test]
fn countries_sorted_with_codes() {
    assert!(RADIO_COUNTRIES.contains(&("Indonesia", "ID")));
    assert!(RADIO_COUNTRIES.windows(2).all(|w| w[0].0 <= w[1].0));
    assert!(RADIO_COUNTRIES.iter().all(|(n, c)| n != c));
}

#[tokio::test]
async fn search_sends_the_filters() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/json/stations/search"))
        .and(query_param("hidebroken", "true"))
        .and(query_param("order", "clickcount"))
        .and(query_param("limit", "40"))
        .and(query_param("name", "hits"))
        .and(query_param("countrycode", "ID"))
        .and(query_param("tag", "pop"))
        .respond_with(ResponseTemplate::new(200).set_body_string(JSON))
        .mount(&s)
        .await;
    let r = browser(vec![s.uri()]).search(" hits ", "ID", "pop", 40).await.unwrap();
    assert_eq!(r.len(), 2);
}

#[tokio::test]
async fn next_server_after_a_failure() {
    let bad = MockServer::start().await;
    Mock::given(path("/json/stations/search"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&bad)
        .await;
    let good = MockServer::start().await;
    common::serve(&good, "/json/stations/search", JSON).await;
    let r = browser(vec![bad.uri(), good.uri()])
        .search("", "", "", 5)
        .await
        .unwrap();
    assert_eq!(r.len(), 2);
}

#[tokio::test]
async fn lookup_forgotten_after_all_fail() {
    let s = MockServer::start().await;
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (c, uri) = (calls.clone(), s.uri());
    let b = RadioBrowser::new(
        Http::new("test"),
        Arc::new(move || {
            c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            vec![uri.clone()]
        }),
    );
    Mock::given(path("/json/stations/search"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&s)
        .await;
    assert!(b.search("", "", "", 5).await.is_err());
    assert!(b.search("", "", "", 5).await.is_err());
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[tokio::test]
async fn click_and_station() {
    let s = MockServer::start().await;
    Mock::given(path("/json/url/a1"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&s)
        .await;
    common::serve(&s, "/json/stations/byuuid/a1", JSON).await;
    let b = browser(vec![s.uri()]);
    b.click("a1").await;
    let st: RadioStation = b.station("a1").await.unwrap().unwrap();
    assert_eq!(st.uuid, "a1");
}
