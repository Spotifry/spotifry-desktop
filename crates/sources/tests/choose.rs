mod common;

use common::song;
use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use model::{Song, Stream};
use sources::SourceSettings;
use sources::choose::{
    ChoosingSource, LosslessList, OrderedRace, SaavnAsk, YouTubeAsk, add_on_label, is_add_on_origin, origin_name,
    quality_rank,
};
use sources::lossless::Lossless;
use sources::{Result, SourceError};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, advance, sleep};

fn copy(name: &str) -> Stream {
    Stream {
        url: format!("https://{name}/x.flac"),
        mime: "audio/flac".into(),
        bitrate: Some(900),
        sample_rate: None,
        headers: vec![],
        origin: format!("addon-{name}"),
        expires_at: None,
    }
}

fn yt_stream() -> Stream {
    Stream {
        url: "https://yt/x".into(),
        mime: "audio/webm".into(),
        bitrate: Some(160),
        sample_rate: None,
        headers: vec![],
        origin: "youtube".into(),
        expires_at: None,
    }
}

fn aac() -> Stream {
    Stream {
        url: "https://jio/x".into(),
        mime: "audio/mp4".into(),
        bitrate: Some(320),
        sample_rate: None,
        headers: vec![],
        origin: "saavn".into(),
        expires_at: None,
    }
}

/// Records the virtual time an ask was dropped before it answered.
struct Asks {
    start: Instant,
    cancelled_at: Arc<Mutex<HashMap<String, u64>>>,
}

struct Guard {
    name: String,
    start: Instant,
    done: bool,
    log: Arc<Mutex<HashMap<String, u64>>>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        if !self.done {
            let ms = (Instant::now() - self.start).as_millis() as u64;
            self.log.lock().unwrap().insert(self.name.clone(), ms);
        }
    }
}

impl Asks {
    fn new() -> Self {
        Asks {
            start: Instant::now(),
            cancelled_at: Arc::default(),
        }
    }

    fn ask(&self, name: &str, ms: u64, answer: Option<Stream>) -> BoxFuture<'static, Option<Stream>> {
        let g = Guard {
            name: name.into(),
            start: self.start,
            done: false,
            log: self.cancelled_at.clone(),
        };
        async move {
            let mut g = g;
            sleep(Duration::from_millis(ms)).await;
            g.done = true;
            answer
        }
        .boxed()
    }

    fn at(&self, name: &str) -> Option<u64> {
        self.cancelled_at.lock().unwrap().get(name).copied()
    }

    fn elapsed(&self) -> u64 {
        (Instant::now() - self.start).as_millis() as u64
    }
}

/// Lets the spawned asks run and dropped ones be dropped, without moving the clock.
async fn run_current() {
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
}

#[tokio::test(start_paused = true)]
async fn the_approved_example() {
    let a = Asks::new();
    let race = OrderedRace::new(vec![
        a.ask("M", 20_000, None),
        a.ask("A", 2_000, Some(copy("a"))),
        a.ask("B", 30_000, Some(copy("b"))),
        a.ask("C", 1_000, Some(copy("c"))),
        a.ask("D", 30_000, Some(copy("d"))),
        a.ask("E", 30_000, Some(copy("e"))),
    ]);
    run_current().await;
    advance(Duration::from_millis(1_000)).await;
    run_current().await;
    assert_eq!(a.at("D"), Some(1_000));
    assert_eq!(a.at("E"), Some(1_000));
    assert_eq!(race.first().await, Some(copy("c")));
    assert!(race.winner().now_or_never().is_none());
    advance(Duration::from_millis(1_000)).await;
    run_current().await;
    assert_eq!(a.at("B"), Some(2_000));
    assert_eq!(a.at("C"), None, "C answered, it wasn't cancelled");
    assert!(race.winner().now_or_never().is_none());
    advance(Duration::from_millis(18_000)).await;
    run_current().await;
    assert_eq!(race.winner().await, Some(copy("a")));
    assert_eq!(a.elapsed(), 20_000);
}

#[tokio::test(start_paused = true)]
async fn top_answers_first_cancels_all() {
    let a = Asks::new();
    let race = OrderedRace::new(vec![
        a.ask("M", 1_000, Some(copy("m"))),
        a.ask("A", 5_000, Some(copy("a"))),
        a.ask("B", 9_000, None),
    ]);
    assert_eq!(race.winner().await, Some(copy("m")));
    assert_eq!(a.elapsed(), 1_000);
    run_current().await;
    assert_eq!(a.at("A"), Some(1_000));
    assert_eq!(a.at("B"), Some(1_000));
}

#[tokio::test(start_paused = true)]
async fn same_moment_top_wins() {
    let a = Asks::new();
    let race = OrderedRace::new(vec![
        a.ask("A", 1_000, Some(copy("a"))),
        a.ask("C", 1_000, Some(copy("c"))),
    ]);
    assert_eq!(race.winner().await, Some(copy("a")));
}

#[tokio::test(start_paused = true)]
async fn dead_top_gives_up_at_25s() {
    let a = Asks::new();
    let dead = async {
        tokio::time::timeout(Duration::from_millis(25_000), std::future::pending::<Option<Stream>>())
            .await
            .ok()
            .flatten()
    }
    .boxed();
    let race = OrderedRace::new(vec![dead, a.ask("C", 1_000, Some(copy("c")))]);
    assert_eq!(race.winner().await, Some(copy("c")));
    assert_eq!(a.elapsed(), 25_000);
}

#[tokio::test(start_paused = true)]
async fn best_so_far_at_five_seconds() {
    let a = Asks::new();
    let race = OrderedRace::new(vec![
        a.ask("M", 30_000, None),
        a.ask("A", 8_000, Some(copy("a"))),
        a.ask("C", 1_000, Some(copy("c"))),
    ]);
    run_current().await;
    advance(Duration::from_millis(5_000)).await;
    run_current().await;
    assert_eq!(race.best_so_far(), Some(copy("c")));
    assert!(race.winner().now_or_never().is_none());
}

#[tokio::test(start_paused = true)]
async fn nobody_has_it_is_none() {
    let a = Asks::new();
    let race = OrderedRace::new(vec![a.ask("M", 1_000, None), a.ask("A", 2_000, None)]);
    assert_eq!(race.winner().await, None);
    assert_eq!(race.first().await, None);
    assert_eq!(OrderedRace::new(vec![]).winner().await, None);
}

// ChoosingSource

fn the_song() -> Song {
    song("s", "Song", "Artist", 200)
}

fn settings(jio: bool) -> watch::Receiver<SourceSettings> {
    let (tx, rx) = watch::channel(SourceSettings {
        jiosaavn: jio,
        ..Default::default()
    });
    std::mem::forget(tx);
    rx
}

fn counted<T: Send + 'static>(count: &Arc<Mutex<u32>>, ms: u64, answer: T) -> BoxFuture<'static, T> {
    *count.lock().unwrap() += 1;
    async move {
        sleep(Duration::from_millis(ms)).await;
        answer
    }
    .boxed()
}

fn youtube(ms: u64, answer: Result<Stream>, count: Arc<Mutex<u32>>) -> YouTubeAsk {
    Arc::new(move |_s: Song, _low: bool| counted(&count, ms, answer.clone()))
}

fn saavn(ms: u64, answer: Option<Stream>, count: Arc<Mutex<u32>>) -> SaavnAsk {
    Arc::new(move |_s: Song| counted(&count, ms, answer.clone()))
}

fn lossless(origin: &str, ms: u64, answer: Option<Stream>, count: Arc<Mutex<u32>>) -> Lossless {
    Lossless {
        origin: origin.into(),
        find: Arc::new(move |_s: Song| counted(&count, ms, answer.clone())),
    }
}

fn list(make: impl Fn() -> Vec<Lossless> + Send + Sync + 'static) -> LosslessList {
    Arc::new(make)
}

fn choosing(yt: YouTubeAsk, jio: SaavnAsk, jio_on: bool, ll: LosslessList) -> ChoosingSource {
    let (tx, _rx) = mpsc::unbounded_channel();
    ChoosingSource::new(yt, jio, settings(jio_on), ll, tx)
}

fn n() -> Arc<Mutex<u32>> {
    Arc::default()
}

#[tokio::test(start_paused = true)]
async fn a_lookup_ahead_takes_the_highest_in_the_list() {
    let two = || {
        list(|| {
            vec![
                lossless("monochrome", 0, None, n()),
                lossless("addon-a", 0, Some(copy("a")), n()),
            ]
        })
    };
    let none = || list(Vec::new);
    let s = the_song();
    let yt = || youtube(0, Ok(yt_stream()), n());
    let c = choosing(yt(), saavn(0, Some(aac()), n()), true, two());
    assert_eq!(c.resolve(&s, false, true, None).await, Ok(copy("a")));
    let c = choosing(yt(), saavn(0, Some(aac()), n()), true, none());
    assert_eq!(c.resolve(&s, false, true, None).await, Ok(aac()));
    let c = choosing(yt(), saavn(0, None, n()), false, none());
    assert_eq!(c.resolve(&s, false, true, None).await.unwrap().origin, "youtube");
    assert_eq!(c.best_rank(), 1);
    assert!(!c.waits_for_best());
    let c = choosing(yt(), saavn(0, None, n()), false, two());
    assert_eq!(c.best_rank(), 3);
    assert!(c.waits_for_best());
}

#[tokio::test(start_paused = true)]
async fn carry_on_stays_on_its_add_on() {
    let (m, a) = (n(), n());
    let (m2, a2) = (m.clone(), a.clone());
    let both = list(move || {
        vec![
            lossless("monochrome", 0, Some(copy("m")), m2.clone()),
            lossless("addon-a", 0, Some(copy("a")), a2.clone()),
        ]
    });
    let s = the_song();
    let c = choosing(youtube(0, Ok(yt_stream()), n()), saavn(0, Some(aac()), n()), true, both);
    assert_eq!(c.resolve(&s, false, false, Some("addon-a")).await, Ok(copy("a")));
    assert_eq!((*m.lock().unwrap(), *a.lock().unwrap()), (0, 1));
    // an add-on turned off or removed since: down to JioSaavn, never another lossless source
    let only_m = list(|| vec![lossless("monochrome", 0, Some(copy("m")), n())]);
    let c = choosing(
        youtube(0, Ok(yt_stream()), n()),
        saavn(0, Some(aac()), n()),
        true,
        only_m,
    );
    assert_eq!(c.resolve(&s, false, false, Some("addon-a")).await, Ok(aac()));
}

#[tokio::test(start_paused = true)]
async fn hanging_lossless_does_not_hold_the_tap() {
    let start = Instant::now();
    let ll = list(|| {
        vec![
            Lossless {
                origin: "monochrome".into(),
                find: Arc::new(|_s: Song| std::future::pending().boxed()),
            },
            lossless("addon-a", 20_000, Some(copy("a")), n()),
        ]
    });
    let (tx, mut rx) = mpsc::unbounded_channel();
    let c = ChoosingSource::new(
        youtube(300, Ok(yt_stream()), n()),
        saavn(0, None, n()),
        settings(false),
        ll,
        tx,
    );
    assert_eq!(c.resolve(&the_song(), false, false, None).await, Ok(yt_stream()));
    assert_eq!((Instant::now() - start).as_millis(), 300);
    // Monochrome gives up at 25 s; then the add-on's copy, found at 20 s, is offered for the next play
    let (s, better) = rx.recv().await.unwrap();
    assert_eq!((s.id, better), (the_song().id, copy("a")));
    assert_eq!((Instant::now() - start).as_millis(), 25_000);
}

#[tokio::test(start_paused = true)]
async fn youtube_failure_waits_for_the_rest() {
    let start = Instant::now();
    let c = choosing(
        youtube(0, Err(SourceError::NoAudio("gone".into())), n()),
        saavn(2_000, Some(aac()), n()),
        true,
        list(Vec::new),
    );
    assert_eq!(c.resolve(&the_song(), false, false, None).await, Ok(aac()));
    assert_eq!((Instant::now() - start).as_millis(), 2_000);
}

#[tokio::test(start_paused = true)]
async fn everyone_fails_is_youtubes_error() {
    let c = choosing(
        youtube(100, Err(SourceError::NoAudio("gone".into())), n()),
        saavn(2_000, None, n()),
        true,
        list(|| vec![lossless("addon-a", 3_000, None, n())]),
    );
    assert_eq!(
        c.resolve(&the_song(), false, false, None).await,
        Err(SourceError::NoAudio("gone".into()))
    );
}

#[tokio::test(start_paused = true)]
async fn low_quality_asks_only_youtube() {
    let (y, j, l) = (n(), n(), n());
    let l2 = l.clone();
    let c = choosing(
        youtube(0, Ok(yt_stream()), y.clone()),
        saavn(0, Some(aac()), j.clone()),
        true,
        list(move || vec![lossless("addon-a", 0, Some(copy("a")), l2.clone())]),
    );
    assert_eq!(c.resolve(&the_song(), true, false, None).await, Ok(yt_stream()));
    assert_eq!((*y.lock().unwrap(), *j.lock().unwrap(), *l.lock().unwrap()), (1, 0, 0));
}

#[tokio::test(start_paused = true)]
async fn prefer_youtube_asks_only_youtube() {
    let (y, j, l) = (n(), n(), n());
    let l2 = l.clone();
    let c = choosing(
        youtube(0, Ok(yt_stream()), y.clone()),
        saavn(0, Some(aac()), j.clone()),
        true,
        list(move || vec![lossless("addon-a", 0, Some(copy("a")), l2.clone())]),
    );
    assert_eq!(
        c.resolve(&the_song(), false, true, Some("youtube")).await,
        Ok(yt_stream())
    );
    assert_eq!((*y.lock().unwrap(), *j.lock().unwrap(), *l.lock().unwrap()), (1, 0, 0));
}

#[tokio::test(start_paused = true)]
async fn find_better_skips_what_is_kept() {
    let c = choosing(
        youtube(0, Ok(yt_stream()), n()),
        saavn(0, Some(aac()), n()),
        true,
        list(|| vec![lossless("addon-a", 0, Some(copy("a")), n())]),
    );
    assert_eq!(c.find_better(&the_song(), Some("youtube")).await, Some(copy("a")));
    assert_eq!(c.find_better(&the_song(), Some("addon-b")).await, None);
    assert_eq!(c.find_better(&song("local:1", "x", "y", 1), None).await, None);
}

// Origin names

#[test]
fn add_on_copies_rank_with_lossless() {
    assert_eq!(quality_rank(Some("addon-hifi-box")), 3);
    assert_eq!(quality_rank(Some("monochrome")), 3);
    assert_eq!(quality_rank(Some("saavn")), 2);
    assert_eq!(quality_rank(Some("youtube")), 1);
    assert_eq!(quality_rank(Some("addon")), 0);
    assert_eq!(quality_rank(None), 0);
    assert!(is_add_on_origin(Some("addon-x")) && !is_add_on_origin(None));
}

#[test]
fn names_in_plain_words() {
    let none = |_: &str| None;
    let name = |o: Option<&str>, label: &dyn Fn(&str) -> Option<String>| {
        origin_name(o, "On this computer", "Saved on this computer", label)
    };
    assert_eq!(name(Some("monochrome"), &none), "Monochrome");
    assert_eq!(name(Some("saavn"), &none), "JioSaavn");
    assert_eq!(name(Some("youtube"), &none), "YouTube");
    assert_eq!(name(Some("addon-gone"), &none), "Removed add-on");
    assert_eq!(name(Some("local"), &none), "On this computer");
    assert_eq!(name(Some("saved"), &none), "Saved on this computer");
    assert_eq!(name(None, &none), "Not known yet");
    let names: HashMap<String, String> = [("hifi-box", "Hi-Fi Box"), ("lab", "Lossless Lab")]
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .collect();
    let installed: HashSet<String> = ["hifi-box".to_string()].into();
    let label = |k: &str| add_on_label(k, &names, &installed);
    assert_eq!(name(Some("addon-hifi-box"), &label), "Hi-Fi Box · add-on");
    assert_eq!(name(Some("addon-lab"), &label), "Lossless Lab · removed add-on");
    assert_eq!(add_on_label("never", &names, &HashSet::new()), None);
}
