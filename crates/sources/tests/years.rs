mod common;
use common::{mock, song};
use model::Song;
use sources::{Http, MusicBrainz, YearBook, YearResult, earliest_year, look_up_years, next_to_look_up, year_loop};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const DAY: i64 = 24 * 60 * 60 * 1000;

fn rec(title: &str, band: &str, date: &str, score: i64) -> String {
    format!(
        r#"{{"title":"{title}","score":{score},"first-release-date":"{date}","artist-credit":[{{"name":"{band}","artist":{{"name":"{band}"}}}}],"releases":[]}}"#
    )
}

fn body(recs: &[String]) -> String {
    format!(r#"{{"recordings":[{}]}}"#, recs.join(","))
}

fn mb(s: &MockServer) -> MusicBrainz {
    MusicBrainz::new(Http::new("1"), &s.uri(), "Spotifry/1 (test)")
}

fn year(j: &str, t: &str, a: &str) -> Option<u16> {
    earliest_year(j, t, a).unwrap()
}

#[test]
fn takes_the_earliest_year_not_the_first_result() {
    let j = body(&[
        rec("Fly", "Band", "1992-03", 100),
        rec("Fly", "Band", "1975-09-12", 100),
        rec("Fly", "Band", "1980", 100),
    ]);
    assert_eq!(year(&j, "Fly", "Band"), Some(1975));
}

#[test]
fn filters_by_score_title_and_artist() {
    assert_eq!(year(&body(&[rec("Fly", "Band", "1975", 80)]), "Fly", "Band"), None);
    assert_eq!(year(&body(&[rec("Other", "Band", "1975", 100)]), "Fly", "Band"), None);
    assert_eq!(
        year(&body(&[rec("Fly", "Other Band", "1975", 100)]), "Fly", "Band"),
        None
    );
    let j = body(&[rec("Kesariya", "Arijit Singh", "2022-07-17", 100)]);
    assert_eq!(year(&j, "Kesariya (From Brahmastra)", "Arijit Singh"), Some(2022));
}

#[test]
fn early_and_zero_years_are_skipped() {
    let j = body(&[
        rec("Fly", "Band", "0000", 100),
        rec("Fly", "Band", "1850", 100),
        rec("Fly", "Band", "1980", 100),
    ]);
    assert_eq!(year(&j, "Fly", "Band"), Some(1980));
    assert_eq!(year(&body(&[rec("Fly", "Band", "1850", 100)]), "Fly", "Band"), None);
}

#[test]
fn bad_json_is_an_error() {
    assert!(earliest_year("<html>nope", "Fly", "Band").is_err());
}

#[tokio::test]
async fn finds_the_year_and_sends_the_query() {
    let s = mock().await;
    Mock::given(method("GET"))
        .and(path("/ws/2/recording"))
        .and(query_param("query", "recording:\"Say \\\"hi\\\"\" AND artist:\"Band\""))
        .and(query_param("fmt", "json"))
        .and(query_param("limit", "100"))
        .and(wiremock::matchers::header("User-Agent", "Spotifry/1 (test)"))
        .respond_with(ResponseTemplate::new(200).set_body_string(body(&[rec("Say \\\"hi\\\"", "Band", "1975", 100)])))
        .expect(1)
        .mount(&s)
        .await;
    assert_eq!(mb(&s).year_of("Say \"hi\"", "Band").await, YearResult::Found(1975));
}

#[tokio::test]
async fn statuses_decide_whether_to_retry() {
    for (code, want) in [
        (429, YearResult::TryLater),
        (500, YearResult::TryLater),
        (503, YearResult::TryLater),
        (400, YearResult::NotFound),
        (404, YearResult::NotFound),
    ] {
        let s = mock().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(code))
            .mount(&s)
            .await;
        assert_eq!(mb(&s).year_of("Fly", "Band").await, want, "status {code}");
    }
}

#[tokio::test]
async fn bad_body_is_try_later_and_empty_is_not_found() {
    let s = mock().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>nope"))
        .mount(&s)
        .await;
    assert_eq!(mb(&s).year_of("Fly", "Band").await, YearResult::TryLater);
    let s = mock().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string(body(&[])))
        .mount(&s)
        .await;
    assert_eq!(mb(&s).year_of("Fly", "Band").await, YearResult::NotFound);
}

#[tokio::test]
async fn a_title_that_cleans_to_nothing_asks_nothing() {
    let s = mock().await;
    assert_eq!(mb(&s).year_of("(Official Video)", "Band").await, YearResult::NotFound);
    assert!(s.received_requests().await.unwrap().is_empty());
}

#[test]
fn next_to_look_up_rules() {
    let plays = |v: &[(&str, u32)]| v.iter().map(|(k, n)| (k.to_string(), *n)).collect::<HashMap<_, _>>();
    assert_eq!(
        next_to_look_up(&plays(&[("a", 2), ("b", 5), ("c", 0)]), &[], 0, 50),
        ["b", "a"]
    );
    let found = [("a".to_string(), Some(1999), 0)];
    assert_eq!(
        next_to_look_up(&plays(&[("a", 2), ("b", 1)]), &found, 100 * DAY, 50),
        ["b"]
    );
    let none = [("a".to_string(), None, 0)];
    assert_eq!(next_to_look_up(&plays(&[("a", 1)]), &none, 21 * DAY + 1, 50), ["a"]);
    assert!(next_to_look_up(&plays(&[("a", 1)]), &none, 20 * DAY, 50).is_empty());
    let many: HashMap<String, u32> = (0..80).map(|i| (format!("s{i}"), 1 + i)).collect();
    let got = next_to_look_up(&many, &[], 0, 50);
    assert_eq!(got.len(), 50);
    assert_eq!(got[0], "s79");
}

#[derive(Default)]
struct Book {
    songs: Vec<Song>,
    rows: Mutex<HashMap<String, (Option<u16>, i64)>>,
    /// When each round began, on the test's paused clock.
    rounds: Mutex<Vec<tokio::time::Instant>>,
}

#[async_trait::async_trait]
impl YearBook for Book {
    async fn play_counts(&self) -> HashMap<String, u32> {
        self.songs.iter().map(|s| (s.id.0.clone(), 1)).collect()
    }
    async fn known_years(&self) -> Vec<(String, Option<u16>, i64)> {
        self.rounds.lock().unwrap().push(tokio::time::Instant::now());
        self.rows
            .lock()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.0, v.1))
            .collect()
    }
    async fn song(&self, id: &str) -> Option<Song> {
        self.songs.iter().find(|s| s.id.0 == id).cloned()
    }
    async fn put_year(&self, id: &str, year: Option<u16>, at: i64) {
        self.rows.lock().unwrap().insert(id.into(), (year, at));
    }
}

fn book(ids: &[&str]) -> Book {
    Book {
        songs: ids.iter().map(|i| song(i, "T", "A", 100)).collect(),
        ..Default::default()
    }
}

#[tokio::test]
async fn try_later_stops_the_round() {
    let s = mock().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&s)
        .await;
    let b = book(&["a", "b"]);
    assert!(!look_up_years(&b.songs, &mb(&s), &b, Duration::ZERO).await);
    assert!(b.rows.lock().unwrap().is_empty());
    assert_eq!(s.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn found_and_not_found_are_stored() {
    let s = mock().await;
    let bodies = [
        body(&[rec("T", "A", "1975-09-12", 100)]),
        body(&[]),
        body(&[rec("T", "A", "1850", 100)]),
    ];
    let n = std::sync::atomic::AtomicUsize::new(0);
    Mock::given(method("GET"))
        .respond_with(move |_: &Request| {
            let i = n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_string(bodies[i].clone())
        })
        .mount(&s)
        .await;
    let b = book(&["a", "b", "c"]);
    assert!(look_up_years(&b.songs, &mb(&s), &b, Duration::ZERO).await);
    let rows = b.rows.lock().unwrap();
    assert_eq!(rows["a"].0, Some(1975));
    assert_eq!(rows["b"].0, None);
    assert_eq!(rows["c"].0, None);
}

#[tokio::test(start_paused = true)]
async fn loop_backs_off() {
    let s = mock().await;
    let n = std::sync::atomic::AtomicUsize::new(0);
    // the first seven answers turn it away; the eighth finds the year
    Mock::given(method("GET"))
        .respond_with(move |_: &Request| {
            if n.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < 7 {
                ResponseTemplate::new(429)
            } else {
                ResponseTemplate::new(200).set_body_string(body(&[rec("T", "A", "1990", 100)]))
            }
        })
        .mount(&s)
        .await;
    let b = book(&["a"]);
    year_loop(&mb(&s), &b, &|| true).await;
    assert_eq!(b.rows.lock().unwrap()["a"].0, Some(1990));
    let t = b.rounds.lock().unwrap();
    let gaps: Vec<u64> = t.windows(2).map(|w| (w[1] - w[0]).as_secs()).collect();
    // The paused clock can skip ahead while a request waits on the real mock server: a gap runs a little long, or the
    // connect times out and adds a round. So check the doubling and the cap, not the number of rounds.
    let (last, waits) = gaps.split_last().unwrap();
    assert!(waits.len() >= 7, "{gaps:?}");
    for (i, &g) in waits.iter().enumerate() {
        let w = (60 << i.min(5)).min(1800);
        assert!(g >= w && g < w + 30, "{gaps:?}");
    }
    // the pause after the song found
    assert!((1..31).contains(last), "{gaps:?}");
}

#[tokio::test(start_paused = true)]
async fn loop_pauses_a_second_after_each_song_and_stops_when_disabled() {
    let s = mock().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string(body(&[rec("T", "A", "1990", 100)])))
        .mount(&s)
        .await;
    let b = book(&["a", "b", "c"]);
    let start = tokio::time::Instant::now();
    year_loop(&mb(&s), &b, &|| true).await;
    assert_eq!(b.rows.lock().unwrap().len(), 3);
    assert!(start.elapsed() >= Duration::from_secs(3));
    // switched off: nothing is asked
    let b = book(&["a"]);
    let before = s.received_requests().await.unwrap().len();
    year_loop(&mb(&s), &b, &|| false).await;
    assert_eq!(s.received_requests().await.unwrap().len(), before);
}
