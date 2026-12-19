mod common;
use base64::Engine;
use common::{fixture, mock, serve, song};
use model::Song;
use sources::Http;
use sources::lyrics::*;
use std::time::{Duration, Instant};
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn providers(s: &MockServer) -> Providers {
    let u = s.uri();
    let b = ProviderBases {
        youtube_music: format!("{u}/youtubei/v1"),
        kugou_lyrics: u.clone(),
        kugou_songs: u.clone(),
        boidu: u.clone(),
        lrc_red: u.clone(),
        simpmusic: u.clone(),
        netease: u.clone(),
        deezer_api: u.clone(),
        deezer_auth: u.clone(),
        deezer_pipe: u.clone(),
        lastwave: u.clone(),
        unison: u.clone(),
        lrclib: u,
    };
    Providers::new(Http::new("0.1.0"), b)
}

fn lucky() -> Song {
    song("5NV6Rdv1a3I", "Get Lucky", "Daft Punk", 369)
}

fn timed_from(l: Option<Lyrics>, from: &str) -> Vec<LyricLine> {
    match l {
        Some(Lyrics::Timed { lines, from: f }) => {
            assert_eq!(f, from);
            assert!(!lines.is_empty());
            lines
        }
        other => panic!("not timed: {other:?}"),
    }
}

async fn slow(s: &MockServer, at: &str, body: String, delay: Duration) {
    Mock::given(path(at))
        .respond_with(ResponseTemplate::new(200).set_body_string(body).set_delay(delay))
        .mount(s)
        .await;
}

async fn count(s: &MockServer, at: &str) -> usize {
    s.received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == at)
        .count()
}

async fn ytm(s: &MockServer, android: Option<String>) {
    serve(s, "/youtubei/v1/next", fixture("lyr-ytm-next.json")).await;
    if let Some(a) = android {
        Mock::given(path("/youtubei/v1/browse"))
            .and(body_string_contains("ANDROID_MUSIC"))
            .respond_with(ResponseTemplate::new(200).set_body_string(a))
            .mount(s)
            .await;
    }
    Mock::given(path("/youtubei/v1/browse"))
        .and(body_string_contains("WEB_REMIX"))
        .respond_with(ResponseTemplate::new(200).set_body_string(fixture("lyr-ytm-browse-web.json")))
        .mount(s)
        .await;
}

#[tokio::test]
async fn youtube_music_timed() {
    let s = mock().await;
    ytm(&s, Some(fixture("lyr-ytm-browse-android.json"))).await;
    let lines = timed_from(providers(&s).youtube_music(&lucky()).await, YOUTUBE_MUSIC);
    assert_eq!(lines[0].text, "Like the legend of the phoenix, huh");
    assert_eq!(lines[0].at_ms, 31_480);
}

#[tokio::test]
async fn youtube_music_asks_the_android_app_way() {
    let s = mock().await;
    ytm(&s, Some(fixture("lyr-ytm-browse-android.json"))).await;
    providers(&s).youtube_music(&lucky()).await;
    let reqs = s.received_requests().await.unwrap();
    let android = reqs
        .iter()
        .find(|r| String::from_utf8_lossy(&r.body).contains("ANDROID_MUSIC"))
        .expect("an android browse");
    assert_eq!(
        android.headers.get("user-agent").unwrap().to_str().unwrap(),
        "com.google.android.apps.youtube.music/7.27.52 (Linux; U; Android 14) gzip"
    );
    assert!(String::from_utf8_lossy(&android.body).contains("MPLYt_dYXkoPsE0o6"));
}

#[tokio::test]
async fn youtube_music_without_timing_gives_the_web_text() {
    let s = mock().await;
    ytm(&s, None).await; // the android browse is unmatched: 404
    match providers(&s).youtube_music(&lucky()).await {
        Some(Lyrics::Plain(lines)) => assert_eq!(lines[0], "Like the legend of the phoenix"),
        other => panic!("not plain: {other:?}"),
    }
}

#[tokio::test]
async fn ytm_timing_past_the_end_is_plain() {
    let s = mock().await;
    ytm(&s, Some(fixture("lyr-ytm-browse-android.json"))).await;
    let mut short = lucky();
    short.duration_sec = 20; // the recorded lines run to about a minute: another cut
    match providers(&s).youtube_music(&short).await {
        Some(Lyrics::Plain(lines)) => assert_eq!(lines[0], "Like the legend of the phoenix, huh"),
        other => panic!("not plain: {other:?}"),
    }
}

#[tokio::test]
async fn kugou_karaoke() {
    let s = mock().await;
    serve(&s, "/search", fixture("lyr-kugou-search.json")).await;
    serve(&s, "/download", fixture("lyr-kugou-download-krc.json")).await;
    let lines = timed_from(providers(&s).kugou(&lucky()).await, KUGOU);
    assert!(!lines[0].words.is_empty());
}

#[tokio::test]
async fn kugou_asks_by_artist_dash_title_and_length() {
    let s = mock().await;
    serve(&s, "/search", fixture("lyr-kugou-search.json")).await;
    serve(&s, "/download", fixture("lyr-kugou-download-krc.json")).await;
    providers(&s).kugou(&lucky()).await;
    let reqs = s.received_requests().await.unwrap();
    let q = reqs[0].url.query().unwrap();
    assert!(
        q.contains("keyword=Daft+Punk+-+Get+Lucky") && q.contains("duration=369000"),
        "{q}"
    );
    let d = reqs
        .iter()
        .find(|r| r.url.path() == "/download")
        .unwrap()
        .url
        .query()
        .unwrap()
        .to_string();
    assert!(
        d.contains("fmt=krc") && d.contains("id=172586374") && d.contains("accesskey=9823B8F32F9B198CA02051E9A5D473A9")
    );
}

#[tokio::test]
async fn better_lyrics() {
    let s = mock().await;
    serve(&s, "/getLyrics", fixture("lyr-betterlyrics.json")).await;
    timed_from(providers(&s).better_lyrics(&lucky()).await, BETTER_LYRICS);
}

#[tokio::test]
async fn lrc_red() {
    let s = mock().await;
    serve(&s, "/search.json", fixture("lyr-lrcred-search.json")).await;
    serve(&s, "/s/USQX91300108.ttml", fixture("lyr-lrcred.ttml")).await;
    let lines = timed_from(providers(&s).lrc_red(&lucky()).await, LRC_RED);
    assert!(!lines[0].words.is_empty());
}

#[tokio::test]
async fn qq() {
    let s = mock().await;
    serve(&s, "/qq/getLyrics", fixture("lyr-qq.json")).await;
    let lines = timed_from(providers(&s).qq(&lucky()).await, PORTATO);
    assert_eq!(lines[0].text, "Like the legend of the phoenix");
}

#[tokio::test]
async fn simp_music() {
    let s = mock().await;
    serve(&s, "/v1/5NV6Rdv1a3I", fixture("lyr-simpmusic.json")).await;
    let lines = timed_from(providers(&s).simp_music(&lucky()).await, SIMPMUSIC);
    assert!(!lines[0].words.is_empty());
    let reqs = s.received_requests().await.unwrap();
    assert_eq!(reqs[0].headers.get("user-agent").unwrap(), "SimpMusicLyrics/1.0");
    assert_eq!(reqs[0].headers.get("accept").unwrap(), "application/json");
}

#[tokio::test]
async fn simpmusic_needs_a_youtube_id() {
    let s = mock().await;
    serve(&s, "/v1/local:x", fixture("lyr-simpmusic.json")).await;
    let mut local = lucky();
    local.id.0 = "local:x".into();
    assert_eq!(providers(&s).simp_music(&local).await, None);
    assert!(s.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn netease() {
    let s = mock().await;
    serve(&s, "/api/search/get", fixture("lyr-netease-search.json")).await;
    serve(&s, "/api/song/lyric", fixture("lyr-netease-lyric.json")).await;
    let lines = timed_from(providers(&s).netease(&lucky()).await, NETEASE);
    assert!(!lines[0].words.is_empty());
    let reqs = s.received_requests().await.unwrap();
    assert!(reqs[1].url.query().unwrap().contains("id=26349642"));
}

fn jwt(exp_s: i64) -> String {
    let e = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    format!(
        "{}.{}.sig",
        e.encode(r#"{"alg":"HS256"}"#),
        e.encode(format!(r#"{{"exp":{exp_s}}}"#))
    )
}

fn now_s() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

async fn deezer_server(exp_s: i64, lyrics: String) -> MockServer {
    let s = mock().await;
    serve(&s, "/search", fixture("lyr-deezer-search.json")).await;
    serve(&s, "/login/anonymous", format!(r#"{{"jwt":"{}"}}"#, jwt(exp_s))).await;
    Mock::given(method("POST"))
        .and(path("/api"))
        .respond_with(ResponseTemplate::new(200).set_body_string(lyrics))
        .mount(&s)
        .await;
    s
}

#[tokio::test]
async fn deezer() {
    let s = deezer_server(now_s() + 360, fixture("lyr-deezer-lyrics.json")).await;
    let lines = timed_from(providers(&s).deezer(&lucky()).await, DEEZER);
    assert_eq!(lines[0].text, "Like the legend of the phoenix");
    let reqs = s.received_requests().await.unwrap();
    let pipe = reqs.iter().find(|r| r.url.path() == "/api").unwrap();
    assert!(
        pipe.headers
            .get("authorization")
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("Bearer ")
    );
    assert!(String::from_utf8_lossy(&pipe.body).contains("trackId: \\\"67238735\\\""));
}

#[tokio::test]
async fn deezer_pass_reused_until_30s_before_expiry() {
    let s = deezer_server(now_s() + 360, fixture("lyr-deezer-lyrics.json")).await;
    let p = providers(&s);
    assert!(p.deezer(&lucky()).await.is_some());
    assert!(p.deezer(&lucky()).await.is_some());
    assert_eq!(count(&s, "/login/anonymous").await, 1);

    // a pass with under 30 s left is asked for again
    let s = deezer_server(now_s() + 20, fixture("lyr-deezer-lyrics.json")).await;
    let p = providers(&s);
    p.deezer(&lucky()).await;
    p.deezer(&lucky()).await;
    assert_eq!(count(&s, "/login/anonymous").await, 2);
}

#[tokio::test]
async fn deezer_pass_forgotten_after_errors() {
    let s = deezer_server(now_s() + 360, r#"{"errors":[{"message":"expired"}]}"#.into()).await;
    let p = providers(&s);
    assert_eq!(p.deezer(&lucky()).await, None);
    assert_eq!(p.deezer(&lucky()).await, None);
    assert_eq!(count(&s, "/login/anonymous").await, 2);
}

#[tokio::test]
async fn deezer_pass_forgotten_when_refused() {
    let s = mock().await;
    serve(&s, "/search", fixture("lyr-deezer-search.json")).await;
    serve(&s, "/login/anonymous", format!(r#"{{"jwt":"{}"}}"#, jwt(now_s() + 360))).await;
    Mock::given(path("/api"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&s)
        .await;
    let p = providers(&s);
    assert_eq!(p.deezer(&lucky()).await, None);
    assert_eq!(p.deezer(&lucky()).await, None);
    assert_eq!(count(&s, "/login/anonymous").await, 2);
}

#[tokio::test]
async fn lastwave() {
    let s = mock().await;
    serve(&s, "/v1/lyrics", fixture("lyr-lastwave.json")).await;
    timed_from(providers(&s).lastwave(&lucky()).await, LASTWAVE);
    let mut other = lucky();
    other.title = "Lose Yourself to Dance".into();
    assert_eq!(providers(&s).lastwave(&other).await, None);
}

#[tokio::test]
async fn unison() {
    let s = mock().await;
    serve(&s, "/lyrics", fixture("lyr-unison.json")).await;
    let lines = timed_from(providers(&s).unison(&lucky()).await, UNISON);
    assert_eq!(lines[0].at_ms, 31_310);
}

#[tokio::test]
async fn refused_is_a_miss() {
    let s = mock().await;
    for at in [
        "/search",
        "/search/get",
        "/api/search/get",
        "/getLyrics",
        "/lyrics",
        "/v1/lyrics",
        "/search.json",
    ] {
        Mock::given(path(at))
            .respond_with(ResponseTemplate::new(403))
            .mount(&s)
            .await;
    }
    let p = providers(&s);
    let song = lucky();
    assert_eq!(p.netease(&song).await, None);
    assert_eq!(p.better_lyrics(&song).await, None);
    assert_eq!(p.unison(&song).await, None);
    assert_eq!(p.lastwave(&song).await, None);
    assert_eq!(p.lrc_red(&song).await, None);
    assert_eq!(p.deezer(&song).await, None);
    assert_eq!(p.kugou(&song).await, None);
}

#[tokio::test]
async fn time_budget_is_four_seconds() {
    // the second request answers only after the 4 s are gone
    let s2 = mock().await;
    serve(&s2, "/youtubei/v1/next", fixture("lyr-ytm-next.json")).await;
    slow(
        &s2,
        "/youtubei/v1/browse",
        fixture("lyr-ytm-browse-android.json"),
        Duration::from_secs(5),
    )
    .await;
    let t = Instant::now();
    assert_eq!(providers(&s2).youtube_music(&lucky()).await, None);
    assert!(t.elapsed() < Duration::from_millis(4_600), "{:?}", t.elapsed());

    // KuGou gets 5 s: an answer after 4.4 s still counts
    let k = mock().await;
    slow(
        &k,
        "/search",
        fixture("lyr-kugou-search.json"),
        Duration::from_millis(4_400),
    )
    .await;
    serve(&k, "/download", fixture("lyr-kugou-download-krc.json")).await;
    timed_from(providers(&k).kugou(&lucky()).await, KUGOU);
}

#[tokio::test]
async fn lrclib_exact() {
    let s = mock().await;
    serve(&s, "/api/get", fixture("lyr-lrclib-get.json")).await;
    let lines = timed_from(providers(&s).lrclib(&lucky()).await.unwrap(), LRCLIB);
    assert!(lines.len() > 20);
}

#[tokio::test]
async fn lrclib_searches_when_there_is_no_exact_record() {
    let s = mock().await;
    Mock::given(path("/api/get"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&s)
        .await;
    serve(&s, "/api/search", fixture("lyr-lrclib-search.json")).await;
    timed_from(providers(&s).lrclib(&lucky()).await.unwrap(), LRCLIB);
    let reqs = s.received_requests().await.unwrap();
    assert!(reqs[1].url.query().unwrap().contains("artist_name=Daft+Punk"));
}

#[tokio::test]
async fn lrclib_tries_three_times_on_503() {
    let s = mock().await;
    Mock::given(path("/api/get"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(2)
        .mount(&s)
        .await;
    serve(&s, "/api/get", fixture("lyr-lrclib-get.json")).await;
    let t = Instant::now();
    timed_from(providers(&s).lrclib(&lucky()).await.unwrap(), LRCLIB);
    // 1 s after the first failure, 2 s after the second
    assert!(t.elapsed() >= Duration::from_secs(3), "{:?}", t.elapsed());
    assert!(t.elapsed() < Duration::from_millis(3_900), "{:?}", t.elapsed());
    assert_eq!(count(&s, "/api/get").await, 3);
}

#[tokio::test]
async fn lrclib_gives_up_after_three_failures() {
    let s = mock().await;
    Mock::given(path("/api/get"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&s)
        .await;
    assert!(providers(&s).lrclib(&lucky()).await.is_err());
    assert_eq!(count(&s, "/api/get").await, 3);
}

#[tokio::test]
async fn lrclib_instrumental_is_no_lyrics() {
    let s = mock().await;
    serve(
        &s,
        "/api/get",
        r#"{"instrumental":true,"syncedLyrics":null,"plainLyrics":null}"#,
    )
    .await;
    serve(&s, "/api/search", fixture("lyr-lrclib-search.json")).await;
    assert_eq!(providers(&s).lrclib(&lucky()).await.unwrap(), None);
    assert_eq!(count(&s, "/api/search").await, 0);
}

#[tokio::test]
async fn lrclib_last_try_is_a_title_search() {
    let s = mock().await;
    Mock::given(path("/api/get"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&s)
        .await;
    // asked with the artist: nothing; asked by title alone: this record
    Mock::given(path("/api/search"))
        .and(wiremock::matchers::query_param("artist_name", "Nella Kharisma Music"))
        .respond_with(ResponseTemplate::new(200).set_body_string("[]"))
        .mount(&s)
        .await;
    serve(&s, "/api/search", fixture("lyr-lrclib-search.json")).await;
    let mut ours = lucky();
    ours.artist = "Daft Punk Music".into();
    ours.title = "Get Lucky".into();
    let mut by_channel = ours.clone();
    by_channel.artist = "Nella Kharisma Music".into();
    // no artist word in common: still no lyrics
    assert_eq!(providers(&s).lrclib(&by_channel).await.unwrap(), None);
    timed_from(providers(&s).lrclib(&ours).await.unwrap(), LRCLIB);
}
