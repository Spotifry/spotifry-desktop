mod common;
use common::song;
use sources::*;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering::SeqCst};
use std::time::Duration;

#[derive(Default)]
struct Src {
    fail: bool,
    running: AtomicUsize,
    peak: AtomicUsize,
    pages: AtomicUsize,
    lookups: AtomicUsize,
    /// playlist name -> playable songs; a name missing fails.
    counts: HashMap<String, usize>,
    lists: Vec<PageLink>,
    searches: AtomicUsize,
    checking: AtomicUsize,
    check_peak: AtomicUsize,
}

fn link(kind: SearchType, url: &str, name: &str) -> PageLink {
    PageLink {
        kind,
        url: url.into(),
        name: name.into(),
        by: String::new(),
        thumbnail_url: Some(format!("img/{name}")),
        songs: None,
        year: None,
    }
}

#[async_trait::async_trait]
impl Catalog for Src {
    async fn search(&self, _: &str, _: SearchType) -> Result<Vec<Track>> {
        Ok(vec![])
    }
    async fn search_pages(&self, q: &str, kind: SearchType) -> Result<Vec<PageLink>> {
        self.searches.fetch_add(1, SeqCst);
        if kind == SearchType::Artists {
            self.lookups.fetch_add(1, SeqCst);
            return Ok(vec![link(kind, &format!("url/{q}"), q)]);
        }
        Ok(self.lists.clone())
    }
    async fn suggestions(&self, _: &str) -> Suggestions {
        Suggestions::default()
    }
    async fn page(&self, _: &PageLink) -> Result<PageContent> {
        Err(SourceError::NotFound)
    }
    async fn artist(&self, l: &PageLink) -> Result<ArtistPage> {
        self.pages.fetch_add(1, SeqCst);
        let n = self.running.fetch_add(1, SeqCst) + 1;
        self.peak.fetch_max(n, SeqCst);
        tokio::time::sleep(Duration::from_millis(20)).await;
        self.running.fetch_sub(1, SeqCst);
        if self.fail {
            return Err(SourceError::Network("offline".into()));
        }
        Ok(ArtistPage {
            link: l.clone(),
            photo_url: None,
            songs_total: None,
            top_songs: (1..=5)
                .map(|i| Track {
                    song: song(&format!("{}-{i}", l.name), "t", &l.name, 100),
                    album: None,
                    is_video: false,
                })
                .collect(),
            all_songs: None,
            albums: vec![],
            singles: vec![],
            videos: vec![],
            fans_also_like: vec![],
        })
    }
    async fn playable_songs(&self, l: &PageLink) -> Result<usize> {
        let n = self.checking.fetch_add(1, SeqCst) + 1;
        self.check_peak.fetch_max(n, SeqCst);
        tokio::time::sleep(Duration::from_millis(10)).await;
        self.checking.fetch_sub(1, SeqCst);
        self.counts
            .get(&l.name)
            .copied()
            .ok_or(SourceError::Network("offline".into()))
    }
    async fn related(&self, _: &Song) -> Result<Vec<Song>> {
        Ok(vec![])
    }
}

fn artists(n: usize) -> Vec<PickedArtist> {
    (1..=n)
        .map(|i| PickedArtist {
            name: format!("A{i}"),
            url: format!("url/A{i}"),
            thumbnail_url: None,
        })
        .collect()
}

fn loader(s: &Arc<Src>, t: &Arc<AtomicI64>, seed: u64) -> ArtistSongs {
    let t = t.clone();
    ArtistSongs::new(s.clone(), move || t.load(SeqCst), Some(seed))
}

fn ids(v: &[Song]) -> Vec<String> {
    v.iter().map(|s| s.id.0.clone()).collect()
}

#[tokio::test]
async fn never_more_than_two_requests_at_once_and_only_the_first_six_artists() {
    let s = Arc::new(Src::default());
    let (_, songs) = loader(&s, &Default::default(), 1).load(&artists(10)).await;
    assert_eq!(s.pages.load(SeqCst), 6);
    assert!(s.peak.load(SeqCst) <= 2);
    assert_eq!(songs.len(), 18);
    let first: Vec<_> = songs
        .iter()
        .take(3)
        .map(|x| x.id.0.split('-').next().unwrap().to_string())
        .collect();
    assert_eq!(first, ["A1", "A2", "A3"]);
}

#[tokio::test]
async fn opening_home_again_asks_nothing_while_the_answers_are_fresh() {
    let s = Arc::new(Src::default());
    let t = Arc::new(AtomicI64::new(0));
    let l = loader(&s, &t, 1);
    l.load(&artists(3)).await;
    l.load(&artists(3)).await;
    assert_eq!(s.pages.load(SeqCst), 3);
    t.fetch_add(7 * 24 * 60 * 60 * 1000, SeqCst);
    l.load(&artists(3)).await;
    assert_eq!(s.pages.load(SeqCst), 3);
    assert_eq!(l.known(&artists(3)).len(), 9);
    assert!(!l.missing(&artists(3)));
    l.keep_only(&artists(1));
    assert!(l.missing(&artists(3)));
    assert_eq!(l.known(&artists(3)).len(), 3);
}

#[tokio::test]
async fn a_failed_artist_is_not_asked_again_right_away() {
    let s = Arc::new(Src {
        fail: true,
        ..Default::default()
    });
    let t = Arc::new(AtomicI64::new(0));
    let l = loader(&s, &t, 1);
    assert!(l.load(&artists(2)).await.1.is_empty());
    l.load(&artists(2)).await;
    l.load(&artists(2)).await;
    assert_eq!(s.pages.load(SeqCst), 2);
    t.fetch_add(home::RETRY_MS + 1, SeqCst);
    l.load(&artists(2)).await;
    assert_eq!(s.pages.load(SeqCst), 4);
}

#[tokio::test]
async fn an_artist_picked_offline_gets_its_page_looked_up_once_and_kept() {
    let s = Arc::new(Src::default());
    let tulus = vec![PickedArtist {
        name: "Tulus".into(),
        url: String::new(),
        thumbnail_url: None,
    }];
    let l = loader(&s, &Default::default(), 1);
    let (got, _) = l.load(&tulus).await;
    assert_eq!(
        got,
        [PickedArtist {
            name: "Tulus".into(),
            url: "url/Tulus".into(),
            thumbnail_url: Some("img/Tulus".into())
        }]
    );
    l.load(&tulus).await;
    assert_eq!(s.lookups.load(SeqCst), 1);
}

#[tokio::test]
async fn each_start_picks_different_songs_but_one_run_keeps_its_picks() {
    let s = Arc::new(Src::default());
    let t = Arc::new(AtomicI64::new(0));
    let (a, b) = (loader(&s, &t, 1), loader(&s, &t, 2));
    let first = ids(&a.load(&artists(2)).await.1);
    assert_ne!(first, ids(&b.load(&artists(2)).await.1));
    assert_eq!(first, ids(&a.load(&artists(2)).await.1));
    let heads: Vec<_> = first.iter().take(3).map(|x| x.split('-').next().unwrap()).collect();
    assert_eq!(heads, ["A1", "A2", "A1"]);
}

#[tokio::test]
async fn lookup_artist_prefers_exact_name_any_case_else_first() {
    struct Two;
    #[async_trait::async_trait]
    impl Catalog for Two {
        async fn search(&self, _: &str, _: SearchType) -> Result<Vec<Track>> {
            Ok(vec![])
        }
        async fn search_pages(&self, _: &str, k: SearchType) -> Result<Vec<PageLink>> {
            Ok(vec![link(k, "u1", "Tulus Band"), link(k, "u2", "TULUS")])
        }
        async fn suggestions(&self, _: &str) -> Suggestions {
            Suggestions::default()
        }
        async fn page(&self, _: &PageLink) -> Result<PageContent> {
            Err(SourceError::NotFound)
        }
        async fn artist(&self, _: &PageLink) -> Result<ArtistPage> {
            Err(SourceError::NotFound)
        }
        async fn playable_songs(&self, _: &PageLink) -> Result<usize> {
            Ok(0)
        }
        async fn related(&self, _: &Song) -> Result<Vec<Song>> {
            Ok(vec![])
        }
    }
    assert_eq!(lookup_artist(&Two, "tulus").await.unwrap().unwrap().url, "u2");
    assert_eq!(lookup_artist(&Two, "nobody").await.unwrap().unwrap().url, "u1");
}

fn lists(names: &[(&str, usize)]) -> Src {
    Src {
        lists: names
            .iter()
            .map(|(n, _)| link(SearchType::Playlists, &format!("u/{n}"), n))
            .collect(),
        counts: names.iter().map(|(n, c)| (n.to_string(), *c)).collect(),
        ..Default::default()
    }
}

#[tokio::test]
async fn mood_lists_checks_until_ten() {
    let mut names: Vec<(String, usize)> = (0..20)
        .map(|i| (format!("L{i}"), if i % 2 == 0 { 9 } else { 1 }))
        .collect();
    names.push(("Karaoke hits".into(), 9));
    let refs: Vec<(&str, usize)> = names.iter().map(|(n, c)| (n.as_str(), *c)).collect();
    let mut s = lists(&refs);
    // duplicates by url and by trimmed lowercase name
    s.lists.push(link(SearchType::Playlists, "u/L0", "other"));
    s.lists.push(link(SearchType::Playlists, "u/x", " l0 "));
    let got = mood_lists(&s, "q ten", 10).await.unwrap();
    assert_eq!(got.len(), 10);
    assert!(
        got.iter()
            .all(|l| l.name.starts_with('L') && !l.name.contains("Karaoke"))
    );
    assert!(s.check_peak.load(SeqCst) <= 4);
    // cached by query: no second search
    mood_lists(&s, "q ten", 10).await.unwrap();
    assert_eq!(s.searches.load(SeqCst), 1);
}

#[tokio::test]
async fn mood_lists_all_checks_failing_is_an_error_and_partial_is_not_cached() {
    let s = Src {
        lists: vec![link(SearchType::Playlists, "u/a", "a")],
        ..Default::default()
    };
    assert!(mood_lists(&s, "q fail", 10).await.is_err());
    let mut s = lists(&[("good", 9)]);
    s.lists.push(link(SearchType::Playlists, "u/bad", "bad"));
    assert_eq!(mood_lists(&s, "q partial", 10).await.unwrap().len(), 1);
    mood_lists(&s, "q partial", 10).await.unwrap();
    assert_eq!(s.searches.load(SeqCst), 2);
}
