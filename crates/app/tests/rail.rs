use app::testkit::with_fake_cx;
use app::window::rail::{RAIL_ITEMS, rail_lit, view};
use app::{LibraryView, NavStack, Route, Tab};
use engine::{id_at, testing};
use model::PlaylistId;
use sources::{PageLink, SearchType};

#[test]
fn items() {
    assert_eq!(
        RAIL_ITEMS.map(|i| i.0),
        [Tab::Home, Tab::Search, Tab::Library, Tab::Radio, Tab::Settings]
    );
    assert_eq!(
        RAIL_ITEMS.map(|i| i.1),
        ["Home", "Search", "Library", "Radio", "Settings"]
    );
    assert_eq!(
        RAIL_ITEMS.map(|i| i.2),
        [Some("C 1"), Some("C K"), Some("C 3"), None, Some("C ,")]
    );
}

#[test]
fn lit_follows_the_walk() {
    let mut n = NavStack::new(Route::Home);
    n.go(Route::Found(PageLink {
        kind: SearchType::Albums,
        url: "https://example.test/a".into(),
        name: "a".into(),
        by: "x".into(),
        thumbnail_url: None,
        songs: None,
        year: None,
    }));
    assert_eq!(rail_lit(&n), Tab::Home);
    n.tab(Route::Playlist(PlaylistId(1)));
    assert_eq!(rail_lit(&n), Tab::Library);
    n.tab(NavStack::root_of(Tab::Library));
    assert_eq!(n.current(), &Route::Library(LibraryView::Songs));
}

#[test]
fn layout() {
    with_fake_cx(|cx| {
        let mut ui = testing::ui_only();
        for _ in 0..2 {
            testing::layout(&mut ui, 1280.0, 800.0, |ui| {
                engine::div().w_pct(1.0).h_pct(1.0).child(view(ui, cx))
            });
        }
        let home = ui.rect(id_at("rail.item", 0)).expect("home");
        assert_eq!((home.x, home.y, home.w, home.h), (12.0, 82.0, 40.0, 40.0));
        let search = ui.rect(id_at("rail.item", 1)).expect("search");
        assert_eq!(search.y, 128.0);
        let settings = ui.rect(id_at("rail.item", 4)).expect("settings");
        assert_eq!(settings.y + settings.h, 800.0 - 18.0);
    });
}
