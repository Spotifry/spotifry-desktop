mod common;
use common::{mock, song};
use serde_json::{Value, json};
use sources::imports::playlist_link::{self, BASE, Made};
use sources::imports::share;
use sources::{Http, SourceError, is_playlist_link};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn a() -> model::Song {
    song("dQ7xk2LmPa0", "Paper Lanterns", "Mira Vale", 200)
}
fn b() -> model::Song {
    song("Hk2p9QvLm3s", "Rock – Live", "The Pines", 200)
}
fn file() -> model::Song {
    song("local:5", "beach-mix-final", "Unknown artist", 60)
}

#[test]
fn playlist_round_trip() {
    let text = share::playlist("Road trip", &[a(), file(), b()]);
    assert_eq!(
        text,
        "Road trip · 3 songs, shared from Spotifry\n\n1. Paper Lanterns – Mira Vale\nyoutu.be/dQ7xk2LmPa0\n\
         2. beach-mix-final – Unknown artist\n(a file on my phone, no link)\n3. Rock – Live – The Pines\nyoutu.be/Hk2p9QvLm3s"
    );
    let got = share::read(&text).unwrap();
    assert_eq!(got.name.as_deref(), Some("Road trip"));
    assert_eq!(got.phone_files, 1);
    let ids: Vec<_> = got.songs.iter().map(|s| (s.id.0.as_str(), s.title.as_str())).collect();
    assert_eq!(ids, [("dQ7xk2LmPa0", "Paper Lanterns"), ("Hk2p9QvLm3s", "Rock – Live")]);
    let artists: Vec<_> = got.songs.iter().map(|s| s.artist.as_str()).collect();
    assert_eq!(artists, ["Mira Vale", "The Pines"]);
}

#[test]
fn older_numbered_lists_still_read() {
    let old = "Road trip · 1 song, shared from Spotifry\n\n1. Paper Lanterns – Mira Vale\nhttps://youtu.be/dQ7xk2LmPa0";
    assert_eq!(share::read(old).unwrap().songs[0].title, "Paper Lanterns");
}

#[test]
fn one_song_and_other_link_shapes() {
    let got = share::read(&share::song(&a())).unwrap();
    assert_eq!(got.name, None);
    assert_eq!(got.title(), "Paper Lanterns");
    assert_eq!(got.songs[0].id.0, "dQ7xk2LmPa0");
    let other = share::read(
        "Song A – X\nhttps://music.youtube.com/watch?v=dQ7xk2LmPa0&si=abc\nSong B\nhttps://www.youtube.com/watch?v=Hk2p9QvLm3s",
    )
    .unwrap();
    let t: Vec<_> = other
        .songs
        .iter()
        .map(|s| (s.title.as_str(), s.artist.as_str()))
        .collect();
    assert_eq!(t, [("Song A", "X"), ("Song B", "")]);
    assert_eq!(other.title(), "Shared songs");
}

#[test]
fn bare_links_and_noise_are_skipped() {
    assert!(share::read("https://youtu.be/dQ7xk2LmPa0").is_none());
    assert!(share::read("hello there").is_none());
}

#[test]
fn taken_names_get_a_number() {
    assert_eq!(share::free_name("Road trip", &["Chill".into()]), "Road trip");
    let taken = ["Road trip".to_string(), "Road trip (2)".to_string()];
    assert_eq!(share::free_name("Road trip", &taken), "Road trip (3)");
}

// ---------- short links ----------

const ID: &str = "aaaaaaaaaaa";

fn http() -> Http {
    Http::new("test")
}

async fn answer(s: &MockServer, status: u16, body: &str) {
    Mock::given(method("POST"))
        .and(path("/api/lists"))
        .respond_with(ResponseTemplate::new(status).set_body_string(body))
        .up_to_n_times(1)
        .mount(s)
        .await;
}

async fn sent(s: &MockServer) -> Value {
    serde_json::from_slice(&s.received_requests().await.unwrap()[0].body).unwrap()
}

#[tokio::test]
async fn make_posts_name_and_non_local_songs_and_returns_base_slash_code() {
    let s = mock().await;
    answer(&s, 201, r#"{"code":"x7Kq2ab"}"#).await;
    let songs = [song(ID, "One", "Me", 0), song("local:1", "L", "L", 0)];
    let made = playlist_link::make(&http(), &s.uri(), "chill", &songs).await.unwrap();
    assert_eq!(made.link, format!("{}/x7Kq2ab", s.uri()));
    assert_eq!(made.left, 1);
    assert_eq!(
        sent(&s).await,
        json!({"name":"chill","songs":[{"id":ID,"title":"One","artist":"Me"}]})
    );
}

#[tokio::test]
async fn make_trims_to_the_server_limits() {
    let s = mock().await;
    answer(&s, 200, r#"{"code":"x7Kq2ab"}"#).await;
    let long = song(ID, &"t".repeat(300), &"a".repeat(300), 0);
    playlist_link::make(&http(), &s.uri(), &format!("  {}", "n".repeat(150)), &[long])
        .await
        .unwrap();
    let v = sent(&s).await;
    assert_eq!(v["name"].as_str().unwrap().len(), 100);
    assert_eq!(v["songs"][0]["title"].as_str().unwrap().len(), 200);
    assert_eq!(v["songs"][0]["artist"].as_str().unwrap().len(), 200);
}

#[tokio::test]
async fn make_names_an_empty_playlist() {
    let s = mock().await;
    answer(&s, 200, r#"{"code":"x7Kq2ab"}"#).await;
    playlist_link::make(&http(), &s.uri(), "  ", &[song(ID, "T", "A", 0)])
        .await
        .unwrap();
    assert_eq!(sent(&s).await["name"], "Playlist");
}

#[tokio::test]
async fn make_drops_songs_beyond_2000_and_counts_them_left() {
    let s = mock().await;
    answer(&s, 200, r#"{"code":"x7Kq2ab"}"#).await;
    let mut songs: Vec<_> = (0..2003).map(|_| song(ID, "T", "A", 0)).collect();
    songs.push(song("local:1", "L", "L", 0));
    let made = playlist_link::make(&http(), &s.uri(), "c", &songs).await.unwrap();
    assert_eq!(made.left, 4);
    assert_eq!(sent(&s).await["songs"].as_array().unwrap().len(), 2000);
}

#[tokio::test]
async fn make_rejects_a_wrong_answer() {
    for body in [
        "<html>Wi-Fi login</html>",
        r#"{"x":1}"#,
        r#"{"code":"short"}"#,
        r#"{"code":"abc/../x"}"#,
        "[1]",
    ] {
        let s = mock().await;
        answer(&s, 200, body).await;
        let e = playlist_link::make(&http(), &s.uri(), "c", &[song(ID, "T", "A", 0)])
            .await
            .unwrap_err();
        assert_eq!(
            e,
            SourceError::Network("The share server sent an unexpected answer.".into()),
            "{body}"
        );
    }
}

#[tokio::test]
async fn make_with_only_phone_files_fails_before_any_request() {
    let e = playlist_link::make(&http(), "http://127.0.0.1:1", "c", &[song("local:1", "L", "L", 0)])
        .await
        .unwrap_err();
    assert_eq!(e, SourceError::Parse("None of these songs have a link.".into()));
}

#[tokio::test]
async fn make_names_the_status_on_a_500() {
    let s = mock().await;
    answer(&s, 500, "").await;
    let e = playlist_link::make(&http(), &s.uri(), "c", &[song(ID, "T", "A", 0)])
        .await
        .unwrap_err();
    assert_eq!(e, SourceError::Network("The share server answered 500.".into()));
}

async fn list(s: &MockServer, status: u16, body: Value) {
    Mock::given(method("GET"))
        .and(path("/api/lists/x7Kq2ab"))
        .respond_with(ResponseTemplate::new(status).set_body_string(body.to_string()))
        .mount(s)
        .await;
}

#[tokio::test]
async fn open_reads_name_and_songs() {
    let s = mock().await;
    list(
        &s,
        200,
        json!({"name":"chill","songs":[{"id":ID,"title":"One","artist":"Me"}]}),
    )
    .await;
    let got = playlist_link::open(&http(), &s.uri(), "x7Kq2ab").await.unwrap();
    assert_eq!(got.name.as_deref(), Some("chill"));
    assert_eq!(got.phone_files, 0);
    let one = &got.songs[0];
    assert_eq!(
        (one.id.0.as_str(), one.title.as_str(), one.artist.as_str()),
        (ID, "One", "Me")
    );
    assert_eq!(
        one.thumbnail_url.as_deref(),
        Some("https://i.ytimg.com/vi/aaaaaaaaaaa/mqdefault.jpg")
    );
}

#[tokio::test]
async fn shared_link_rejects_bad_ids() {
    for id in [
        "local:/etc/passwd",
        "../x",
        "local:/home/x/a.flac",
        "../../aaaaaaa",
        "short",
    ] {
        let s = mock().await;
        list(
            &s,
            200,
            json!({"name":"c","songs":[{"id":id,"title":"One","artist":"Me"}]}),
        )
        .await;
        assert!(
            playlist_link::open(&http(), &s.uri(), "x7Kq2ab").await.is_none(),
            "{id}"
        );
    }
}

#[tokio::test]
async fn open_keeps_to_the_server_limits() {
    let s = mock().await;
    let songs: Vec<_> = (0..2001)
        .map(|_| json!({"id":ID,"title":"t".repeat(300),"artist":"A"}))
        .collect();
    list(&s, 200, json!({"name":"n".repeat(150),"songs":songs})).await;
    let got = playlist_link::open(&http(), &s.uri(), "x7Kq2ab").await.unwrap();
    assert_eq!(got.name.unwrap().len(), 100);
    assert_eq!(got.songs.len(), 2000);
    assert_eq!(got.songs[0].title.len(), 200);
}

#[tokio::test]
async fn open_returns_none_on_404_and_on_a_dropped_connection() {
    let s = mock().await;
    list(&s, 404, json!({})).await;
    assert!(playlist_link::open(&http(), &s.uri(), "x7Kq2ab").await.is_none());
    assert!(
        playlist_link::open(&http(), "http://127.0.0.1:1", "x7Kq2ab")
            .await
            .is_none()
    );
}

#[test]
fn code_in_finds_the_code_inside_a_message() {
    for text in [
        format!("chill · 450 songs\n{BASE}/x7Kq2ab"),
        format!("look {BASE}/x7Kq2ab/ ok"),
        "http://spotifry.alnyz-co.workers.dev/x7Kq2ab".to_string(),
        "spotifry.alnyz-co.workers.dev/x7Kq2ab".to_string(),
    ] {
        assert_eq!(playlist_link::code_in(&text).as_deref(), Some("x7Kq2ab"), "{text}");
        assert!(is_playlist_link(&text));
    }
}

#[test]
fn code_in_ignores_other_links() {
    for text in [
        "https://youtu.be/dQw4w9WgXcQ".to_string(),
        "https://example.com/x7Kq2ab".to_string(),
        format!("{BASE}/x7Kq2abc"),
        format!("{BASE}/short"),
    ] {
        assert_eq!(playlist_link::code_in(&text), None, "{text}");
        assert!(!is_playlist_link(&text));
    }
}

#[test]
fn message_reads_name_count_link_and_phone_files_note() {
    let m = |n, left| playlist_link::message("chill", n, &Made { link: "L".into(), left });
    assert_eq!(m(450, 0), "chill · 450 songs\nL");
    assert_eq!(m(1, 0), "chill · 1 song\nL");
    assert_eq!(m(2, 1), "chill · 2 songs\nL\n1 song on your phone isn't in the link.");
    assert_eq!(m(2, 3), "chill · 2 songs\nL\n3 songs on your phone aren't in the link.");
}
