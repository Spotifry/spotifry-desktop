use app::pages::artists::{Msg as ArtistMsg, done, next_lookups, results, searchable, toggle_pick};
use app::testkit::harness;
use app::{Effect, Load, LoadKey, LoadValue, Msg};
use sources::{PageLink, SearchType};
use std::time::Duration;
use store::PickedArtist;

fn artist(name: &str, url: &str) -> PickedArtist {
    PickedArtist {
        name: name.into(),
        url: url.into(),
        thumbnail_url: None,
    }
}

fn link(n: usize) -> PageLink {
    PageLink {
        kind: SearchType::Artists,
        url: format!("https://example.test/{n}"),
        name: format!("Artist {n}"),
        by: String::new(),
        thumbnail_url: None,
        songs: None,
        year: None,
    }
}

#[test]
fn toggle_keys_by_trimmed_lowercase_name() {
    let picked = vec![artist("Tulus", "u")];
    assert!(toggle_pick(&picked, &artist("  tulus ", "")).is_empty());
    assert_eq!(toggle_pick(&picked, &artist("Raisa", "r")).len(), 2);
}

#[test]
fn done_keeps_the_settings_copy() {
    let out = done(
        &[artist("Tulus", ""), artist("Raisa", "r")],
        &[artist("tulus ", "https://found")],
    );
    assert_eq!(out, [artist("tulus ", "https://found"), artist("Raisa", "r")]);
}

#[test]
fn a_search_needs_a_letter_or_digit() {
    assert!(!searchable("!!"));
    assert!(searchable("a"));
}

#[test]
fn search_debounced() {
    let mut h = harness();
    let after = |e: &[Effect]| match e {
        [Effect::After(w, m)] => (*w, (**m).clone()),
        other => panic!("{other:?}"),
    };
    let (w1, first) = after(h.send(Msg::Artists(ArtistMsg::Edit("tu".into()))));
    let (w2, second) = after(h.send(Msg::Artists(ArtistMsg::Edit("tulus".into()))));
    assert_eq!((w1, w2), (Duration::from_millis(400), Duration::from_millis(400)));
    assert!(h.send(first).is_empty());
    let key = LoadKey::ArtistSearch("tulus".into());
    assert_eq!(h.send(second), [Effect::Load(key.clone())]);
    let links = (0..15).map(link).collect();
    h.send(Msg::Loaded(key, Ok(LoadValue::Pages(links))));
    let Load::Ready(found) = results(&h.state) else {
        panic!("not ready")
    };
    assert_eq!(found.len(), 12);
}

#[test]
fn starters_load_three_at_a_time() {
    let mut h = harness();
    assert_eq!(next_lookups(&h.state).len(), 3);
    assert_eq!(h.send(Msg::Artists(ArtistMsg::Pump)).len(), 3);
    assert!(next_lookups(&h.state).is_empty());
    h.send(Msg::Loaded(
        LoadKey::ArtistLookup(store::STARTER_ARTISTS[0].into()),
        Ok(LoadValue::Link(None)),
    ));
    assert_eq!(next_lookups(&h.state).len(), 1);
}

#[test]
fn done_needs_three_on_a_first_launch() {
    let mut h = harness();
    h.send(Msg::Artists(ArtistMsg::Open {
        first: true,
        settings: vec![],
    }));
    h.send(Msg::Artists(ArtistMsg::Toggle(artist("Tulus", ""))));
    assert!(h.send(Msg::Artists(ArtistMsg::Done)).is_empty());
    for n in ["Raisa", "Hindia"] {
        h.send(Msg::Artists(ArtistMsg::Toggle(artist(n, ""))));
    }
    assert_eq!(h.send(Msg::Artists(ArtistMsg::Done)).len(), 1);
}
