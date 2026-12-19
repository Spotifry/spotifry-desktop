mod common;
use common::{fixture, mock, song};
use serde_json::{Value, json};
use sources::youtube::{YouTube, copy_of, looks_like_video, song_query, song_version_of};
use sources::{Catalog, Http, SourceError, Track};
use std::sync::Arc;
use std::time::Duration;
use wiremock::matchers::{body_partial_json, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn track(id: &str, title: &str, artist: &str, sec: u32) -> Track {
    Track {
        song: song(id, title, artist, sec),
        album: None,
        is_video: false,
    }
}

fn yt(s: &MockServer, dir: &std::path::Path) -> Arc<YouTube> {
    YouTube::new(Http::new("test"), &s.uri(), &s.uri(), dir)
}

fn clock(sec: u32) -> String {
    format!("{}:{:02}", sec / 60, sec % 60)
}

/// A `search` answer holding these songs: (id, title, artist, seconds).
fn search_answer(rows: &[(&str, &str, &str, u32)]) -> Value {
    let rows: Vec<Value> = rows
        .iter()
        .map(|(id, title, artist, sec)| {
            json!({"musicResponsiveListItemRenderer": {
            "playlistItemData": {"videoId": id},
            "flexColumns": [
                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": title}]}}},
                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [
                    {"text": artist}, {"text": " • "}, {"text": clock(*sec)}]}}},
            ]}})
        })
        .collect();
    json!({"contents": {"tabbedSearchResultsRenderer": {"tabs": [{"tabRenderer": {"content": {"sectionListRenderer": {
        "contents": [{"musicShelfRenderer": {"contents": rows}}]}}}}]}}})
}

/// A `next` answer with these songs in the queue.
fn next_answer(rows: &[(&str, &str, &str, u32)]) -> Value {
    let rows: Vec<Value> = rows
        .iter()
        .map(|(id, title, artist, sec)| {
            json!({"playlistPanelVideoRenderer": {
                "videoId": id,
                "title": {"runs": [{"text": title}]},
                "longBylineText": {"runs": [{"text": artist}, {"text": " • "}, {"text": "1M views"}]},
                "lengthText": {"runs": [{"text": clock(*sec)}]},
                "thumbnail": {"thumbnails": [{"url": "https://t/a"}]}}})
        })
        .collect();
    json!({"contents": {"singleColumnMusicWatchNextResultsRenderer": {"tabbedRenderer": {
        "watchNextTabbedResultsRenderer": {"tabs": [{"tabRenderer": {"content": {"musicQueueRenderer": {"content": {
            "playlistPanelRenderer": {"contents": rows}}}}}}]}}}}})
}

async fn answer(s: &MockServer, endpoint: &str, body: Value) {
    Mock::given(method("POST"))
        .and(path(format!("/youtubei/v1/{endpoint}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(s)
        .await;
}

async fn search_for(s: &MockServer, query: &str, body: Value, delay: Duration) {
    Mock::given(method("POST"))
        .and(path("/youtubei/v1/search"))
        .and(body_partial_json(json!({"query": query})))
        .respond_with(ResponseTemplate::new(200).set_body_json(body).set_delay(delay))
        .mount(s)
        .await;
}

fn has_list(r: &Request) -> bool {
    String::from_utf8_lossy(&r.body).contains("playlistId")
}

#[test]
fn copy_of_takes_another_upload_of_the_same_song() {
    let me = song("dead", "Cynical", "blink-182", 200);
    let results = [
        track("dead", "Cynical", "blink-182", 200),
        track("other", "Cynical (Live)", "blink-182", 200),
        track("good", "cynical", "blink-182", 202),
    ];
    assert_eq!(copy_of(&me, &results).unwrap().id.0, "good");
    let results = [
        track("dead", "Cynical", "blink-182", 200),
        track("long", "Cynical", "blink-182", 260),
    ];
    assert!(copy_of(&me, &results).is_none());
    // a cover with the same title and nearly the same length is another artist's song
    let me = song("QoBbN7YlRQk", "Angels Like You", "Miley Cyrus", 197);
    let results = [
        track("QoBbN7YlRQk", "Angels Like You", "Miley Cyrus", 197),
        track("Jlpckw5riT8", "Angels Like You", "Hevin Rick", 194),
        track("topic", "Angels Like You", "Miley Cyrus - Topic", 196),
    ];
    assert_eq!(copy_of(&me, &results).unwrap().id.0, "topic");
    let me = song("dead", "Kick", "U2", 200);
    assert_eq!(copy_of(&me, &[track("ok", "Kick", "u2", 201)]).unwrap().id.0, "ok");
    assert!(copy_of(&me, &[track("no", "Kick", "UB40", 201)]).is_none());
}

const VIDEO: (&str, &str, &str, u32) = (
    "fKVgm3_x-OI",
    "Denny Caknan X Happy Asmara - SATRU (Official Music Video)",
    "DENNY CAKNAN",
    332,
);

#[test]
fn song_version_rules() {
    let video = song(VIDEO.0, VIDEO.1, VIDEO.2, VIDEO.3);
    assert!(looks_like_video(&video));
    assert!(!looks_like_video(&song(
        "a",
        "Satru (feat. Happy Asmara)",
        "Denny Caknan",
        311
    )));
    assert!(!looks_like_video(&song(
        "b",
        "Kartonyono Medot Janji",
        "Denny Caknan - Topic",
        290
    )));
    assert!(!looks_like_video(&song("local:x", "A - B", "C", 100)));
    assert_eq!(song_query(&video), "DENNY CAKNAN SATRU");
    let results = [
        track("s2", "Satru 2", "Denny Caknan, Happy Asmara", 289),
        track("s1", "Satru (feat. Happy Asmara)", "Denny Caknan", 311),
    ];
    assert_eq!(song_version_of(&video, &results).unwrap().id.0, "s1");
    assert!(song_version_of(&video, &[track("x", "Satru", "Someone Else", 300)]).is_none());
}

#[tokio::test]
async fn related_uses_the_mix() {
    let s = mock().await;
    answer(&s, "next", serde_json::from_str(&fixture("yt-next-mix.json")).unwrap()).await;
    let dir = tempfile::tempdir().unwrap();
    let songs = yt(&s, dir.path())
        .related(&song("fKVgm3_x-OI", "x", "y", 300))
        .await
        .unwrap();
    assert!(songs.len() > 10);
    assert!(songs.iter().all(|x| x.id.0 != "fKVgm3_x-OI"));
    let body: Value = serde_json::from_slice(&s.received_requests().await.unwrap()[0].body).unwrap();
    assert_eq!(body["playlistId"], "RDAMVMfKVgm3_x-OI");
    assert_eq!(body["videoId"], "fKVgm3_x-OI");
}

#[tokio::test]
async fn related_falls_back_when_mix_is_one_song() {
    let s = mock().await;
    Mock::given(path("/youtubei/v1/next"))
        .and(has_list)
        .respond_with(ResponseTemplate::new(200).set_body_json(next_answer(&[("seed0000001", "A", "B", 100)])))
        .mount(&s)
        .await;
    answer(
        &s,
        "next",
        next_answer(&[("seed0000001", "A", "B", 100), ("other000001", "C", "D", 120)]),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let songs = yt(&s, dir.path())
        .related(&song("seed0000001", "A", "B", 100))
        .await
        .unwrap();
    assert_eq!(
        songs.iter().map(|x| x.id.0.as_str()).collect::<Vec<_>>(),
        ["other000001"]
    );
    assert_eq!(s.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn related_of_the_real_plain_answer_is_empty() {
    let s = mock().await;
    answer(
        &s,
        "next",
        serde_json::from_str(&fixture("yt-next-plain.json")).unwrap(),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let songs = yt(&s, dir.path())
        .related(&song("fKVgm3_x-OI", "x", "y", 300))
        .await
        .unwrap();
    assert!(songs.is_empty());
}

#[tokio::test]
async fn local_song_finds_itself_first() {
    let s = mock().await;
    search_for(
        &s,
        "Mine Me",
        search_answer(&[("hit00000001", "Mine", "Me", 200)]),
        Duration::ZERO,
    )
    .await;
    answer(
        &s,
        "next",
        next_answer(&[("hit00000001", "Mine", "Me", 200), ("rel00000001", "Rel", "Art", 210)]),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let songs = yt(&s, dir.path())
        .related(&song("local:/m/a.mp3", "Mine", "Me", 200))
        .await
        .unwrap();
    assert_eq!(
        songs.iter().map(|x| x.id.0.as_str()).collect::<Vec<_>>(),
        ["rel00000001"]
    );
    let reqs = s.received_requests().await.unwrap();
    let last: Value = serde_json::from_slice(&reqs.last().unwrap().body).unwrap();
    assert_eq!(last["videoId"], "hit00000001");
}

#[tokio::test]
async fn videos_are_swapped_for_songs() {
    let s = mock().await;
    answer(
        &s,
        "next",
        next_answer(&[
            ("seed0000001", "Seed", "Art", 200),
            (VIDEO.0, VIDEO.1, VIDEO.2, VIDEO.3),
            ("plain000001", "Plain", "Art", 200),
        ]),
    )
    .await;
    search_for(
        &s,
        "DENNY CAKNAN SATRU",
        search_answer(&[("satru000001", "Satru (feat. Happy Asmara)", "Denny Caknan", 311)]),
        Duration::ZERO,
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let songs = yt(&s, dir.path())
        .related(&song("seed0000001", "Seed", "Art", 200))
        .await
        .unwrap();
    assert_eq!(
        songs.iter().map(|x| x.id.0.as_str()).collect::<Vec<_>>(),
        ["satru000001", "plain000001"]
    );
}

#[tokio::test]
async fn a_slow_song_search_keeps_the_video() {
    let s = mock().await;
    answer(
        &s,
        "next",
        next_answer(&[
            ("seed0000001", "Seed", "Art", 200),
            (VIDEO.0, VIDEO.1, VIDEO.2, VIDEO.3),
        ]),
    )
    .await;
    search_for(
        &s,
        "DENNY CAKNAN SATRU",
        search_answer(&[("satru000001", "Satru (feat. Happy Asmara)", "Denny Caknan", 311)]),
        Duration::from_secs(5),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let songs = yt(&s, dir.path())
        .related(&song("seed0000001", "Seed", "Art", 200))
        .await
        .unwrap();
    assert_eq!(songs.iter().map(|x| x.id.0.as_str()).collect::<Vec<_>>(), [VIDEO.0]);
}

fn playable(url: &str) -> Value {
    json!({"playabilityStatus": {"status": "OK"}, "streamingData": {"adaptiveFormats": [
        {"mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "averageBitrate": 128000, "bitrate": 129000, "url": url}]}})
}

fn refused() -> Value {
    json!({"playabilityStatus": {"status": "ERROR", "reason": "Video unavailable"}})
}

async fn player(s: &MockServer, id: &str, body: Value) {
    Mock::given(method("POST"))
        .and(path("/youtubei/v1/player"))
        .and(body_partial_json(json!({"videoId": id})))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(s)
        .await;
}

/// A fake yt-dlp in `<dir>/bin` that counts its runs in `<dir>/runs`.
#[cfg(unix)]
fn fake_ytdlp(dir: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir(dir.join("bin")).unwrap();
    let p = dir.join("bin/yt-dlp");
    let body = format!(
        "#!/bin/sh\necho x >> '{}/runs'\necho '{{\"url\":\"https://r.example/dlp\",\"ext\":\"m4a\"}}'\n",
        dir.display()
    );
    std::fs::write(&p, body).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
fn runs(dir: &std::path::Path) -> usize {
    std::fs::read_to_string(dir.join("runs")).map_or(0, |t| t.lines().count())
}

#[cfg(unix)]
#[tokio::test]
async fn falls_back_to_ytdlp() {
    let s = mock().await;
    player(&s, "AAAAAAAAAAA", refused()).await;
    let dir = tempfile::tempdir().unwrap();
    fake_ytdlp(dir.path());
    let st = yt(&s, dir.path())
        .resolve(&song("AAAAAAAAAAA", "T", "A", 100), false)
        .await
        .unwrap();
    assert_eq!(st.url, "https://r.example/dlp");
    assert_eq!(runs(dir.path()), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn resolve_chain_order() {
    let s = mock().await;
    player(&s, "AAAAAAAAAAA", playable("https://x/direct")).await;
    player(&s, "BBBBBBBBBBB", refused()).await;
    let dir = tempfile::tempdir().unwrap();
    fake_ytdlp(dir.path());
    let yt = yt(&s, dir.path());
    // the first Ok wins: yt-dlp is not asked
    let st = yt.resolve(&song("AAAAAAAAAAA", "T", "A", 100), false).await.unwrap();
    assert_eq!(st.url, "https://x/direct");
    assert_eq!(runs(dir.path()), 0);
    // direct fails, the ciphered step gives nothing, yt-dlp answers once
    let st = yt.resolve(&song("BBBBBBBBBBB", "T", "A", 100), false).await.unwrap();
    assert_eq!(st.url, "https://r.example/dlp");
    assert_eq!(runs(dir.path()), 1);
}

#[tokio::test]
async fn no_ytdlp_is_no_audio() {
    let s = mock().await;
    player(&s, "AAAAAAAAAAA", refused()).await;
    let dir = tempfile::tempdir().unwrap();
    // PATH may hold a real yt-dlp; the empty data dir alone cannot make this fail, so only check the error kind when none is found
    if sources::youtube::ytdlp::find_ytdlp(dir.path()).is_none() {
        let e = yt(&s, dir.path())
            .resolve(&song("AAAAAAAAAAA", "T", "A", 100), false)
            .await
            .unwrap_err();
        assert!(matches!(e, SourceError::NoAudio(_)));
    }
}

#[tokio::test]
async fn removed_video_swapped_for_copy() {
    let s = mock().await;
    player(&s, "AAAAAAAAAAA", refused()).await;
    player(&s, "BBBBBBBBBBB", playable("https://x/copy")).await;
    search_for(
        &s,
        "Cynical blink-182",
        search_answer(&[("BBBBBBBBBBB", "Cynical", "blink-182", 202)]),
        Duration::ZERO,
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let me = song("AAAAAAAAAAA", "Cynical", "blink-182", 200);
    // an own yt-dlp copy would answer for A before the swap; none sits in this data dir
    if sources::youtube::ytdlp::find_ytdlp(dir.path()).is_none() {
        let st = yt(&s, dir.path()).resolve(&me, false).await.unwrap();
        assert_eq!(st.url, "https://x/copy");
    }
}

#[tokio::test]
async fn local_and_odd_ids_never_resolve() {
    let s = mock().await;
    let dir = tempfile::tempdir().unwrap();
    let yt = yt(&s, dir.path());
    let e = yt.resolve(&song("local:/a.mp3", "T", "A", 1), false).await.unwrap_err();
    assert_eq!(e, SourceError::NotNetwork);
    let e = yt.resolve(&song("radio:abc", "T", "A", 1), false).await.unwrap_err();
    assert!(matches!(e, SourceError::NoAudio(_)));
    assert!(s.received_requests().await.unwrap().is_empty());
}
