mod common;
use common::{mock, song};
use sources::{Bases, LyricsLookup, SmartAnswer, SourceSettings, Sources, SourcesConfig, Streams};
use tokio::sync::{mpsc, watch};
use wiremock::matchers::method;
use wiremock::{Mock, ResponseTemplate};

fn at(uri: &str) -> Bases {
    let u = || uri.to_string();
    Bases {
        yt_music: u(),
        yt_www: u(),
        monochrome: u(),
        jiosaavn: u(),
        autoeq: u(),
        musicbrainz: u(),
        sponsorblock: u(),
        share: u(),
        releases_url: u(),
        radio_servers: Some(vec![u()]),
        ..Bases::default()
    }
}

fn build(bases: Bases, s: SourceSettings) -> (Sources, watch::Sender<SourceSettings>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let cfg = SourcesConfig {
        app_version: "2.0.0".into(),
        data_dir: dir.path().join("data"),
        cache_dir: dir.path().join("cache"),
    };
    let (tx, rx) = watch::channel(s);
    let (better, _) = mpsc::unbounded_channel();
    (Sources::with_bases(cfg, bases, rx, better), tx, dir)
}

#[tokio::test]
async fn builds_and_follows_settings() {
    let s = mock().await;
    let (src, tx, _d) = build(at(&s.uri()), SourceSettings::default());
    assert_eq!(src.streams.best_rank(), 1);
    tx.send(SourceSettings {
        monochrome: true,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(src.streams.best_rank(), 3);
    tx.send(SourceSettings {
        lyrics_off: ["LRCLIB".to_string()].into(),
        ..Default::default()
    })
    .unwrap();
    let all = sources::LYRICS_SOURCES.len();
    assert!(src.lyrics.enabled_sources().len() < all);
    assert!(!src.lyrics.enabled_sources().contains(&"LRCLIB"));
}

#[tokio::test]
async fn sources_smart_trim_uses_its_base() {
    let s = mock().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"[{"videoID":"abc","segments":[{"segment":[0,13.223],"category":"music_offtopic","actionType":"skip","videoDuration":252}]}]"#,
        ))
        .expect(1..)
        .mount(&s)
        .await;
    let (src, _tx, _d) = build(at(&s.uri()), SourceSettings::default());
    let got = src.smart_trim(&song("abc", "T", "A", 252)).await;
    assert!(matches!(got, Some(SmartAnswer::Trim(_))), "{got:?}");
}
