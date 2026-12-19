mod common;
use common::{mock, song};
use model::Trim;
use sources::{Http, Segment, SmartAnswer, look_up_smart_trim, parse_segments, smart_trim_of};
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, ResponseTemplate};

const LEN: i64 = 252_000;

fn seg(start_ms: i64, end_ms: i64, video_ms: i64) -> Segment {
    Segment {
        start_ms,
        end_ms,
        video_ms,
    }
}

#[test]
fn talk_at_start_and_end_becomes_the_trim() {
    let t = smart_trim_of(&[seg(0, 4_013, LEN), seg(222_313, 252_241, LEN)], LEN);
    assert_eq!(
        t,
        Some(Trim {
            start_ms: 4_013,
            end_ms: Some(222_313)
        })
    );
}

#[test]
fn only_the_start_or_only_the_end() {
    assert_eq!(
        smart_trim_of(&[seg(0, 13_223, 0)], LEN),
        Some(Trim {
            start_ms: 13_223,
            end_ms: None
        })
    );
    assert_eq!(
        smart_trim_of(&[seg(240_000, 251_500, 0)], LEN),
        Some(Trim {
            start_ms: 0,
            end_ms: Some(240_000)
        })
    );
}

#[test]
fn middle_parts_and_other_cuts_are_ignored() {
    assert_eq!(smart_trim_of(&[seg(40_694, 47_133, LEN)], LEN), None);
    assert_eq!(smart_trim_of(&[seg(0, 20_000, LEN + 60_000)], LEN), None);
}

#[test]
fn too_little_left_is_no_trim() {
    assert_eq!(smart_trim_of(&[seg(0, 245_000, 0)], LEN), None);
    assert_eq!(smart_trim_of(&[seg(0, 10_000, 0)], 0), None);
}

const JSON: &str = r#"[
    {"videoID":"other","segments":[{"segment":[0,30],"category":"music_offtopic","actionType":"skip","videoDuration":200}]},
    {"videoID":"9bZkp7q19f0","segments":[
        {"segment":[0,4.013],"UUID":"a","category":"music_offtopic","actionType":"skip","videoDuration":252.241},
        {"segment":[222.313,252.241],"UUID":"b","category":"music_offtopic","actionType":"skip","videoDuration":0},
        {"segment":[5,6],"UUID":"d","category":"music_offtopic","actionType":"mute","videoDuration":0},
        {"segment":[10,20],"UUID":"c","category":"sponsor","actionType":"skip","videoDuration":252.241}
    ]}
]"#;

#[test]
fn reads_only_this_videos_non_music_parts() {
    assert_eq!(
        parse_segments(JSON, "9bZkp7q19f0").unwrap(),
        vec![seg(0, 4_013, 252_241), seg(222_313, 252_241, 0)]
    );
    assert_eq!(parse_segments(JSON, "missing").unwrap(), vec![]);
    assert!(parse_segments("nope", "x").is_err());
}

fn http() -> Http {
    Http::new("test")
}

#[tokio::test]
async fn only_hash_prefix_is_sent() {
    let s = mock().await;
    // sha256("abc") = ba7816bf...
    Mock::given(method("GET"))
        .and(path("/api/skipSegments/ba78"))
        .and(query_param("categories", "[\"music_offtopic\"]"))
        .and(header("User-Agent", "Spotifry (personal music player)"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"[{"videoID":"abc","segments":[{"segment":[0,13.223],"category":"music_offtopic","actionType":"skip","videoDuration":252}]}]"#,
        ))
        .expect(1)
        .mount(&s)
        .await;
    let a = look_up_smart_trim(&http(), &s.uri(), &song("abc", "A", "B", 252)).await;
    assert_eq!(
        a,
        Some(SmartAnswer::Trim(Trim {
            start_ms: 13_223,
            end_ms: None
        }))
    );
}

#[tokio::test]
async fn not_found_is_nothing() {
    let s = mock().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&s)
        .await;
    let a = look_up_smart_trim(&http(), &s.uri(), &song("abc", "A", "B", 252)).await;
    assert_eq!(a, Some(SmartAnswer::Nothing));
}

#[tokio::test]
async fn server_error_is_none() {
    let s = mock().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&s)
        .await;
    assert_eq!(
        look_up_smart_trim(&http(), &s.uri(), &song("abc", "A", "B", 252)).await,
        None
    );
}

#[tokio::test]
async fn local_or_zero_length_not_asked() {
    let s = mock().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&s)
        .await;
    assert_eq!(
        look_up_smart_trim(&http(), &s.uri(), &song("local:1", "A", "B", 252)).await,
        None
    );
    assert_eq!(
        look_up_smart_trim(&http(), &s.uri(), &song("abc", "A", "B", 0)).await,
        None
    );
}
