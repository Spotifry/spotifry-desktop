mod common;
use base64::Engine;
use common::{mock, song};
use des::Des;
use ecb::cipher::{BlockEncryptMut, KeyInit, block_padding::Pkcs7};
use sources::Http;
use sources::lossless::*;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const REAL: &str = "ID2ieOjCrwfgWvL5sXl4B1ImC5QfbsDyRofh8YQPTqjR2tIxTYXqGEQHgqnNfsetouo4rsD0s4RZKObWAyHrEhw7tS9a8Gtq";

fn encrypt(url: &str) -> String {
    let c = ecb::Encryptor::<Des>::new(b"38346591".into()).encrypt_padded_vec_mut::<Pkcs7>(url.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(c)
}

fn result(title: &str, artists: &[&str], album: &str, sec: i64, has_320: bool) -> SaavnResult {
    SaavnResult {
        title: title.into(),
        artists: artists.iter().map(|s| s.to_string()).collect(),
        album: album.into(),
        duration_sec: sec,
        has_320,
        encrypted_url: String::new(),
    }
}

fn plain() -> SaavnResult {
    result("Tum Hi Ho", &["Mithoon", "Arijit Singh"], "Aashiqui 2", 262, true)
}

fn yt() -> sources::Song {
    song("yt", "Tum Hi Ho", "Arijit Singh", 262)
}

fn same(s: &sources::Song, r: &SaavnResult) -> bool {
    is_same_song(s, r)
}

#[test]
fn matcher_accepts_extras_and_channel_names() {
    assert!(same(&yt(), &plain()));
    for t in [
        "Tum Hi Ho (Official Video)",
        "Tum Hi Ho - Remastered 2011",
        "Tum Hi Ho [2013 Remaster]",
        "Tum Hi Ho (feat. Someone)",
        "Tum Hi Ho ft. Someone",
        "TUM HI HO!",
        "Tum Hi Ho | Official Lyric Video",
        "Arijit Singh - Tum Hi Ho",
        "Mithoon - Tum Hi Ho (Official Audio)",
        "Tum Hi Ho (Audio)",
        "Tum Hi Ho [MV]",
        "Tum Hi Ho (HD)",
    ] {
        assert!(same(&song("yt", t, "Arijit Singh", 262), &plain()), "{t}");
    }
    let from = result(
        "Tum Hi Ho (From \"Aashiqui 2\")",
        &["Arijit Singh"],
        "Aashiqui 2",
        262,
        true,
    );
    assert!(same(&yt(), &from));
    for a in [
        "Arijit Singh - Topic",
        "ArijitSinghVEVO",
        "Arijit Singh VEVO",
        "Arijit Singh, Mithoon",
    ] {
        assert!(same(&song("yt", "Tum Hi Ho", a, 262), &plain()), "{a}");
    }
}

#[test]
fn matcher_refuses_other_versions_artists_and_lengths() {
    for t in [
        "Tum Hi Ho (Live)",
        "Tum Hi Ho (Remix)",
        "Tum Hi Ho (Cover)",
        "Tum Hi Ho (Karaoke Version)",
        "Tum Hi Ho (Slowed + Reverb)",
        "Tum Hi Ho Again",
    ] {
        assert!(!same(&yt(), &result(t, &["Arijit Singh"], "x", 262, true)), "{t}");
    }
    assert!(!same(
        &yt(),
        &result("Tum Hi Ho", &["Arijit Singh"], "Karaoke Hits Vol. 3", 262, true)
    ));
    assert!(!same(
        &yt(),
        &result("Tum Hi Ho", &["Arijit Singh", "Tribute Stars"], "x", 262, true)
    ));
    assert!(!same(&yt(), &result("Tum Hi Ho", &["Nxsser"], "x", 262, true)));
    assert!(!same(&yt(), &result("Tum Hi Ho", &[], "x", 262, true)));
    assert!(!same(&song("yt", "Tum Hi Ho", "Arijit", 262), &plain()));
    assert!(!same(&song("yt", "Nxsser - Tum Hi Ho", "Arijit Singh", 262), &plain()));
    assert!(!same(
        &song("yt", "Tum Hi Ho (with Orchestra)", "Arijit Singh", 262),
        &plain()
    ));
    let live = result("Tum Hi Ho (Live)", &["Arijit Singh"], "Live at Wembley", 262, true);
    assert!(same(&song("yt", "Tum Hi Ho (Live)", "Arijit Singh", 262), &live));
}

#[test]
fn matcher_needs_320_and_a_length_within_three_seconds() {
    for (sec, ok) in [(265, true), (259, true), (266, false), (258, false)] {
        assert_eq!(
            same(&yt(), &result("Tum Hi Ho", &["Arijit Singh"], "x", sec, true)),
            ok,
            "{sec}"
        );
    }
    assert!(!same(&yt(), &result("Tum Hi Ho", &["Arijit Singh"], "x", 262, false)));
    assert!(!same(&song("yt", "Tum Hi Ho", "Arijit Singh", 0), &plain()));
}

#[test]
fn hindi_titles_keep_their_vowels() {
    let hindi = song("yt", "तुम ही हो", "Arijit Singh", 262);
    let r = |t: &str| result(t, &["Arijit Singh"], "x", 262, true);
    assert!(same(&hindi, &r("तुम ही हो")));
    assert!(!same(&hindi, &r("तम ह ह")));
}

#[test]
fn only_a_proper_link_becomes_320() {
    assert_eq!(
        url_320("https://aac.saavncdn.com/1/abc_96.mp4").as_deref(),
        Some("https://aac.saavncdn.com/1/abc_320.mp4")
    );
    assert_eq!(url_320("http://aac.saavncdn.com/1/abc_96.mp4"), None);
    assert_eq!(url_320("https://aac.saavncdn.com/1/abc_160.mp4"), None);
    assert_eq!(url_320(""), None);
}

#[test]
fn a_real_link_decrypts_and_a_made_one_round_trips() {
    let url = decrypt_media_url(REAL).unwrap();
    assert!(
        url.starts_with("https://aac.saavncdn.com/") && url.ends_with("_96.mp4"),
        "{url}"
    );
    let broken = format!("{}\n{}", &REAL[..40], &REAL[40..]);
    assert_eq!(decrypt_media_url(&broken).unwrap(), url);
    let secret = encrypt("https://aac.saavncdn.com/a_96.mp4");
    assert_eq!(decrypt_media_url(&secret).unwrap(), "https://aac.saavncdn.com/a_96.mp4");
    assert!(decrypt_media_url("!!!").is_err());
}

fn answer(enc: &str) -> String {
    serde_json::json!({"results": [{
        "title": "Tum Hi Ho (From &quot;Aashiqui 2&quot;)",
        "more_info": {"music": "Mithoon", "album": "Love &amp; Hits", "duration": "262", "320kbps": "true",
            "encrypted_media_url": enc,
            "artistMap": {"primary_artists": [{"name": "Mithoon"}, {"name": "Arijit Singh"}],
                "featured_artists": [{"name": "Sai Smriti"}], "artists": [{"name": "Aditya Roy Kapur"}]}}}]})
    .to_string()
}

#[test]
fn reads_the_result_with_performers_only() {
    let r = parse_saavn_results(&answer(REAL)).remove(0);
    assert_eq!(r.title, "Tum Hi Ho (From \"Aashiqui 2\")");
    assert_eq!(r.album, "Love & Hits");
    assert_eq!(r.artists, ["Mithoon", "Arijit Singh", "Sai Smriti"]);
    assert_eq!(r.duration_sec, 262);
    assert!(r.has_320);
}

#[test]
fn odd_answers_are_empty_not_a_crash() {
    assert!(parse_saavn_results("{}").is_empty());
    assert!(parse_saavn_results("nonsense").is_empty());
    let two = parse_saavn_results(r#"{"results":[{"title":"x"},{"title":"y","more_info":{}}]}"#);
    assert_eq!(two.len(), 1);
    assert!(!two[0].has_320);
}

async fn finder(file_code: u16) -> (JioSaavn, MockServer) {
    let s = mock().await;
    let enc = encrypt("https://aac.saavncdn.com/1/a_96.mp4");
    Mock::given(path("/api.php"))
        .and(query_param("__call", "search.getResults"))
        .and(query_param("q", "tum hi ho Arijit Singh"))
        .and(header("User-Agent", sources::BROWSER_AGENT))
        .respond_with(ResponseTemplate::new(200).set_body_string(answer(&enc)))
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/1/a_320.mp4"))
        .and(header("Range", "bytes=0-0"))
        .respond_with(ResponseTemplate::new(file_code))
        .mount(&s)
        .await;
    (JioSaavn::new(Http::new("test"), &s.uri()).with_cdn(&s.uri()), s)
}

#[tokio::test]
async fn finds_the_stream_and_sends_a_browser_name() {
    let (j, s) = finder(206).await;
    let found = j.find(&yt(), 1_000).await.unwrap();
    assert_eq!(found.url, format!("{}/1/a_320.mp4", s.uri()));
    assert_eq!(
        (found.mime.as_str(), found.bitrate, found.origin.as_str()),
        ("audio/mp4", Some(320), "saavn")
    );
    assert_eq!(found.expires_at, Some(1_000 + 3_600_000));
    assert_eq!(
        found.headers,
        [("User-Agent".to_string(), sources::BROWSER_AGENT.to_string())]
    );
}

#[tokio::test]
async fn a_320_file_that_is_not_there_is_no_match() {
    for code in [404, 403, 500] {
        let (j, _s) = finder(code).await;
        assert!(j.find(&yt(), 0).await.is_none(), "{code}");
    }
    let (j, _s) = finder(200).await;
    assert_eq!(j.find(&yt(), 0).await.unwrap().bitrate, Some(320));
}

#[tokio::test]
async fn a_refused_search_is_no_match() {
    let s = mock().await;
    Mock::given(path("/api.php"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&s)
        .await;
    assert!(
        JioSaavn::new(Http::new("test"), &s.uri())
            .find(&yt(), 0)
            .await
            .is_none()
    );
}
