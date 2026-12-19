use app::pages::search::{
    FAIL_TEXT, JumpItem, Msg as SearchMsg, SearchKind, add_recent, empty_text, jump_items, search, suggest_parts,
    tile_line,
};
use app::testkit::{fake_state, harness, song};
use app::{AppState, Effect, Msg, Route};
use audio::local_matches;
use model::{Playlist, PlaylistId, Song};
use sources::{PageLink, SearchType};

fn song_ta(title: &str, artist: &str) -> Song {
    Song {
        title: title.into(),
        artist: artist.into(),
        ..song("x")
    }
}

fn link(kind: SearchType, name: &str, by: &str, songs: Option<u32>) -> PageLink {
    PageLink {
        kind,
        url: format!("https://example.test/{name}"),
        name: name.into(),
        by: by.into(),
        thumbnail_url: None,
        songs,
        year: None,
    }
}

fn album(name: &str, by: &str) -> PageLink {
    link(SearchType::Albums, name, by, None)
}

fn artist(name: &str) -> PageLink {
    link(SearchType::Artists, name, "", None)
}

fn playlist_link(songs: Option<u32>) -> PageLink {
    link(SearchType::Playlists, "Mix", "", songs)
}

fn search_msg(words: &str) -> Msg {
    Msg::Search(SearchMsg::Recent(words.into()))
}

fn state() -> AppState {
    fake_state()
}

fn state_with_playlist(name: &str, songs: u32) -> AppState {
    let mut s = fake_state();
    s.data.playlists = vec![store::PlaylistRow {
        playlist: Playlist {
            id: PlaylistId(1),
            name: name.into(),
            created_at: 0,
            cover: None,
            name_style: None,
            name_logo: None,
            logo_tint: false,
            name_show: None,
        },
        song_count: songs,
        saved_count: 0,
    }];
    s
}

#[test]
fn local_matches_need_every_word() {
    let s = [song_ta("Nights", "Frank Ocean"), song_ta("Night", "Other")];
    assert_eq!(local_matches(&s, "frank night", 5).len(), 1);
    assert!(local_matches(&s, "  ", 5).is_empty());
}

#[test]
fn recent_searches() {
    let l = add_recent(&["blonde".into()], "Blonde");
    assert_eq!(l, ["Blonde"]);
    assert_eq!(add_recent(&[], "!!!"), Vec::<String>::new());
    assert_eq!(
        add_recent(&(0..10).map(|i| i.to_string()).collect::<Vec<_>>(), "x").len(),
        10
    );
}

#[test]
fn blank_search_does_nothing() {
    assert!(search("   ").is_empty());
}

#[test]
fn search_runs_again() {
    let mut h = harness();
    h.send(search_msg("frank"));
    let r1 = h.state.pages.search.run;
    h.send(search_msg("frank"));
    assert_eq!(h.state.pages.search.run, r1 + 1);
    assert_eq!(h.state.nav.current(), &Route::Search);
    assert_eq!(h.state.pages.search.term, "frank");
}

#[test]
fn a_search_asks_once_per_run() {
    let mut h = harness();
    let first = h.send(search_msg("frank")).to_vec();
    assert!(first.iter().any(|e| matches!(e, Effect::Load(_))));
    assert!(first.iter().any(|e| matches!(e, Effect::Pref(_))));
    // asking again for the same run fetches nothing
    assert!(h.send(Msg::Search(SearchMsg::Ask)).is_empty());
    // a retry is a new run
    assert!(
        h.send(Msg::Search(SearchMsg::Retry))
            .iter()
            .any(|e| matches!(e, Effect::Load(_)))
    );
}

#[test]
fn suggestion_bold_rest() {
    assert_eq!(
        suggest_parts("frank o", "frank ocean blonde"),
        ("frank o".into(), "cean blonde".into())
    );
    assert_eq!(suggest_parts("x", "abc"), ("".into(), "abc".into()));
    assert_eq!(suggest_parts("FRANK", "frank ocean"), ("frank".into(), " ocean".into()));
}

#[test]
fn jump_list_order() {
    let items = jump_items(&state_with_playlist("Gym", 12), "gy");
    assert!(matches!(items.last(), Some(JumpItem::SearchFor(q)) if q == "gy"));
    assert!(
        items
            .iter()
            .any(|i| matches!(i, JumpItem::Playlist(_, hint) if hint == "12 songs"))
    );
}

#[test]
fn go_to_matches() {
    assert!(
        jump_items(&state(), "moo")
            .iter()
            .any(|i| matches!(i, JumpItem::GoTo("Moods and genres", _)))
    );
}

#[test]
fn tile_lines() {
    assert_eq!(tile_line(&album("Blonde", "Frank Ocean")), "Album · Frank Ocean");
    assert_eq!(tile_line(&artist("Tulus")), "Artist");
    assert_eq!(tile_line(&playlist_link(Some(42))), "Playlist · 42 songs");
}

#[test]
fn error_and_empty_words() {
    assert_eq!(empty_text(SearchKind::Videos), "No music videos found.");
    assert_eq!(FAIL_TEXT, "Couldn't search. Check your connection, then try again.");
}

#[test]
fn nothing_typed_opens_no_list() {
    // the page's own recent chips show them (mockup), so the dropdown doesn't repeat them over the page
    let mut s = state();
    s.pages.search.recent = (0..6).map(|i| format!("q{i}")).collect();
    assert!(jump_items(&s, "").is_empty());
}

#[test]
fn your_songs_are_distinct_and_capped() {
    let mut s = state();
    let songs: Vec<Song> = (0..8)
        .map(|i| Song {
            title: format!("Night {i}"),
            ..song(&format!("n{i}"))
        })
        .collect();
    s.data.saved = songs.clone();
    s.data.recent = songs;
    let n = jump_items(&s, "night")
        .iter()
        .filter(|i| matches!(i, JumpItem::Song(..)))
        .count();
    assert_eq!(n, 5);
}

#[test]
fn picking_a_row_moves_and_picks() {
    let mut h = harness();
    h.send(Msg::Search(SearchMsg::Edit("moo".into())));
    h.send(Msg::Search(SearchMsg::ListMove(1)));
    assert_eq!(h.state.pages.search.sel, Some(0));
    // up from the top stays at the top
    h.send(Msg::Search(SearchMsg::ListMove(-1)));
    assert_eq!(h.state.pages.search.sel, Some(0));
    // the last row is "Search for", reached by moving up from nothing
    h.state.pages.search.sel = None;
    h.send(Msg::Search(SearchMsg::ListMove(-1)));
    let n = jump_items(&h.state, "moo").len();
    assert_eq!(h.state.pages.search.sel, Some(n - 1));
    h.send(Msg::Search(SearchMsg::ListPick));
    assert_eq!(h.state.pages.search.term, "moo");
}

#[test]
fn kind_stays_for_the_session() {
    let mut h = harness();
    h.send(Msg::Search(SearchMsg::Kind(SearchKind::Albums)));
    h.send(search_msg("frank"));
    h.send(search_msg("tulus"));
    assert_eq!(h.state.pages.search.kind, SearchKind::Albums);
}

fn draws(state: &AppState) {
    use app::Page;
    app::testkit::with_state_cx(state, |cx| {
        let mut page = app::pages::search::SearchPage::new();
        let mut ui = engine::testing::ui_only();
        for _ in 0..3 {
            engine::testing::layout(&mut ui, 1280.0, 800.0, |ui| page.view(ui, cx));
        }
    });
}

#[test]
fn every_view_draws() {
    use app::{LoadKey, LoadValue};
    // idle, with recent searches
    let mut s = state();
    s.pages.search.recent = vec!["sza".into(), "lofi".into()];
    draws(&s);
    // typing: the list is open
    s.pages.search.field = "gy".into();
    s.pages.search.open_list = true;
    draws(&s);
    // searching
    s.pages.search.term = "frank".into();
    s.pages.search.run = 1;
    s.loaded.start(&LoadKey::Search {
        q: "frank".into(),
        kind: SearchKind::Songs,
        run: 1,
    });
    draws(&s);
    let key = |kind| LoadKey::Search {
        q: "frank".into(),
        kind,
        run: 1,
    };
    // songs, with one from the music folder
    s.data.folder_songs = vec![song_ta("Frank song", "Frank Ocean")];
    s.loaded.finish(
        key(SearchKind::Songs),
        Ok(LoadValue::Tracks(vec![sources::Track {
            song: song("a"),
            album: Some("Blonde".into()),
            is_video: false,
        }])),
    );
    draws(&s);
    // albums
    s.pages.search.kind = SearchKind::Albums;
    s.loaded.finish(
        key(SearchKind::Albums),
        Ok(LoadValue::Pages(vec![album("Blonde", "Frank Ocean"), artist("x")])),
    );
    draws(&s);
    // nothing found, and a failure
    s.pages.search.kind = SearchKind::Artists;
    s.loaded.finish(key(SearchKind::Artists), Ok(LoadValue::Pages(vec![])));
    draws(&s);
    s.pages.search.kind = SearchKind::Playlists;
    s.loaded.finish(key(SearchKind::Playlists), Err("offline".into()));
    draws(&s);
}
