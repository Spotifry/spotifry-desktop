use app::pages::song_list::{
    ListState, Msg as ListMsg, by_line, count_line, hero_title_size, sort_playlist, total_time, zoom_tile,
};
use app::testkit::{Harness, harness, song};
use app::{DataMsg, Effect, LibraryView, Msg, NavMsg, PlaylistOp, Pref, Route};
use model::{Playlist, PlaylistId, Song};
use store::{PlaylistOrder, PlaylistRow};

fn ta(title: &str, artist: &str) -> Song {
    Song {
        title: title.into(),
        artist: artist.into(),
        ..song(title)
    }
}

fn titles(v: Vec<Song>) -> Vec<String> {
    v.into_iter().map(|s| s.title).collect()
}

fn list(m: ListMsg) -> Msg {
    Msg::List(m)
}

/// Playlist 1 with three songs, opened from Library.
fn playlist_harness() -> Harness {
    let mut h = harness();
    let p = Playlist {
        id: PlaylistId(1),
        name: "Rainy days".into(),
        created_at: 0,
        cover: None,
        name_style: None,
        name_logo: None,
        logo_tint: false,
        name_show: None,
    };
    h.send(Msg::Data(DataMsg::Playlists(vec![PlaylistRow {
        playlist: p,
        song_count: 3,
        saved_count: 0,
    }])));
    h.send(Msg::Data(DataMsg::CoverRows(
        ["a", "b", "c"].map(|i| (PlaylistId(1), song(i))).into(),
    )));
    h.send(Msg::Nav(NavMsg::Tab(Route::Library(LibraryView::Songs))));
    h.send(Msg::Nav(NavMsg::Go(Route::Playlist(PlaylistId(1)))));
    h
}

#[test]
fn orders() {
    let s = [ta("b", "Y"), ta("A", "y"), ta("c", "X")];
    assert_eq!(titles(sort_playlist(&s, PlaylistOrder::Title)), ["A", "b", "c"]);
    assert_eq!(titles(sort_playlist(&s, PlaylistOrder::Artist)), ["c", "A", "b"]);
    assert_eq!(titles(sort_playlist(&s, PlaylistOrder::Recent)), ["c", "A", "b"]);
}

#[test]
fn lines() {
    assert_eq!(total_time(3_600_000), "1 hr 0 min");
    assert_eq!(total_time(2_460_000), "41 min");
    assert_eq!(
        by_line(Some("Frank Ocean"), 17, 3_600_000),
        "Frank Ocean · 17 songs · 1 hr 0 min"
    );
    assert_eq!(by_line(None, 1, 60_000), "1 song · 1 min");
    assert_eq!(count_line(17, 6, 2), "17 songs · 6 saved · 2 on this computer");
    assert_eq!(count_line(3, 0, 0), "3 songs");
}

#[test]
fn long_names_shrink() {
    assert_eq!(hero_title_size("Blonde"), 54.0);
    assert_eq!(hero_title_size(&"x".repeat(30)), 40.0);
}

#[test]
fn drag_only_in_your_order() {
    let mut h = playlist_harness();
    h.send(list(ListMsg::Order(PlaylistOrder::Title)));
    assert!(h.send(list(ListMsg::Dropped { from: 0, to: 2 })).is_empty());
    // and not before Edit order is on
    let mut h = playlist_harness();
    assert!(h.send(list(ListMsg::Dropped { from: 0, to: 2 })).is_empty());
}

#[test]
fn drop_sets_order() {
    let mut h = playlist_harness();
    h.send(list(ListMsg::EditOrder(true)));
    let e = h.send(list(ListMsg::Dropped { from: 0, to: 2 })).to_vec();
    let Effect::Playlist(PlaylistOp::SetOrder(_, ids)) = &e[0] else {
        panic!("{e:?}")
    };
    assert_eq!(ids.iter().map(|i| i.0.as_str()).collect::<Vec<_>>(), ["b", "c", "a"]);
}

#[test]
fn mix_up_offers_undo() {
    let mut h = playlist_harness();
    let e = h.send(list(ListMsg::MixUp)).to_vec();
    assert!(matches!(e[0], Effect::Playlist(PlaylistOp::SetOrder(..))));
    assert!(h.state.pages.list.undo_mix.is_some());
    let e = h.send(list(ListMsg::UndoMix)).to_vec();
    let Effect::Playlist(PlaylistOp::SetOrder(_, ids)) = &e[0] else {
        panic!("{e:?}")
    };
    assert_eq!(ids.iter().map(|i| i.0.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
    assert_eq!(h.state.pages.list, ListState::default());
}

#[test]
fn deleted_elsewhere_goes_back() {
    let mut h = playlist_harness();
    h.send(Msg::Data(DataMsg::Playlists(vec![])));
    assert_eq!(h.state.nav.current(), &Route::Library(LibraryView::Songs));
}

#[test]
fn leaving_the_page_drops_the_undo() {
    let mut h = playlist_harness();
    h.send(list(ListMsg::MixUp));
    h.send(Msg::Nav(NavMsg::Back));
    assert!(h.state.pages.list.undo_mix.is_none());
}

#[test]
fn grid_switch_is_kept() {
    let mut h = playlist_harness();
    assert!(!h.state.ui.playlist_grid);
    let e = h.send(list(ListMsg::SetGrid(true))).to_vec();
    assert_eq!(e, [Effect::Pref(Pref::PlaylistGrid(true))]);
    assert!(h.state.ui.playlist_grid);
    // opening the page again (it resets its own state) keeps the choice
    h.send(list(ListMsg::Enter(PlaylistOrder::Custom)));
    assert!(h.state.ui.playlist_grid);
    let e = h.send(list(ListMsg::SetGrid(false))).to_vec();
    assert_eq!(e, [Effect::Pref(Pref::PlaylistGrid(false))]);
}

#[test]
fn grid_zoom_stays_between_the_smallest_and_largest_tile() {
    assert_eq!(zoom_tile(180.0, 20.0), 200.0);
    assert_eq!(zoom_tile(300.0, 100.0), 320.0);
    assert_eq!(zoom_tile(140.0, -100.0), 120.0);
    let mut h = playlist_harness();
    h.send(list(ListMsg::Zoom(20.0)));
    assert_eq!(h.state.ui.grid_tile, 200.0);
    assert!(
        h.send(list(ListMsg::Zoom(1000.0)))
            .iter()
            .any(|e| *e == Effect::Pref(Pref::GridTile(320)))
    );
    // already at the end: nothing to remember
    assert!(h.send(list(ListMsg::Zoom(20.0))).is_empty());
}
