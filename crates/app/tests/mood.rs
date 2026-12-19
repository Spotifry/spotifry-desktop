use app::pages::mood::{ALL_DAY, MOODS, Msg, NIGHT_DRIVE, cache_rule, find, mood_lists_in};
use app::testkit::harness;
use app::{Effect, LoadKey, LoadValue, Msg as AppMsg, Route};
use async_trait::async_trait;
use model::Song;
use sources::{ArtistPage, Catalog, FakeSources, PageContent, PageLink, Result, SearchType, Suggestions, Track};
use std::sync::Mutex;

#[test]
fn the_sixteen_moods() {
    assert_eq!(MOODS.len(), 16);
    let first = MOODS[0];
    assert_eq!(
        (first.name, first.query, first.color),
        ("Chill", "chill hits", 0x15594C)
    );
    let last = MOODS[15];
    assert_eq!(
        (last.name, last.query, last.color),
        ("Dance", "electronic dance hits", 0x005A68)
    );
    assert_eq!(find("Night drive"), Some(NIGHT_DRIVE));
    assert_eq!(find("All day"), Some(ALL_DAY));
    assert_eq!(find("nope"), None);
}

struct Spy {
    inner: FakeSources,
    asked: Mutex<Vec<String>>,
}

#[async_trait]
impl Catalog for Spy {
    async fn search(&self, q: &str, k: SearchType) -> Result<Vec<Track>> {
        self.inner.search(q, k).await
    }
    async fn search_pages(&self, q: &str, k: SearchType) -> Result<Vec<PageLink>> {
        self.asked.lock().unwrap().push(q.into());
        self.inner.search_pages(q, k).await
    }
    async fn suggestions(&self, q: &str) -> Suggestions {
        self.inner.suggestions(q).await
    }
    async fn page(&self, l: &PageLink) -> Result<PageContent> {
        self.inner.page(l).await
    }
    async fn artist(&self, l: &PageLink) -> Result<ArtistPage> {
        self.inner.artist(l).await
    }
    async fn playable_songs(&self, l: &PageLink) -> Result<usize> {
        self.inner.playable_songs(l).await
    }
    async fn related(&self, s: &Song) -> Result<Vec<Song>> {
        self.inner.related(s).await
    }
}

#[tokio::test]
async fn mood_lists_asks_with_the_moods_query() {
    let spy = Spy {
        inner: FakeSources::sample(),
        asked: Mutex::new(vec![]),
    };
    let _ = mood_lists_in(&spy, &MOODS[2], 10).await;
    assert_eq!(*spy.asked.lock().unwrap(), ["workout music playlist"]);
}

fn link(n: usize) -> PageLink {
    PageLink {
        kind: SearchType::Playlists,
        url: format!("https://example.test/{n}"),
        name: format!("L{n}"),
        by: String::new(),
        thumbnail_url: None,
        songs: None,
        year: None,
    }
}

#[test]
fn cache_rule_keeps_only_full_answers() {
    assert!(cache_rule(&Ok((0..10).map(link).collect()), 10));
    assert!(!cache_rule(&Ok((0..9).map(link).collect()), 10));
    assert!(!cache_rule(&Err("offline".into()), 10));
}

#[test]
fn a_short_answer_is_asked_again_on_the_next_visit() {
    let mut h = harness();
    let fx = h.send(AppMsg::Mood(Msg::Open("Chill"))).to_vec();
    assert_eq!(fx, [Effect::Load(LoadKey::Mood("Chill", 0))]);
    assert_eq!(h.state.nav.current(), &Route::MoodList("Chill"));
    // still asking: no second question
    assert!(h.send(AppMsg::Mood(Msg::Open("Chill"))).is_empty());
    h.send(AppMsg::Loaded(
        LoadKey::Mood("Chill", 0),
        Ok(LoadValue::Pages(vec![link(1)])),
    ));
    let fx = h.send(AppMsg::Mood(Msg::Open("Chill"))).to_vec();
    assert_eq!(fx, [Effect::Load(LoadKey::Mood("Chill", 1))]);
    h.send(AppMsg::Loaded(
        LoadKey::Mood("Chill", 1),
        Ok(LoadValue::Pages((0..10).map(link).collect())),
    ));
    assert!(h.send(AppMsg::Mood(Msg::Open("Chill"))).is_empty());
}

#[test]
fn retry_asks_again_and_a_list_opens_found() {
    let mut h = harness();
    h.send(AppMsg::Mood(Msg::Open("Jazz")));
    h.send(AppMsg::Loaded(LoadKey::Mood("Jazz", 0), Err("offline".into())));
    let fx = h.send(AppMsg::Mood(Msg::Retry)).to_vec();
    assert_eq!(fx, [Effect::Load(LoadKey::Mood("Jazz", 1))]);
    let fx = h.send(AppMsg::Mood(Msg::OpenList(link(3)))).to_vec();
    assert_eq!(h.state.nav.current(), &Route::Found(link(3)));
    // the playlist asks for its songs, or it sits on "Opening…"
    assert_eq!(fx, [Effect::Load(LoadKey::Page(link(3), 0))]);
}
