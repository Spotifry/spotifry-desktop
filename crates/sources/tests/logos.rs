mod common;
use sources::{ArtistLogos, Http, LogoBases, NO_LOGO_DAYS, logo_id};
use std::path::Path;
use std::sync::{Arc, Mutex};
use wiremock::matchers::{method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn png(tag: u8) -> Vec<u8> {
    vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, tag]
}

const ARTISTS: &str = r#"{"artists":[{"id":"mb1","name":"Radiohead","score":100}]}"#;
const FANART: &str = r#"{"hdmusiclogo":[{"url":"URL/hd3","likes":"3"},{"url":"URL/hd9","likes":"9"}],"musiclogo":[{"url":"URL/m","likes":"50"}]}"#;

struct T {
    s: MockServer,
    dir: tempfile::TempDir,
    key: Arc<Mutex<String>>,
}

impl T {
    /// Mounts the happy path; later mounts of the same path are added after, so tests mount their own first with `up_to`/priority.
    async fn new() -> T {
        let s = MockServer::start().await;
        let base = s.uri();
        let t = T {
            s,
            dir: tempfile::tempdir().unwrap(),
            key: Arc::new(Mutex::new("k".into())),
        };
        Mock::given(path("/w/api.php"))
            .and(query_param("action", "wbsearchentities"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_string(r#"{"search":[{"id":"Q2","label":"Radiohead"},{"id":"Q1","label":"Radiohead"}]}"#),
            )
            .mount(&t.s)
            .await;
        Mock::given(path("/w/api.php")).and(query_param("action", "wbgetentities"))
            .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"entities":{"Q2":{"claims":{}},"Q1":{"claims":{"P434":[{"mainsnak":{"datavalue":{"value":"mb1"}}}]}}}}"#))
            .mount(&t.s).await;
        for (p, n) in [("/img/hd9", 9), ("/img/hd3", 3), ("/img/m", 1)] {
            Mock::given(path(p))
                .respond_with(ResponseTemplate::new(200).set_body_bytes(png(n)))
                .mount(&t.s)
                .await;
        }
        let _ = base;
        t
    }
    async fn artists(&self, code: u16, body: &str, times: Option<u64>) {
        let m = Mock::given(path("/ws/2/artist"))
            .respond_with(ResponseTemplate::new(code).set_body_string(body.to_string()));
        match times {
            Some(n) => m.up_to_n_times(n).with_priority(1).mount(&self.s).await,
            None => m.with_priority(2).mount(&self.s).await,
        }
    }
    async fn fanart(&self, code: u16, body: &str) {
        let body = body.replace("URL", &format!("{}/img", self.s.uri()));
        Mock::given(path_regex("^/v3/music/mb1$"))
            .respond_with(ResponseTemplate::new(code).set_body_string(body))
            .mount(&self.s)
            .await;
    }
    fn logos(&self, project: &str) -> ArtistLogos {
        let b = self.s.uri();
        let key = self.key.clone();
        ArtistLogos::new(
            Http::new("1"),
            self.dir.path(),
            "Spotifry/1 (test)",
            Arc::new(move || key.lock().unwrap().clone()),
            LogoBases {
                musicbrainz: b.clone(),
                fanart: b.clone(),
                wikidata: b,
            },
            project.into(),
        )
    }
    async fn count(&self) -> usize {
        self.s.received_requests().await.unwrap().len()
    }
    fn has_none(&self) -> bool {
        std::fs::read_dir(self.dir.path())
            .map(|d| d.flatten().any(|e| e.path().extension().is_some_and(|x| x == "none")))
            .unwrap_or(false)
    }
}

fn read(p: Option<std::path::PathBuf>) -> Vec<u8> {
    std::fs::read(p.expect("a logo")).unwrap()
}

#[tokio::test(start_paused = true)]
async fn picks_hd_logo_with_most_likes() {
    let t = T::new().await;
    t.artists(200, ARTISTS, None).await;
    t.fanart(200, FANART).await;
    assert_eq!(read(t.logos("").logo("Radiohead").await), png(9));
    assert_eq!(logo_id("Radiohead"), logo_id(" radiohead - Topic"));
}

#[tokio::test(start_paused = true)]
async fn falls_back_to_music_logo() {
    let t = T::new().await;
    t.artists(200, ARTISTS, None).await;
    t.fanart(200, r#"{"musiclogo":[{"url":"URL/m","likes":"1"}]}"#).await;
    assert_eq!(read(t.logos("").logo("radiohead - Topic").await), png(1));
}

#[tokio::test(start_paused = true)]
async fn project_key_works_without_the_listeners_key() {
    let t = T::new().await;
    *t.key.lock().unwrap() = String::new();
    t.artists(200, ARTISTS, None).await;
    t.fanart(200, FANART).await;
    assert_eq!(read(t.logos("app").logo("Radiohead").await), png(9));
    let reqs = t.s.received_requests().await.unwrap();
    let q = reqs
        .iter()
        .find(|r| r.url.path().starts_with("/v3/music"))
        .unwrap()
        .url
        .query()
        .unwrap()
        .to_string();
    assert!(q.contains("api_key=app") && !q.contains("client_key"), "{q}");
}

#[tokio::test(start_paused = true)]
async fn listeners_key_goes_along_as_client_key() {
    let t = T::new().await;
    *t.key.lock().unwrap() = "mine".into();
    t.artists(200, ARTISTS, None).await;
    t.fanart(200, FANART).await;
    t.logos("app").logo("Radiohead").await;
    let reqs = t.s.received_requests().await.unwrap();
    let q = reqs
        .iter()
        .find(|r| r.url.path().starts_with("/v3/music"))
        .unwrap()
        .url
        .query()
        .unwrap()
        .to_string();
    assert!(q.contains("api_key=app") && q.contains("client_key=mine"), "{q}");
}

#[tokio::test(start_paused = true)]
async fn no_key_makes_no_request() {
    let t = T::new().await;
    *t.key.lock().unwrap() = String::new();
    assert!(t.logos("").logo("Radiohead").await.is_none());
    assert_eq!(t.count().await, 0);
}

#[tokio::test(start_paused = true)]
async fn loose_match_gives_no_logo() {
    let t = T::new().await;
    t.artists(200, r#"{"artists":[{"id":"mb1","name":"Radiohead","score":85},{"id":"mb1","name":"Radiohead Tribute","score":100}]}"#, None).await;
    assert!(t.logos("").logo("Radiohead").await.is_none());
    assert!(t.has_none());
}

#[tokio::test(start_paused = true)]
async fn none_found_is_not_asked_again_for_30_days() {
    let t = T::new().await;
    t.artists(200, r#"{"artists":[]}"#, None).await;
    let l = t.logos("");
    assert!(l.logo("Nobody").await.is_none());
    let n = t.count().await;
    assert!(l.logo("Nobody").await.is_none());
    assert_eq!(t.count().await, n);
    // age the marker past 30 days
    let marker = t.dir.path().join(format!("{}.none", logo_id("Nobody")));
    let old = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis()
        - u128::from(NO_LOGO_DAYS + 1) * 86_400_000;
    std::fs::write(&marker, old.to_string()).unwrap();
    l.logo("Nobody").await;
    assert!(t.count().await > n);
}

#[tokio::test(start_paused = true)]
async fn refused_key_stores_no_marker() {
    let t = T::new().await;
    t.artists(200, ARTISTS, None).await;
    t.fanart(401, "").await;
    assert!(t.logos("").logo("Radiohead").await.is_none());
    assert!(!t.has_none());
}

#[tokio::test(start_paused = true)]
async fn new_key_forgets_none_found() {
    let t = T::new().await;
    t.artists(200, r#"{"artists":[]}"#, None).await;
    let l = t.logos("");
    l.logo("Nobody").await;
    l.forget_none_found();
    let n = t.count().await;
    l.logo("Nobody").await;
    assert!(t.count().await > n);
}

#[tokio::test(start_paused = true)]
async fn broken_logo_address_gives_no_logo() {
    let t = T::new().await;
    t.artists(200, ARTISTS, None).await;
    t.fanart(200, r#"{"hdmusiclogo":[{"url":"not a web address","likes":"1"}]}"#)
        .await;
    assert!(t.logos("").logo("Radiohead").await.is_none());
}

#[tokio::test(start_paused = true)]
async fn music_brainz_refusal_stores_no_marker() {
    let t = T::new().await;
    t.artists(403, "", None).await;
    Mock::given(method("GET"))
        .and(path("/w/api.php"))
        .respond_with(ResponseTemplate::new(503))
        .with_priority(1)
        .mount(&t.s)
        .await;
    assert!(t.logos("").logo("Radiohead").await.is_none());
    assert!(!t.has_none());
}

#[tokio::test(start_paused = true)]
async fn busy_music_brainz_is_asked_again() {
    let t = T::new().await;
    t.artists(503, "", Some(2)).await;
    t.artists(200, ARTISTS, None).await;
    t.fanart(200, FANART).await;
    assert_eq!(read(t.logos("").logo("Radiohead").await), png(9));
}

#[tokio::test(start_paused = true)]
async fn always_busy_gives_up_without_a_marker() {
    let t = T::new().await;
    t.artists(503, "", None).await;
    Mock::given(path("/w/api.php"))
        .respond_with(ResponseTemplate::new(503))
        .with_priority(1)
        .mount(&t.s)
        .await;
    assert!(t.logos("").logo("Radiohead").await.is_none());
    assert!(!t.has_none());
}

#[tokio::test(start_paused = true)]
async fn unreachable_music_brainz_uses_wikidata() {
    let t = T::new().await;
    t.fanart(200, FANART).await;
    let b = t.s.uri();
    let key = t.key.clone();
    let l = ArtistLogos::new(
        Http::new("1"),
        t.dir.path(),
        "Spotifry/1 (test)",
        Arc::new(move || key.lock().unwrap().clone()),
        // a closed port: the connection fails
        LogoBases {
            musicbrainz: "http://127.0.0.1:1".into(),
            fanart: b.clone(),
            wikidata: b,
        },
        String::new(),
    );
    assert_eq!(read(l.logo("Radiohead").await), png(9));
}

#[tokio::test(start_paused = true)]
async fn always_busy_music_brainz_uses_wikidata() {
    let t = T::new().await;
    t.artists(503, "", None).await;
    t.fanart(200, FANART).await;
    assert_eq!(read(t.logos("").logo("Radiohead").await), png(9));
}

#[tokio::test(start_paused = true)]
async fn cached_logo_makes_no_request() {
    let t = T::new().await;
    t.artists(200, ARTISTS, None).await;
    t.fanart(200, FANART).await;
    let l = t.logos("");
    l.logo("Radiohead").await;
    let n = t.count().await;
    assert_eq!(read(l.logo("Radiohead").await), png(9));
    assert_eq!(t.count().await, n);
    assert!(!Path::new(&t.dir.path().join(format!("{}.png.part", logo_id("Radiohead")))).exists());
}
