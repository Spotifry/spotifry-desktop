use app::pages::home_layout::{Layout, Section};
use app::testkit::Harness;
use app::{Feed, Load, LoadKey};

fn asked(h: &Harness, feed: Feed) -> bool {
    !matches!(h.state.loaded.get(&LoadKey::Discover(feed, 0)), Load::Missing)
}

fn frames(h: &mut Harness) {
    for _ in 0..6 {
        h.frame();
    }
}

#[test]
fn visible_shelves_ask_and_a_failed_answer_hides_them() {
    let mut h = Harness::start(1280, 800);
    frames(&mut h);
    let (code, _) = app::pages::home_discover::country();
    assert!(asked(&h, Feed::Charts(code)));
    assert!(asked(&h, Feed::Fresh));
    assert!(asked(&h, Feed::Mixes));
    // no network in the fake services: the answers fail and the shelves stay away
    assert!(matches!(
        h.state.loaded.get(&LoadKey::Discover(Feed::Fresh, 0)),
        Load::Failed(_)
    ));
    assert!(!h.has_text("New music videos"));
}

#[test]
fn hidden_shelves_are_never_fetched() {
    let mut h = Harness::start(1280, 800);
    let settings = h.settings();
    let mut layout = Layout::read(&settings);
    for s in Section::MOVABLE {
        let discovery = !matches!(
            s,
            Section::Keep | Section::Recent | Section::ForYou | Section::Playlists | Section::Artists | Section::Most
        );
        if discovery && layout.shown(s) {
            layout = layout.toggled(s);
        }
    }
    layout.write(&settings);
    frames(&mut h);
    let (code, _) = app::pages::home_discover::country();
    for feed in [Feed::Charts(code), Feed::Charts("ZZ"), Feed::Fresh, Feed::Mixes] {
        assert!(!asked(&h, feed.clone()), "{feed:?} was fetched while hidden");
    }
    assert!(matches!(h.state.loaded.get(&LoadKey::Mood("Energy", 0)), Load::Missing));
}

fn fresh(h: &mut Harness) {
    h.state.player.song = None;
    h.state.player.queue.clear();
    h.state.data.recent.clear();
}

#[test]
fn fresh_home_asks_for_artists_until_one_is_picked() {
    let mut h = Harness::start(1280, 800);
    frames(&mut h);
    fresh(&mut h);
    frames(&mut h);
    assert!(h.has_text("Pick your artists"));
    h.settings().change_picked_artists(
        &[],
        &[store::PickedArtist {
            name: "SZA".into(),
            url: "https://www.youtube.com/channel/UC1".into(),
            thumbnail_url: None,
        }],
    );
    frames(&mut h);
    assert!(!h.has_text("Pick your artists"));
    assert!(h.has_text("Your artists"));
}
