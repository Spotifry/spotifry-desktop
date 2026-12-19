//! The For you shelf: builds the list from listening, keeps each seed's similar songs in the `related` table, stores
//! the last list in the prefs under `for_you` and rebuilds when the listening has changed enough.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::sync::Mutex;

use jiff::tz::TimeZone;
use model::{Song, SongId};
use rand::SeedableRng;
use rand::rngs::StdRng;
use tokio::sync::watch;

use crate::{
    Db, ForYouList, LISTEN_SEC, MIN_LIST, MIN_SCORED, MIN_SEEDS, PrefsFile, RECENT_MS, Related, Result, SEEDS,
    Settings, WINDOW_DAYS, Weighted, artist_taste, blocked, build_list, known_songs, new_candidates, pick_seeds,
    taste_scores, weighted_order,
};

/// Since the last build: this many skips or this many songs heard make a new one due; so does this much time.
pub const REBUILD_SKIPS: usize = 2;
pub const REBUILD_PLAYS: usize = 4;
pub const STALE_MS: i64 = 1_800_000;
/// Never two builds closer than this.
pub const MIN_GAP_MS: i64 = 60_000;
/// A build with fewer new songs than this doesn't replace a stored list that has more (offline, source down).
pub const KEEP_IF_NEW_BELOW: usize = 9;
/// A seed's similar songs are asked for again after this many days.
pub const RELATED_MAX_AGE_DAYS: i64 = 7;

const DAY_MS: i64 = 86_400_000;
const KEY: &str = "for_you";

/// What the shelf asks the music source for (the app implements it over the catalogue).
pub trait SimilarSource: Send + Sync {
    fn first_song(&self, query: &str) -> impl Future<Output = Option<Song>> + Send;
    fn related(&self, seed: &Song) -> impl Future<Output = std::result::Result<Vec<Song>, String>> + Send;
}

#[derive(Default)]
struct ViewState {
    pending: Option<Vec<Song>>,
    visible: bool,
    touched: bool,
}

/// What the row shows. A new list shows at once unless the row was touched (scrolled, clicked) while Home is open;
/// then it waits until Home is left, so the row never changes under a finger.
pub struct ShelfView {
    shown: watch::Sender<Option<Vec<Song>>>,
    state: Mutex<ViewState>,
}

impl Default for ShelfView {
    fn default() -> Self {
        ShelfView {
            shown: watch::channel(None).0,
            state: Mutex::new(ViewState::default()),
        }
    }
}

impl ShelfView {
    fn lock(&self) -> std::sync::MutexGuard<'_, ViewState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `None` until a list was read or built; an empty list hides the row.
    pub fn shown(&self) -> watch::Receiver<Option<Vec<Song>>> {
        self.shown.subscribe()
    }

    pub fn offer(&self, list: Vec<Song>) {
        let mut s = self.lock();
        if s.visible && s.touched {
            s.pending = Some(list);
        } else {
            s.pending = None;
            self.shown.send_replace(Some(list));
        }
    }

    pub fn home_visible(&self, visible: bool) {
        let mut s = self.lock();
        s.visible = visible;
        if !visible {
            s.touched = false;
            if let Some(p) = s.pending.take() {
                self.shown.send_replace(Some(p));
            }
        }
    }

    pub fn touched(&self) {
        self.lock().touched = true;
    }

    pub fn remove(&self, id: &str) {
        let mut s = self.lock();
        if let Some(p) = s.pending.as_mut() {
            p.retain(|x| x.id.0 != id);
        }
        self.shown.send_modify(|v| {
            if let Some(v) = v {
                v.retain(|x| x.id.0 != id);
            }
        });
    }
}

struct Stored {
    built_at: i64,
    new_count: usize,
    ids: Vec<String>,
}

struct BuildState {
    last_attempt: Option<i64>,
    rng: StdRng,
}

pub struct ForYouShelf<S: SimilarSource> {
    db: Db,
    prefs: PrefsFile,
    settings: Settings,
    source: S,
    tz: TimeZone,
    view: ShelfView,
    build: tokio::sync::Mutex<BuildState>,
}

impl<S: SimilarSource> ForYouShelf<S> {
    pub fn new(db: Db, prefs: PrefsFile, settings: Settings, source: S, tz: TimeZone, seed: Option<u64>) -> Self {
        let rng = seed.map_or_else(|| StdRng::from_rng(&mut rand::rng()), StdRng::seed_from_u64);
        ForYouShelf {
            db,
            prefs,
            settings,
            source,
            tz,
            view: ShelfView::default(),
            build: tokio::sync::Mutex::new(BuildState {
                last_attempt: None,
                rng,
            }),
        }
    }

    pub fn shown(&self) -> watch::Receiver<Option<Vec<Song>>> {
        self.view.shown()
    }

    fn read_stored(&self) -> Option<Stored> {
        let text = self.prefs.get_string(KEY)?;
        let p: Vec<&str> = text.split('\n').collect();
        if p.len() != 3 {
            return None;
        }
        Some(Stored {
            built_at: p[0].parse().ok()?,
            new_count: p[1].parse().unwrap_or(0),
            ids: p[2].split(',').filter(|s| !s.is_empty()).map(String::from).collect(),
        })
    }

    fn write_stored(&self, s: &Stored) {
        let text = format!("{}\n{}\n{}", s.built_at, s.new_count, s.ids.join(","));
        if let Err(e) = self.prefs.edit().put_string(KEY, Some(&text)).commit() {
            log::warn!("could not save the for you list: {e}");
        }
    }

    /// The stored list, in its order; songs no longer in the database are dropped. Nothing stored: the row stays
    /// loading until the first build.
    pub fn load_stored(&self) -> Result<()> {
        let Some(s) = self.read_stored() else { return Ok(()) };
        let ids: Vec<SongId> = s.ids.iter().map(|i| SongId(i.clone())).collect();
        let by_id: HashMap<String, Song> = self
            .db
            .songs_by_ids(&ids)?
            .into_iter()
            .map(|s| (s.id.0.clone(), s))
            .collect();
        self.view
            .offer(s.ids.iter().filter_map(|i| by_id.get(i).cloned()).collect());
        Ok(())
    }

    /// `count` listens in the log: none means it was cleared, which empties the shelf.
    pub async fn on_listens_changed(&self, count: u64, now: i64) {
        if count == 0 {
            if let Err(e) = self.prefs.edit().remove(KEY).commit() {
                log::warn!("could not clear the for you list: {e}");
            }
            self.view.offer(vec![]);
            return;
        }
        self.rebuild_if_due(now).await;
    }

    pub fn home_visible(&self, visible: bool) {
        self.view.home_visible(visible);
    }

    pub fn row_touched(&self) {
        self.view.touched();
    }

    /// Out of the row now and out of the stored list; the "Don't suggest" list keeps it out of later builds.
    pub fn dont_suggest(&self, song_id: &str) {
        self.view.remove(song_id);
        if let Some(mut s) = self.read_stored().filter(|s| s.ids.iter().any(|i| i == song_id)) {
            s.ids.retain(|i| i != song_id);
            self.write_stored(&s);
        }
    }

    /// Builds a new list when one is due. True when a build ran.
    pub async fn rebuild_if_due(&self, now: i64) -> bool {
        let mut st = self.build.lock().await;
        if st.last_attempt.is_some_and(|t| now - t < MIN_GAP_MS) {
            return false;
        }
        let stored = self.read_stored();
        if let Some(s) = stored.as_ref().filter(|s| now - s.built_at <= STALE_MS) {
            let Ok(since) = self.db.listens_since(s.built_at + 1) else {
                return false;
            };
            let skips = since.iter().filter(|l| l.skipped).count();
            let plays = since.iter().filter(|l| l.seconds_heard >= LISTEN_SEC).count();
            if skips < REBUILD_SKIPS && plays < REBUILD_PLAYS {
                return false;
            }
        }
        st.last_attempt = Some(now);
        let (list, known) = match self.build(now, &mut st.rng).await {
            Ok(b) => b,
            Err(e) => {
                log::warn!("for you build failed: {e}");
                if self.view.shown.borrow().is_none() {
                    self.view.offer(vec![]);
                }
                return false;
            }
        };
        // "Not this song" may have been chosen while the build ran
        let no = self.settings.not_suggested();
        let songs: Vec<Song> = list.songs.into_iter().filter(|s| !no.contains(&s.id.0)).collect();
        let list = if songs.len() < MIN_LIST {
            ForYouList {
                songs: vec![],
                new_count: 0,
            }
        } else {
            let new_count = songs.iter().filter(|s| !known.contains(&s.id.0)).count();
            ForYouList { songs, new_count }
        };
        if list.new_count < KEEP_IF_NEW_BELOW && stored.is_some_and(|s| s.new_count > list.new_count) {
            return true;
        }
        self.write_stored(&Stored {
            built_at: now,
            new_count: list.new_count,
            ids: list.songs.iter().map(|s| s.id.0.clone()).collect(),
        });
        self.view.offer(list.songs);
        true
    }

    async fn build(&self, now: i64, rng: &mut StdRng) -> Result<(ForYouList, HashSet<String>)> {
        let listens = self.db.listens_since(now - WINDOW_DAYS * DAY_MS)?;
        let saved = self.db.saved_songs()?;
        let saved_ids: HashSet<String> = saved.iter().map(|s| s.id.0.clone()).collect();
        let list_ids: HashSet<String> = self.db.song_ids_in_playlists()?.into_iter().map(|i| i.0).collect();
        let scores = taste_scores(&listens, &saved_ids, &list_ids, now, &self.tz);
        let not_suggested: HashSet<String> = self.settings.not_suggested().into_iter().collect();
        let blocked = blocked(&listens, &not_suggested, now);

        let mut entities: BTreeMap<String, Song> = BTreeMap::new();
        for s in listens.iter().filter_map(|l| l.song.clone()).chain(saved) {
            entities.insert(s.id.0.clone(), s);
        }
        let missing: Vec<SongId> = list_ids
            .iter()
            .filter(|i| !entities.contains_key(*i))
            .map(|i| SongId(i.clone()))
            .collect();
        for s in self.db.songs_by_ids(&missing)? {
            entities.insert(s.id.0.clone(), s);
        }

        let scored: Vec<Weighted> = scores
            .iter()
            .filter_map(|(id, v)| {
                entities.get(id).map(|s| Weighted {
                    song: s.clone(),
                    weight: *v,
                })
            })
            .filter(|w| !blocked.blocks(&w.song))
            .collect();
        let seeds = if scored.len() >= MIN_SCORED {
            pick_seeds(&scored, rng)
        } else {
            let pool = self.fallback_pool(&scored, &entities, &list_ids, &blocked, rng).await;
            pick_seeds(&pool, rng)
        };
        let known_ids: HashSet<String> = saved_ids.union(&list_ids).chain(scores.keys()).cloned().collect();
        if seeds.len() < MIN_SEEDS {
            return Ok((
                ForYouList {
                    songs: vec![],
                    new_count: 0,
                },
                known_ids,
            ));
        }

        let mut related = BTreeMap::new();
        for seed in &seeds {
            related.insert(seed.id.0.clone(), self.similar(seed, now).await?);
        }
        let heard: HashSet<String> = self.db.listen_play_counts()?.into_iter().map(|(i, _)| i.0).collect();
        let taste = artist_taste(&scores, |id| entities.get(id).map(|s| s.artist.clone()));
        let fresh = new_candidates(&related, &heard, &known_ids, &blocked, &taste);
        let played_lately: HashSet<String> = listens
            .iter()
            .filter(|l| l.started_at >= now - RECENT_MS)
            .map(|l| l.song_id.0.clone())
            .collect();
        let all: Vec<Song> = entities.values().cloned().collect();
        let known = known_songs(&scores, &all, &saved_ids, &list_ids, &played_lately, &blocked);
        Ok((build_list(&fresh, &known, rng), known_ids))
    }

    /// Thin history: every scored, saved and playlist song and the top song of each picked artist, all equal, shuffled.
    async fn fallback_pool(
        &self,
        scored: &[Weighted],
        entities: &BTreeMap<String, Song>,
        list_ids: &HashSet<String>,
        blocked: &crate::Blocked,
        rng: &mut StdRng,
    ) -> Vec<Weighted> {
        let mut songs: Vec<Song> = scored.iter().map(|w| w.song.clone()).collect();
        songs.extend(
            entities
                .values()
                .filter(|s| s.saved_at.is_some() || list_ids.contains(&s.id.0))
                .cloned(),
        );
        for a in self.settings.picked_artists().iter().take(SEEDS) {
            songs.extend(self.source.first_song(&a.name).await);
        }
        let mut seen = HashSet::new();
        songs.retain(|s| seen.insert(s.id.0.clone()) && !blocked.blocks(s));
        let pool: Vec<Weighted> = songs.into_iter().map(|song| Weighted { song, weight: 1.0 }).collect();
        // all weigh the same, so this is a plain shuffle
        weighted_order(&pool, |_| 1.0, rng)
    }

    /// The seed's similar songs: the kept list while it is under `RELATED_MAX_AGE_DAYS` days old, else asked for again;
    /// the old list when that fails.
    async fn similar(&self, seed: &Song, now: i64) -> Result<Vec<Song>> {
        let kept = self.db.related_for(&seed.id.0)?;
        if kept
            .first()
            .is_some_and(|k| now - k.fetched_at < RELATED_MAX_AGE_DAYS * DAY_MS)
        {
            return self.songs_of(&kept);
        }
        let Ok(fetched) = self.source.related(seed).await else {
            return self.songs_of(&kept);
        };
        let mut seen = HashSet::new();
        let list: Vec<Song> = fetched.into_iter().filter(|s| seen.insert(s.id.clone())).collect();
        for s in &list {
            self.db.upsert_song(s)?;
        }
        let rows: Vec<Related> = list
            .iter()
            .enumerate()
            .map(|(i, s)| Related {
                seed_id: seed.id.clone(),
                song_id: s.id.clone(),
                position: i as i32,
                fetched_at: now,
            })
            .collect();
        self.db.replace_related(&seed.id.0, &rows)?;
        Ok(list)
    }

    fn songs_of(&self, rows: &[Related]) -> Result<Vec<Song>> {
        let ids: Vec<SongId> = rows.iter().map(|r| r.song_id.clone()).collect();
        let by_id: HashMap<SongId, Song> = self
            .db
            .songs_by_ids(&ids)?
            .into_iter()
            .map(|s| (s.id.clone(), s))
            .collect();
        Ok(ids.iter().filter_map(|i| by_id.get(i).cloned()).collect())
    }
}
