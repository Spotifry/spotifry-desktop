//! What Home shows for the picked artists, and the playlists of a mood tile.

use crate::{Catalog, PageLink, Result, SearchType, Song, SourceError};
use futures_util::future::join_all;
use rand::SeedableRng;
use rand::rngs::StdRng;
use rand::seq::SliceRandom;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::Semaphore;

const PARALLEL: usize = 2;
pub const MAX_ARTISTS: usize = 6;
pub const PER_ARTIST: usize = 3;
pub const RETRY_MS: i64 = 5 * 60 * 1000;

/// Same fields as store's `PickedArtist`; app converts. `url` is empty for an artist picked offline.
#[derive(Clone, Debug, PartialEq)]
pub struct PickedArtist {
    pub name: String,
    pub url: String,
    pub thumbnail_url: Option<String>,
}

impl PickedArtist {
    /// The cache key: trimmed lowercase name.
    pub fn key(&self) -> String {
        self.name.trim().to_lowercase()
    }

    pub fn link(&self) -> PageLink {
        PageLink {
            kind: SearchType::Artists,
            url: self.url.clone(),
            name: self.name.clone(),
            by: String::new(),
            thumbnail_url: self.thumbnail_url.clone(),
            songs: None,
            year: None,
        }
    }
}

type Entry = (PickedArtist, Vec<Song>);

#[derive(Default)]
struct State {
    cache: HashMap<String, Entry>,
    failed_at: HashMap<String, i64>,
}

pub struct ArtistSongs {
    catalog: Arc<dyn Catalog>,
    now: Box<dyn Fn() -> i64 + Send + Sync>,
    gate: Semaphore,
    rng: Mutex<StdRng>,
    state: Mutex<State>,
}

impl ArtistSongs {
    /// `now` is in milliseconds. A seed makes the picked songs repeatable (tests); none picks different ones each start.
    pub fn new(
        catalog: Arc<dyn Catalog>,
        now: impl Fn() -> i64 + Send + Sync + 'static,
        rng_seed: Option<u64>,
    ) -> Self {
        let rng = rng_seed.map_or_else(|| StdRng::from_rng(&mut rand::rng()), StdRng::seed_from_u64);
        Self {
            catalog,
            now: Box::new(now),
            gate: Semaphore::new(PARALLEL),
            rng: Mutex::new(rng),
            state: Mutex::default(),
        }
    }

    /// Songs come from the artist pages, two requests at a time, for the first six artists. An answer is kept until
    /// the app closes; a failed one isn't asked again for five minutes.
    pub async fn load(&self, artists: &[PickedArtist]) -> (Vec<PickedArtist>, Vec<Song>) {
        let got = join_all(artists.iter().take(MAX_ARTISTS).map(|a| self.one(a))).await;
        let rest = artists.iter().skip(MAX_ARTISTS).cloned();
        let shown = got.iter().map(|(a, _)| a.clone()).chain(rest).collect();
        (shown, mix(got.into_iter().map(|(_, s)| s).collect()))
    }

    /// The songs already known, with no request, so Home can drop a removed artist's songs at once.
    pub fn known(&self, artists: &[PickedArtist]) -> Vec<Song> {
        let st = self.state.lock().unwrap();
        mix(artists
            .iter()
            .take(MAX_ARTISTS)
            .map(|a| st.cache.get(&a.key()).map(|e| e.1.clone()).unwrap_or_default())
            .collect())
    }

    /// Some of the first six have no songs yet.
    pub fn missing(&self, artists: &[PickedArtist]) -> bool {
        let st = self.state.lock().unwrap();
        artists
            .iter()
            .take(MAX_ARTISTS)
            .any(|a| !st.cache.contains_key(&a.key()))
    }

    /// Forget every artist not in `artists`.
    pub fn keep_only(&self, artists: &[PickedArtist]) {
        let keys: HashSet<String> = artists.iter().map(PickedArtist::key).collect();
        let mut st = self.state.lock().unwrap();
        st.cache.retain(|k, _| keys.contains(k));
        st.failed_at.retain(|k, _| keys.contains(k));
    }

    async fn one(&self, a: &PickedArtist) -> Entry {
        let key = a.key();
        {
            let st = self.state.lock().unwrap();
            if let Some(e) = st.cache.get(&key) {
                return e.clone();
            }
            if st.failed_at.get(&key).is_some_and(|t| (self.now)() - t < RETRY_MS) {
                return (a.clone(), vec![]);
            }
        }
        let _permit = self.gate.acquire().await.expect("gate is never closed");
        match self.fetch(a).await {
            Ok(e) => {
                let mut st = self.state.lock().unwrap();
                st.cache.insert(key.clone(), e.clone());
                st.failed_at.remove(&key);
                e
            }
            Err(_) => {
                self.state.lock().unwrap().failed_at.insert(key, (self.now)());
                (a.clone(), vec![])
            }
        }
    }

    async fn fetch(&self, a: &PickedArtist) -> Result<Entry> {
        let link = if a.url.trim().is_empty() {
            lookup_artist(self.catalog.as_ref(), &a.name)
                .await?
                .ok_or(SourceError::NotFound)?
        } else {
            a.link()
        };
        let picked = PickedArtist {
            name: a.name.clone(),
            url: link.url.clone(),
            thumbnail_url: link.thumbnail_url.clone().or_else(|| a.thumbnail_url.clone()),
        };
        let page = self.catalog.artist(&link).await?;
        let mut songs: Vec<Song> = page.top_songs.into_iter().map(|t| t.song).collect();
        if let Some(all) = &page.all_songs
            && let Ok(p) = self.catalog.page(all).await
        {
            songs.extend(p.songs.into_iter().map(|t| t.song));
        }
        let mut seen = HashSet::new();
        songs.retain(|s| seen.insert(s.id.clone()));
        if songs.is_empty() {
            return Err(SourceError::NotFound);
        }
        songs.shuffle(&mut *self.rng.lock().unwrap());
        songs.truncate(PER_ARTIST);
        Ok((picked, songs))
    }
}

/// One from each artist in turn, so the row isn't three songs of the first artist.
fn mix(lists: Vec<Vec<Song>>) -> Vec<Song> {
    let mut seen = HashSet::new();
    (0..PER_ARTIST)
        .flat_map(|i| lists.iter().filter_map(move |l| l.get(i)))
        .filter(|s| seen.insert(s.id.clone()))
        .cloned()
        .collect()
}

/// The artist page whose name is `name` (any case), or the first result when none matches.
pub async fn lookup_artist(catalog: &dyn Catalog, name: &str) -> Result<Option<PageLink>> {
    let found = catalog.search_pages(name, SearchType::Artists).await?;
    let exact = found.iter().position(|l| l.name.to_lowercase() == name.to_lowercase());
    Ok(exact.map_or_else(|| found.first(), |i| found.get(i)).cloned())
}

/// List checks running at once across every tile, so opening several quickly doesn't flood YouTube.
static CHECKS: Semaphore = Semaphore::const_new(4);
/// Each query's playlists, found once per run.
static MOODS: OnceLock<Mutex<HashMap<String, Vec<PageLink>>>> = OnceLock::new();

/// A search finds lists that open with nothing or one song, so they are checked four at a time in the search's order
/// until `enough` have five songs or more. Nothing because every check failed is the connection: an error.
pub async fn mood_lists(catalog: &dyn Catalog, query: &str, enough: usize) -> Result<Vec<PageLink>> {
    let cache = MOODS.get_or_init(Default::default);
    if let Some(hit) = cache.lock().unwrap().get(query) {
        return Ok(hit.clone());
    }
    let (mut urls, mut names) = (HashSet::new(), HashSet::new());
    let found: Vec<PageLink> = catalog
        .search_pages(query, SearchType::Playlists)
        .await?
        .into_iter()
        .filter(|l| urls.insert(l.url.clone()) && names.insert(l.name.trim().to_lowercase()))
        .filter(|l| !l.name.to_lowercase().contains("karaoke"))
        .collect();
    let mut passed = vec![];
    let mut failure = None;
    for group in found.chunks(4) {
        if passed.len() >= enough {
            break;
        }
        let counts = join_all(group.iter().map(|l| async {
            let _p = CHECKS.acquire().await.expect("checks is never closed");
            catalog.playable_songs(l).await
        }))
        .await;
        for (l, c) in group.iter().zip(counts) {
            match c {
                Ok(n) if n >= 5 => passed.push(l.clone()),
                Ok(_) => {}
                Err(e) => failure = Some(e),
            }
        }
    }
    if let Some(e) = &failure
        && passed.is_empty()
    {
        return Err(e.clone());
    }
    passed.truncate(enough);
    if failure.is_none() || passed.len() >= enough {
        cache.lock().unwrap().insert(query.into(), passed.clone());
    }
    Ok(passed)
}

/// The newest album or single of each of the first `MAX_ARTISTS` artists, newest year first. An artist whose page fails
/// is skipped; every one failing is an error.
pub async fn new_from(catalog: &dyn Catalog, artists: &[PickedArtist]) -> Result<Vec<PageLink>> {
    let got = join_all(artists.iter().take(MAX_ARTISTS).map(|a| async {
        let link = if a.url.trim().is_empty() {
            lookup_artist(catalog, &a.name).await?.ok_or(SourceError::NotFound)?
        } else {
            a.link()
        };
        let page = catalog.artist(&link).await?;
        // the newest year wins; an album wins a tie with a single
        let newest = page.singles.into_iter().chain(page.albums).max_by_key(|l| l.year);
        Ok(newest.map(|mut l| {
            l.by = a.name.clone();
            l
        }))
    }))
    .await;
    let mut out = vec![];
    let mut failure = None;
    for g in got {
        match g {
            Ok(Some(l)) => out.push(l),
            Ok(None) => {}
            Err(e) => failure = Some(e),
        }
    }
    match failure {
        Some(e) if out.is_empty() => Err(e),
        _ => {
            out.sort_by_key(|l| std::cmp::Reverse(l.year));
            Ok(out)
        }
    }
}
