mod common;
use common::song;
use model::Song;
use sources::lyrics::*;
use sources::{Catalog, FakeSources, LyricsLookup, SourceError, SourceSettings, Track};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

#[derive(Default)]
struct Stub {
    answers: HashMap<&'static str, Lyrics>,
    lrclib: Option<Lyrics>,
    lrclib_down: bool,
    asked: Mutex<Vec<(String, String)>>,
}

#[async_trait::async_trait]
impl LyricsProviders for Stub {
    async fn ask(&self, source: &str, song: &Song) -> Option<Lyrics> {
        self.asked.lock().unwrap().push((source.into(), song.title.clone()));
        self.answers.get(source).cloned()
    }
    async fn lrclib(&self, song: &Song) -> sources::Result<Option<Lyrics>> {
        self.asked.lock().unwrap().push((LRCLIB.into(), song.title.clone()));
        if self.lrclib_down {
            return Err(SourceError::Network("LRCLIB".into()));
        }
        Ok(self.lrclib.clone())
    }
}

fn timed(from: &str) -> Lyrics {
    Lyrics::Timed {
        lines: vec![LyricLine::line(1000, "la")],
        from: from.into(),
    }
}

fn word_timed(from: &str) -> Lyrics {
    let w = LyricWord {
        start_ms: 0,
        end_ms: 5,
        text: "la".into(),
    };
    Lyrics::Timed {
        lines: vec![LyricLine {
            at_ms: 0,
            text: "la".into(),
            words: vec![w],
        }],
        from: from.into(),
    }
}

fn plain(t: &str) -> Lyrics {
    Lyrics::Plain(vec![t.into()])
}

fn service(stub: Stub, tracks: Vec<Track>, off: &[&str]) -> (LyricsService, Arc<Stub>) {
    service_ordered(stub, tracks, off, &[])
}

fn service_ordered(stub: Stub, tracks: Vec<Track>, off: &[&str], order: &[&str]) -> (LyricsService, Arc<Stub>) {
    let stub = Arc::new(stub);
    let mut fake = FakeSources::default();
    fake.tracks = tracks;
    let catalog: Arc<dyn Catalog> = Arc::new(fake);
    let s = SourceSettings {
        lyrics_off: off.iter().map(|s| s.to_string()).collect(),
        lyrics_order: order.iter().map(|s| s.to_string()).collect(),
        ..Default::default()
    };
    let (_tx, rx) = watch::channel(s);
    (LyricsService::new(stub.clone(), catalog, rx), stub)
}

fn from_of(l: Option<Lyrics>) -> String {
    match l {
        Some(Lyrics::Timed { from, .. }) => from,
        other => format!("{other:?}"),
    }
}

fn s() -> Song {
    song("5NV6Rdv1a3I", "Get Lucky", "Daft Punk", 369)
}

#[tokio::test]
async fn word_by_word_first_by_default() {
    let mut st = Stub::default();
    st.answers.insert(BETTER_LYRICS, word_timed(BETTER_LYRICS));
    st.answers.insert(YOUTUBE_MUSIC, timed(YOUTUBE_MUSIC));
    let (svc, _) = service(st, vec![], &[]);
    assert_eq!(from_of(svc.get(&s(), None).await.unwrap()), BETTER_LYRICS);
}

#[tokio::test]
async fn saved_order_wins() {
    let mut st = Stub::default();
    st.answers.insert(BETTER_LYRICS, word_timed(BETTER_LYRICS));
    st.answers.insert(KUGOU, timed(KUGOU));
    st.answers.insert(NETEASE, plain("x"));
    let (svc, _) = service_ordered(st, vec![], &[], &[NETEASE, KUGOU]);
    // a plain answer earlier in the order still loses to a timed one
    assert_eq!(from_of(svc.get(&s(), None).await.unwrap()), KUGOU);
    assert_eq!(svc.enabled_sources()[..2], [NETEASE, KUGOU]);
}

#[tokio::test]
async fn word_timed_beats_line_timed() {
    let mut st = Stub::default();
    st.answers.insert(KUGOU, timed(KUGOU));
    st.answers.insert(UNISON, word_timed(UNISON));
    let (svc, _) = service(st, vec![], &[]);
    assert_eq!(from_of(svc.get(&s(), None).await.unwrap()), UNISON);
}

#[tokio::test]
async fn earlier_source_wins_within_a_kind() {
    let mut st = Stub::default();
    st.answers.insert(NETEASE, timed(NETEASE));
    st.answers.insert(LRC_RED, timed(LRC_RED));
    let (svc, _) = service(st, vec![], &[]);
    assert_eq!(from_of(svc.get(&s(), None).await.unwrap()), LRC_RED);
}

#[tokio::test]
async fn lrclib_only_when_nothing_timed() {
    let st = Stub {
        lrclib: Some(timed(LRCLIB)),
        ..Default::default()
    };
    let (svc, stub) = service(st, vec![], &[]);
    assert_eq!(from_of(svc.get(&s(), None).await.unwrap()), LRCLIB);
    drop(stub);
    let mut st = Stub {
        lrclib: Some(timed(LRCLIB)),
        ..Default::default()
    };
    st.answers.insert(DEEZER, timed(DEEZER));
    let (svc, stub) = service(st, vec![], &[]);
    assert_eq!(from_of(svc.get(&s(), None).await.unwrap()), DEEZER);
    assert!(stub.asked.lock().unwrap().iter().all(|(n, _)| n != LRCLIB));
}

#[tokio::test]
async fn off_sources_are_not_asked() {
    let (svc, stub) = service(Stub::default(), vec![], &[KUGOU, LRCLIB]);
    assert_eq!(svc.get(&s(), None).await.unwrap(), None);
    let asked = stub.asked.lock().unwrap();
    assert!(asked.iter().all(|(n, _)| n != KUGOU && n != LRCLIB));
    assert_eq!(asked.len(), 9);
    assert!(!svc.enabled_sources().contains(&KUGOU));
    assert_eq!(svc.enabled_sources().len(), 9);
}

#[tokio::test]
async fn second_naming_skips_ytm() {
    let song = song("5NV6Rdv1a3I", "Daft Punk - Get Lucky", "Some Channel", 369);
    let (svc, stub) = service(Stub::default(), vec![], &[]);
    assert_eq!(svc.get(&song, None).await.unwrap(), None);
    let asked = stub.asked.lock().unwrap();
    let ytm: Vec<_> = asked.iter().filter(|(n, _)| n == YOUTUBE_MUSIC).collect();
    assert_eq!(ytm.len(), 1);
    assert_eq!(asked.iter().filter(|(n, _)| n == KUGOU).count(), 2);
    assert!(asked.iter().any(|(n, t)| n == KUGOU && t == "Get Lucky"));
}

#[tokio::test]
async fn slowed_upload_gets_original_untimed() {
    let mut st = Stub::default();
    st.answers.insert(KUGOU, timed(KUGOU));
    let original = Track {
        song: song("orig", "Get Lucky", "Daft Punk", 369),
        album: None,
        is_video: false,
    };
    let (svc, stub) = service(st, vec![original], &[]);
    let slowed = song("slow", "Get Lucky (Slowed + Reverb)", "Daft Punk", 400);
    assert_eq!(svc.get(&slowed, None).await.unwrap(), Some(plain("la")));
    assert!(stub.asked.lock().unwrap().iter().all(|(_, t)| t == "Get Lucky"));
    // no original found: no lyrics
    let (svc, _) = service(Stub::default(), vec![], &[]);
    assert_eq!(svc.get(&slowed, None).await.unwrap(), None);
}

#[tokio::test]
async fn pick_used_when_it_has_lyrics_else_best() {
    let mut st = Stub::default();
    st.answers.insert(KUGOU, timed(KUGOU));
    st.answers.insert(UNISON, plain("u"));
    let (svc, _) = service(st, vec![], &[]);
    assert_eq!(svc.get(&s(), Some(UNISON)).await.unwrap(), Some(plain("u")));
    assert_eq!(from_of(svc.get(&s(), Some(NETEASE)).await.unwrap()), KUGOU);
}

#[tokio::test]
async fn answers_kept_for_the_run() {
    let mut st = Stub::default();
    st.answers.insert(KUGOU, timed(KUGOU));
    let (svc, stub) = service(st, vec![], &[]);
    svc.get(&s(), None).await.unwrap();
    let n = stub.asked.lock().unwrap().len();
    svc.get(&s(), None).await.unwrap();
    assert_eq!(stub.asked.lock().unwrap().len(), n);
    svc.from_source(&s(), KUGOU).await;
    let n = stub.asked.lock().unwrap().len();
    svc.from_source(&s(), KUGOU).await;
    assert_eq!(stub.asked.lock().unwrap().len(), n);
}

#[tokio::test]
async fn lrclib_offline_with_nothing_else_is_error() {
    let st = Stub {
        lrclib_down: true,
        ..Default::default()
    };
    let (svc, _) = service(st, vec![], &[]);
    assert!(svc.get(&s(), None).await.is_err());
    let mut st = Stub {
        lrclib_down: true,
        ..Default::default()
    };
    st.answers.insert(UNISON, plain("u"));
    let (svc, _) = service(st, vec![], &[]);
    assert_eq!(svc.get(&s(), None).await.unwrap(), Some(plain("u")));
}

#[test]
fn shift() {
    assert_eq!(nudge_shift(4_950, 100), 5_000);
    assert_eq!(nudge_shift(-5_000, -100), -5_000);
    assert_eq!(shift_label(0), "Lyrics on time");
    assert_eq!(shift_label(300), "Lyrics 0.3 s earlier");
    assert_eq!(shift_label(-1200), "Lyrics 1.2 s later");
    assert_eq!(SHIFT_STEP_MS, 100);
}
