use app::{LibraryData, LibraryView, NavStack, Route, Tab, back_title};
use engine::Move;
use model::PlaylistId;
use sources::{PageLink, SearchType};

fn link_named(name: &str) -> PageLink {
    PageLink {
        kind: SearchType::Albums,
        url: "https://example.test/a".into(),
        name: name.into(),
        by: "x".into(),
        thumbnail_url: None,
        songs: None,
        year: None,
    }
}

fn link() -> PageLink {
    link_named("Album")
}

#[test]
fn go_then_back() {
    let mut n = NavStack::new(Route::Home);
    n.go(Route::Radio);
    assert_eq!(n.last_move(), Move::Deeper);
    assert!(n.back());
    assert_eq!(n.current(), &Route::Home);
    assert_eq!(n.last_move(), Move::Back);
}

#[test]
fn go_same_is_noop() {
    let mut n = NavStack::new(Route::Home);
    let k = n.key();
    n.go(Route::Home);
    assert_eq!(n.key(), k);
}

#[test]
fn tab_starts_over_and_drops_keys() {
    let mut n = NavStack::new(Route::Home);
    let k0 = n.key();
    n.go(Route::Radio);
    let k1 = n.key();
    n.tab(Route::Search);
    assert_eq!(n.take_dropped(), vec![k0, k1]);
    assert_eq!(n.previous(), None);
}

#[test]
fn tab_on_own_root_is_noop() {
    let mut n = NavStack::new(Route::Home);
    n.tab(Route::Home);
    assert!(n.take_dropped().is_empty());
}

#[test]
fn page_opened_alone_backs_to_its_tab() {
    let mut n = NavStack::new(Route::Playlist(PlaylistId(3)));
    assert_eq!(n.previous(), Some(Route::Library(LibraryView::Songs)));
    assert!(n.back());
    assert_eq!(n.current(), &Route::Library(LibraryView::Songs));
}

#[test]
fn back_at_root_is_false() {
    let mut n = NavStack::new(Route::Home);
    assert!(!n.back());
}

#[test]
fn replace_is_no_step() {
    let mut n = NavStack::new(Route::Home);
    n.go(Route::Library(LibraryView::Songs));
    n.replace(Route::Library(LibraryView::Playlists));
    assert!(n.back());
    assert_eq!(n.current(), &Route::Home);
}

#[test]
fn lit_tab() {
    let mut n = NavStack::new(Route::Home);
    n.go(Route::Found(link()));
    assert_eq!(n.page(), Tab::Home);
    n.tab(Route::Library(LibraryView::Songs));
    assert_eq!(n.page(), Tab::Library);
}

#[test]
fn back_titles() {
    let d = LibraryData::default();
    assert_eq!(back_title(&Route::Artists, &d), "Your artists");
    assert_eq!(back_title(&Route::Playlist(PlaylistId(9)), &d), "Playlist");
    assert_eq!(back_title(&Route::Found(link_named("Blonde")), &d), "Blonde");
}

#[test]
fn forward_returns_what_back_left_until_you_go_elsewhere() {
    let mut n = NavStack::new(Route::Home);
    n.go(Route::Radio);
    let k = n.key();
    assert!(n.back());
    assert!(n.forward());
    assert_eq!((n.current(), n.key()), (&Route::Radio, k));
    assert!(n.back());
    n.go(Route::Settings);
    assert!(!n.forward());
    assert_eq!(n.take_dropped(), vec![k]);
}
