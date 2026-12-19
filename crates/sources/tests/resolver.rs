mod common;

use common::{mock, song};
use futures_util::FutureExt;
use model::{RadioStation, Song, SongId, Stream};
use sources::choose::{ChoosingSource, LosslessList, SaavnAsk, YouTubeAsk};
use sources::http::Http;
use sources::radio::RadioBrowser;
use sources::resolver::Resolver;
use sources::{ResolveRequest, SourceError, SourceSettings, Streams};
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{Notify, mpsc, watch};
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

const EXPIRES: i64 = 10_000_000;

#[derive(Default)]
struct Fake {
    calls: AtomicU32,
    fail: Mutex<bool>,
    gate: Mutex<Option<Arc<Notify>>>,
}

fn rig(fake: Arc<Fake>, now: Arc<AtomicI64>, radio_hosts: Vec<String>) -> Arc<Resolver> {
    let f = fake.clone();
    let yt: YouTubeAsk = Arc::new(move |_s: Song, _low: bool| {
        let f = f.clone();
        async move {
            let n = f.calls.fetch_add(1, Ordering::SeqCst) + 1;
            let gate = f.gate.lock().unwrap().clone();
            if let Some(g) = gate {
                g.notified().await;
            }
            if *f.fail.lock().unwrap() {
                return Err(SourceError::Network("boom".into()));
            }
            Ok(Stream {
                url: format!("https://x/{n}"),
                mime: "audio/mp4".into(),
                bitrate: Some(128),
                sample_rate: None,
                headers: vec![],
                origin: "youtube".into(),
                expires_at: Some(EXPIRES),
            })
        }
        .boxed()
    });
    let jio: SaavnAsk = Arc::new(|_s: Song| async { None }.boxed());
    let ll: LosslessList = Arc::new(Vec::new);
    let (_tx_settings, rx) = watch::channel(SourceSettings::default());
    let (tx, _rx) = mpsc::unbounded_channel();
    let choosing = Arc::new(ChoosingSource::new(yt, jio, rx, ll, tx));
    let radio = Arc::new(RadioBrowser::new(
        Http::new("test"),
        Arc::new(move || radio_hosts.clone()),
    ));
    Resolver::new(choosing, radio, Arc::new(move || now.load(Ordering::SeqCst)))
}

fn simple() -> (Arc<Fake>, Arc<AtomicI64>, Arc<Resolver>) {
    let fake = Arc::new(Fake::default());
    let now = Arc::new(AtomicI64::new(1_000));
    let r = rig(fake.clone(), now.clone(), vec![]);
    (fake, now, r)
}

fn calls(f: &Fake) -> u32 {
    f.calls.load(Ordering::SeqCst)
}

fn req() -> ResolveRequest {
    ResolveRequest::default()
}

fn station(codec: &str) -> RadioStation {
    RadioStation {
        uuid: "u1".into(),
        name: "Prambors".into(),
        url: "https://radio.example/live".into(),
        logo: None,
        country: "Indonesia".into(),
        tags: "pop".into(),
        codec: codec.into(),
        bitrate: 128,
    }
}

#[tokio::test]
async fn knows_the_origin_before_bytes_are_stored() {
    let (_f, _n, r) = simple();
    let s = song("abc", "Title", "Artist", 200);
    assert_eq!(r.known_origin(&s.id), None);
    r.get(&s, req()).await.unwrap();
    assert_eq!(r.known_origin(&s.id).as_deref(), Some("youtube"));
    r.clear();
    assert_eq!(r.known_origin(&s.id), None);
}

#[tokio::test]
async fn reuses_a_fresh_stream() {
    let (f, _n, r) = simple();
    let s = song("abc", "Title", "Artist", 200);
    let a = r.get(&s, req()).await.unwrap();
    let b = r.get(&s, req()).await.unwrap();
    assert_eq!(a, b);
    assert_eq!(calls(&f), 1);
}

#[tokio::test]
async fn a_bitrate_noted_for_another_source_is_not_used() {
    let (_f, _n, r) = simple();
    let s = song("abc", "Title", "Artist", 200);
    r.get(&s, req()).await.unwrap();
    assert_eq!(r.known_kbps(&s.id, None), Some(128));
    assert_eq!(r.known_kbps(&s.id, Some("youtube")), Some(128));
    r.put(
        &s.id,
        Stream {
            url: "https://x/flac".into(),
            mime: "audio/flac".into(),
            bitrate: Some(983),
            sample_rate: None,
            headers: vec![],
            origin: "monochrome".into(),
            expires_at: Some(EXPIRES),
        },
    );
    assert_eq!(r.known_kbps(&s.id, Some("youtube")), None);
    assert_eq!(r.known_kbps(&s.id, Some("monochrome")), Some(983));
}

#[tokio::test]
async fn re_resolves_near_expiry() {
    let (f, now, r) = simple();
    let s = song("abc", "Title", "Artist", 200);
    let first = r.get(&s, req()).await.unwrap();
    now.store(EXPIRES - 30_000, Ordering::SeqCst);
    let second = r.get(&s, req()).await.unwrap();
    assert_ne!(first.url, second.url);
    assert_eq!(calls(&f), 2);
}

#[tokio::test]
async fn invalidate_forces_a_lookup() {
    let (f, _n, r) = simple();
    let s = song("abc", "Title", "Artist", 200);
    r.get(&s, req()).await.unwrap();
    r.invalidate(&s.id);
    r.get(&s, req()).await.unwrap();
    assert_eq!(calls(&f), 2);
}

#[tokio::test]
async fn prefetch_swallows_errors() {
    let (f, _n, r) = simple();
    *f.fail.lock().unwrap() = true;
    r.prefetch(&song("abc", "Title", "Artist", 200), false).await;
    assert_eq!(calls(&f), 1);
}

#[tokio::test]
async fn a_lookup_in_progress_is_waited_for_not_repeated() {
    let (f, _n, r) = simple();
    let gate = Arc::new(Notify::new());
    *f.gate.lock().unwrap() = Some(gate.clone());
    let s = song("abc", "Title", "Artist", 200);
    r.warm(vec![s.clone()], false);
    let tapped = tokio::spawn({
        let (r, s) = (r.clone(), s.clone());
        async move { r.get(&s, req()).await }
    });
    while calls(&f) == 0 {
        tokio::task::yield_now().await;
    }
    tokio::task::yield_now().await;
    gate.notify_one();
    assert_eq!(tapped.await.unwrap().unwrap().url, "https://x/1");
    assert_eq!(calls(&f), 1);
}

#[tokio::test]
async fn a_failed_lookup_is_tried_again_on_the_next_tap() {
    let (f, _n, r) = simple();
    let s = song("abc", "Title", "Artist", 200);
    *f.fail.lock().unwrap() = true;
    r.prefetch(&s, false).await;
    *f.fail.lock().unwrap() = false;
    assert_eq!(r.get(&s, req()).await.unwrap().url, "https://x/2");
}

#[tokio::test]
async fn local_id_is_not_network() {
    let (f, _n, r) = simple();
    let s = song("local:/music/a.mp3", "A", "B", 1);
    assert_eq!(r.get(&s, req()).await, Err(SourceError::NotNetwork));
    r.prefetch(&s, false).await;
    assert_eq!(calls(&f), 0);
}

#[tokio::test]
async fn radio_id_resolves_station() {
    let (_f, _n, r) = simple();
    r.remember_station(&station("MP3"));
    let s = song("radio:u1", "Prambors", "Indonesia", 0);
    let got = r.get(&s, req()).await.unwrap();
    assert_eq!(got.url, "https://radio.example/live");
    assert_eq!(got.mime, "audio/mpeg");
    assert_eq!(got.origin, "radio");
    assert_eq!(got.expires_at, None);
    r.remember_station(&station("AAC+"));
    assert_eq!(r.get(&s, req()).await.unwrap().mime, "audio/aac");
    r.remember_station(&station("weird"));
    assert_eq!(r.get(&s, req()).await.unwrap().mime, "application/octet-stream");
}

#[tokio::test]
async fn an_unknown_station_is_asked_for_once() {
    let server = mock().await;
    let body =
        r#"[{"stationuuid":"u9","name":"Gen FM","url_resolved":"https://gen.example/s","codec":"OGG","bitrate":96}]"#;
    Mock::given(method("GET"))
        .and(path("/json/stations/byuuid/u9"))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .expect(1)
        .mount(&server)
        .await;
    let r = rig(Arc::default(), Arc::new(AtomicI64::new(0)), vec![server.uri()]);
    let s = song("radio:u9", "Gen FM", "", 0);
    let got = r.get(&s, req()).await.unwrap();
    assert_eq!(
        (got.url.as_str(), got.mime.as_str()),
        ("https://gen.example/s", "audio/ogg")
    );
    r.get(&s, req()).await.unwrap(); // remembered: no second GET (checked by `expect(1)` on drop)
}

#[tokio::test]
async fn an_unknown_station_nobody_has_is_not_found() {
    let server = mock().await;
    Mock::given(path("/json/stations/byuuid/zz"))
        .respond_with(ResponseTemplate::new(200).set_body_string("[]"))
        .mount(&server)
        .await;
    let r = rig(Arc::default(), Arc::new(AtomicI64::new(0)), vec![server.uri()]);
    assert_eq!(
        r.get(&song("radio:zz", "x", "", 0), req()).await,
        Err(SourceError::NotFound)
    );
}

#[tokio::test]
async fn clear_drops_a_lookup_started_before() {
    let (f, _n, r) = simple();
    let gate = Arc::new(Notify::new());
    *f.gate.lock().unwrap() = Some(gate.clone());
    let s = song("abc", "Title", "Artist", 200);
    let old = tokio::spawn({
        let (r, s) = (r.clone(), s.clone());
        async move { r.get(&s, req()).await }
    });
    while calls(&f) == 0 {
        tokio::task::yield_now().await;
    }
    r.clear();
    gate.notify_one();
    assert!(old.await.unwrap().is_ok());
    assert_eq!(r.known(&SongId("abc".into())), None);
}
