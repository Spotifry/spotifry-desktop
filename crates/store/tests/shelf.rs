use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use jiff::tz::TimeZone;
use model::{Song, SongId};
use store::*;

const MIN: i64 = 60_000;
const DAY: i64 = 24 * 60 * MIN;
const T0: i64 = 1_800_000_000_000;

type Marks = Arc<Mutex<Option<(Settings, Vec<String>)>>>;

#[derive(Clone, Default)]
struct FakeSource {
    related: Arc<Mutex<HashMap<String, Vec<Song>>>>,
    search: Arc<Mutex<HashMap<String, Song>>>,
    calls: Arc<Mutex<Vec<String>>>,
    failing: Arc<Mutex<bool>>,
    /// On the first `related` call, these songs get marked "Not this song" (a change made while a build runs).
    mark_on_call: Marks,
}

impl SimilarSource for FakeSource {
    async fn first_song(&self, query: &str) -> Option<Song> {
        self.search.lock().unwrap().get(query).cloned()
    }
    async fn related(&self, seed: &Song) -> std::result::Result<Vec<Song>, String> {
        self.calls.lock().unwrap().push(seed.id.0.clone());
        if let Some((settings, ids)) = self.mark_on_call.lock().unwrap().take() {
            ids.iter().for_each(|i| settings.set_not_suggested(i, true));
        }
        if *self.failing.lock().unwrap() {
            return Err("offline".into());
        }
        Ok(self
            .related
            .lock()
            .unwrap()
            .get(&seed.id.0)
            .cloned()
            .unwrap_or_default())
    }
}

fn song(id: &str, artist: &str) -> Song {
    Song {
        id: SongId(id.into()),
        title: format!("Song {id}"),
        artist: artist.into(),
        duration_sec: 200,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

fn song_of(id: &str) -> Song {
    song(id, &format!("Artist {id}"))
}

struct Rig {
    db: Db,
    prefs: PrefsFile,
    settings: Settings,
    source: FakeSource,
    shelf: ForYouShelf<FakeSource>,
}

fn rig() -> Rig {
    let (db, prefs, source) = (Db::open_in_memory(), PrefsFile::in_memory(), FakeSource::default());
    let settings = Settings::new(prefs.clone());
    let shelf = shelf_of(&db, &prefs, &settings, &source);
    Rig {
        db,
        prefs,
        settings,
        source,
        shelf,
    }
}

fn shelf_of(db: &Db, prefs: &PrefsFile, settings: &Settings, source: &FakeSource) -> ForYouShelf<FakeSource> {
    ForYouShelf::new(
        db.clone(),
        prefs.clone(),
        settings.clone(),
        source.clone(),
        TimeZone::UTC,
        Some(5),
    )
}

impl Rig {
    fn listen(&self, id: &str, at: i64, seconds: u32, skipped: bool) {
        self.db.upsert_song(&song_of(id)).unwrap();
        self.db
            .insert_listen(&Listen {
                started_at: at,
                song_id: SongId(id.into()),
                seconds_heard: seconds,
                skipped,
            })
            .unwrap();
    }

    /// `n` songs h0.. heard in full two days ago, each with 10 similar songs nobody heard.
    fn history(&self, n: usize) {
        for i in 0..n {
            self.listen(&format!("h{i}"), T0 - 2 * DAY + i as i64, 200, false);
            self.source.related.lock().unwrap().insert(
                format!("h{i}"),
                (0..10).map(|j| song_of(&format!("n{i}-{j}"))).collect(),
            );
        }
    }

    fn shown(&self) -> Option<Vec<String>> {
        self.shelf
            .shown()
            .borrow()
            .as_ref()
            .map(|v| v.iter().map(|s| s.id.0.clone()).collect())
    }

    fn stored(&self) -> Option<String> {
        self.prefs.get_string("for_you")
    }

    fn calls(&self) -> Vec<String> {
        self.source.calls.lock().unwrap().clone()
    }
}

fn new_ones(ids: &[String]) -> usize {
    ids.iter().filter(|i| i.starts_with('n')).count()
}

#[tokio::test]
async fn builds_and_stores_a_list() {
    let r = rig();
    r.history(12);
    assert!(r.shelf.rebuild_if_due(T0).await);
    let ids = r.shown().unwrap();
    assert_eq!(ids.len(), 24);
    assert_eq!(new_ones(&ids), 18);
    assert!(r.stored().is_some());
    let b = shelf_of(&r.db, &r.prefs, &r.settings, &r.source);
    b.load_stored().unwrap();
    let again: Vec<String> = b
        .shown()
        .borrow()
        .as_ref()
        .unwrap()
        .iter()
        .map(|s| s.id.0.clone())
        .collect();
    assert_eq!(ids, again);
}

#[tokio::test]
async fn not_due_within_a_minute_or_without_change() {
    let r = rig();
    r.history(12);
    assert!(r.shelf.rebuild_if_due(T0).await);
    assert!(!r.shelf.rebuild_if_due(T0 + 30_000).await);
    assert!(!r.shelf.rebuild_if_due(T0 + 10 * MIN).await);
    assert!(r.shelf.rebuild_if_due(T0 + 31 * MIN).await);
}

#[tokio::test]
async fn two_skips_or_four_plays_make_it_due() {
    let r = rig();
    r.history(12);
    assert!(r.shelf.rebuild_if_due(T0).await);
    let t = T0 + 2 * MIN;
    r.listen("x1", t - MIN, 5, true);
    assert!(!r.shelf.rebuild_if_due(t).await);
    r.listen("x2", t - MIN + 1, 5, true);
    assert!(r.shelf.rebuild_if_due(t).await);
    let t = t + 2 * MIN;
    for i in 1..=3 {
        r.listen(&format!("p{i}"), t - MIN + i, 200, false);
    }
    assert!(!r.shelf.rebuild_if_due(t).await);
    r.listen("p4", t - MIN + 4, 200, false);
    assert!(r.shelf.rebuild_if_due(t).await);
}

#[tokio::test]
async fn uses_cached_related_under_7_days() {
    let r = rig();
    r.history(12);
    r.shelf.rebuild_if_due(T0).await;
    assert_eq!(r.calls().len(), 8);
    let mut t = T0 + 31 * MIN;
    assert!(r.shelf.rebuild_if_due(t).await);
    // a seed asked for in the last 7 days is never asked for again
    let calls = r.calls();
    assert_eq!(
        calls.len(),
        calls.iter().collect::<std::collections::HashSet<_>>().len()
    );
    t += 8 * DAY;
    assert!(r.shelf.rebuild_if_due(t).await);
    let calls = r.calls();
    assert!(calls.len() > calls.iter().collect::<std::collections::HashSet<_>>().len());
    *r.source.failing.lock().unwrap() = true;
    t += 8 * DAY;
    assert!(r.shelf.rebuild_if_due(t).await);
    assert_eq!(new_ones(&r.shown().unwrap()), 18);
}

#[tokio::test]
async fn offline_build_does_not_replace_a_good_list() {
    let r = rig();
    r.history(12);
    r.shelf.rebuild_if_due(T0).await;
    let before = r.shown();
    let kept = r.stored();
    for i in 0..12 {
        r.db.replace_related(&format!("h{i}"), &[]).unwrap();
    }
    *r.source.failing.lock().unwrap() = true;
    r.shelf.rebuild_if_due(T0 + 31 * MIN).await;
    assert_eq!(r.shown(), before);
    assert_eq!(r.stored(), kept);
}

#[tokio::test]
async fn clearing_history_hides_the_shelf() {
    let r = rig();
    r.history(12);
    r.shelf.rebuild_if_due(T0).await;
    r.db.clear_listening().unwrap();
    r.shelf.on_listens_changed(r.db.listen_count().unwrap(), T0 + MIN).await;
    assert_eq!(r.shown(), Some(vec![]));
    assert!(r.stored().is_none());
}

#[tokio::test]
async fn dont_suggest_drops_the_song_now_and_later() {
    let r = rig();
    r.history(12);
    r.shelf.rebuild_if_due(T0).await;
    let id = r.shown().unwrap().into_iter().find(|i| i.starts_with('n')).unwrap();
    r.settings.set_not_suggested(&id, true);
    r.shelf.dont_suggest(&id);
    assert!(!r.shown().unwrap().contains(&id));
    assert!(!r.stored().unwrap().contains(&id));
    for k in 1..=5 {
        r.shelf.rebuild_if_due(T0 + k * 31 * MIN).await;
        assert!(!r.shown().unwrap().contains(&id));
    }
}

#[tokio::test]
async fn little_history_uses_saved_and_picked_artists() {
    let r = rig();
    for i in 0..3 {
        r.listen(&format!("h{i}"), T0 - 2 * DAY + i, 200, false);
    }
    for i in 0..5 {
        let id = format!("s{i}");
        r.db.upsert_song(&song_of(&id)).unwrap();
        r.db.mark_saved(&id, Path::new(&format!("/f/{id}")), None, 1).unwrap();
        r.source
            .related
            .lock()
            .unwrap()
            .insert(id, (0..10).map(|j| song_of(&format!("n{i}-{j}"))).collect());
    }
    r.settings.change_picked_artists(
        &[],
        &[PickedArtist {
            name: "Zed".into(),
            url: "https://music.youtube.com/channel/z".into(),
            thumbnail_url: None,
        }],
    );
    r.source.search.lock().unwrap().insert("Zed".into(), song("z1", "Zed"));
    r.source
        .related
        .lock()
        .unwrap()
        .insert("z1".into(), (0..10).map(|j| song_of(&format!("nz-{j}"))).collect());
    r.shelf.rebuild_if_due(T0).await;
    assert!(r.calls().iter().any(|c| c.starts_with('s')));
    assert!(!r.shown().unwrap().is_empty());
    // a seed's similar songs are looked up once, so every seed ever drawn shows up in the calls
    for k in 1..=10 {
        if r.calls().contains(&"z1".to_string()) {
            return;
        }
        r.shelf.rebuild_if_due(T0 + k * 31 * MIN).await;
    }
    assert!(
        r.calls().contains(&"z1".to_string()),
        "the picked artist's song was never a seed"
    );
}

#[tokio::test]
async fn too_little_of_anything_hides_the_shelf() {
    let r = rig();
    for i in 0..2 {
        r.listen(&format!("h{i}"), T0 - 2 * DAY + i, 200, false);
    }
    r.shelf.rebuild_if_due(T0).await;
    assert_eq!(r.shown(), Some(vec![]));
}

#[tokio::test]
async fn local_seed_without_match_gives_no_candidates() {
    let r = rig();
    r.history(12);
    r.source.related.lock().unwrap().insert("h0".into(), vec![]);
    r.shelf.rebuild_if_due(T0).await;
    assert_eq!(r.shown().unwrap().len(), 24);
}

#[tokio::test]
async fn a_failing_build_does_not_panic() {
    let r = rig();
    r.history(12);
    *r.source.failing.lock().unwrap() = true;
    // nothing similar can be fetched: the build ends with an empty list, never a panic
    r.shelf.rebuild_if_due(T0).await;
    assert!(r.shown().is_some());
}

#[tokio::test]
async fn nothing_stored_stays_loading_until_the_first_build() {
    let r = rig();
    r.history(12);
    r.shelf.load_stored().unwrap();
    assert_eq!(r.shown(), None);
    r.shelf.rebuild_if_due(T0).await;
    assert_eq!(r.shown().unwrap().len(), 24);
}

#[tokio::test]
async fn songs_marked_during_a_build_stay_out() {
    let r = rig();
    r.history(12);
    let marked: Vec<String> = (0..6).flat_map(|i| (0..10).map(move |j| format!("n{i}-{j}"))).collect();
    *r.source.mark_on_call.lock().unwrap() = Some((r.settings.clone(), marked.clone()));
    r.shelf.rebuild_if_due(T0).await;
    let ids = r.shown().unwrap();
    assert!(!ids.is_empty());
    assert!(!ids.iter().any(|i| marked.contains(i)));
    assert!(
        !r.stored()
            .unwrap()
            .rsplit('\n')
            .next()
            .unwrap()
            .split(',')
            .any(|i| marked.iter().any(|m| m == i))
    );
}

fn ids(v: &ShelfView) -> Option<Vec<String>> {
    v.shown()
        .borrow()
        .as_ref()
        .map(|l| l.iter().map(|s| s.id.0.clone()).collect())
}

fn one(id: &str) -> Vec<Song> {
    vec![song_of(id)]
}

#[test]
fn touched_row_waits_until_home_is_left() {
    let v = ShelfView::default();
    v.offer(one("a"));
    v.home_visible(true);
    v.touched();
    v.offer(one("b"));
    assert_eq!(ids(&v), Some(vec!["a".into()]));
    v.home_visible(false);
    assert_eq!(ids(&v), Some(vec!["b".into()]));
}

#[test]
fn untouched_row_swaps_while_visible() {
    let v = ShelfView::default();
    v.offer(one("a"));
    v.home_visible(true);
    v.offer(one("b"));
    assert_eq!(ids(&v), Some(vec!["b".into()]));
}

#[test]
fn leaving_home_forgets_the_touch() {
    let v = ShelfView::default();
    v.home_visible(true);
    v.touched();
    v.home_visible(false);
    v.home_visible(true);
    v.offer(one("b"));
    assert_eq!(ids(&v), Some(vec!["b".into()]));
}
