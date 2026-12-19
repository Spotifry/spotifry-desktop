use app::testkit::{Harness, fixture_lyrics};
use app::{Load, LoadKey, LoadValue, Route};
use audio::Command;
use engine::{Key, Mods, id, id_at, sub};

fn command() -> Mods {
    Mods {
        ctrl: !cfg!(target_os = "macos"),
        logo: cfg!(target_os = "macos"),
        ..Mods::default()
    }
}

#[test]
fn click_through() {
    let mut h = Harness::start(1280, 800);
    let shown = h.frame();
    assert_eq!(h.state.nav.current(), &Route::Home);
    assert!(
        shown
            .iter()
            .any(|(i, words)| *i == id_at("rail.item", 0) && words == "Home"),
        "Home in the rail: {shown:?}"
    );

    h.click(id_at("rail.item", 1));
    assert_eq!(h.state.nav.current(), &Route::Search);
    h.click(id("search.field"));
    h.type_text("frank");
    h.key(Key::Enter, Mods::default());
    let row = sub(id("search.row"), 0);
    h.wait_until("the search rows", |h| h.shows(row));
    assert!(h.shows(sub(id("search.kind"), 0)), "the Songs tab");
    // the "On this computer" / "From YouTube" headings show only when something local matched; the fakes have nothing local
    assert!(h.has_text("Songs"), "the Songs kind");
    assert!(!h.has_text("On this computer"));
    assert!(h.has_text("Nights"), "a row Nights");

    h.click(row);
    let play = h.wait_for_command(|c| matches!(c, Command::PlayList { .. }));
    let Command::PlayList { songs, start, from } = play else {
        unreachable!()
    };
    assert_eq!(start, 0);
    assert_eq!(from.as_deref(), Some("Search “frank”"));
    assert_eq!(songs[0].song.title, "Nights");
    h.wait_until("Nights playing", |h| {
        h.state.player.current().is_some_and(|s| s.title == "Nights")
    });

    h.key(Key::Space, Mods::default());
    assert_eq!(h.wait_for_command(|c| *c == Command::Toggle), Command::Toggle);

    h.key(Key::Char('4'), command());
    h.wait_until("Now playing", |h| h.state.nav.current() == &Route::NowPlaying);
    let nights = h.state.player.current().unwrap().id.clone();
    let key = LoadKey::Lyrics {
        song: nights,
        pick: None,
    };
    h.wait_until("the lyrics lines", |h| h.shows(sub(id("lyr.scroll"), 2)));
    match h.state.loaded.get(&key) {
        Load::Ready(LoadValue::Lyrics(Some(l))) => assert_eq!(l, &fixture_lyrics()),
        other => panic!("lyrics not loaded: {other:?}"),
    }

    assert!(h.has_text("First"), "the fixture's first lyrics line");

    h.key(Key::Escape, Mods::default());
    h.wait_until("back on Search", |h| {
        h.state.nav.current() == &Route::Search && h.shows(row)
    });
}

#[test]
fn tab_focus_survives_a_click() {
    let mut h = Harness::start(1280, 800);
    h.click(id_at("rail.item", 0));
    h.key(Key::Tab, Mods::default());
    h.key(Key::Tab, Mods::default());
    assert!(h.focus_ring_shown(), "Tab keeps its focus ring after a click");
}
