use app::pages::song_list::{Msg as ListMsg, artist_counts, popular_shown, show_all_label};
use app::testkit::{harness, song};
use app::{LoadKey, LoadValue, Msg, NavMsg, Route};
use sources::{ArtistPage, PageLink, SearchType, Track};

fn link(kind: SearchType, name: &str) -> PageLink {
    PageLink {
        kind,
        url: format!("https://music.youtube.com/{name}"),
        name: name.into(),
        by: String::new(),
        thumbnail_url: None,
        songs: None,
        year: None,
    }
}

fn artist(songs: u32, albums: usize, singles: usize) -> ArtistPage {
    let l = |n: &str| link(SearchType::Albums, n);
    ArtistPage {
        link: link(SearchType::Artists, "Frank Ocean"),
        photo_url: None,
        songs_total: Some(songs),
        top_songs: (0..songs)
            .map(|i| Track {
                song: song(&format!("s{i}")),
                album: None,
                is_video: false,
            })
            .collect(),
        all_songs: None,
        albums: (0..albums).map(|i| l(&format!("a{i}"))).collect(),
        singles: (0..singles).map(|i| l(&format!("e{i}"))).collect(),
        videos: vec![],
        fans_also_like: vec![],
    }
}

#[test]
fn counts() {
    assert_eq!(artist_counts(&artist(48, 3, 5)), "48 songs · 3 albums · 5 singles");
    assert_eq!(artist_counts(&artist(48, 3, 0)), "48 songs · 3 albums");
    assert_eq!(artist_counts(&artist(48, 1, 1)), "48 songs · 1 album · 1 single");
}

#[test]
fn show_all() {
    let mut h = harness();
    let a = artist(48, 3, 5);
    let l = a.link.clone();
    h.send(Msg::Nav(NavMsg::Go(Route::Found(l.clone()))));
    h.send(Msg::Loaded(LoadKey::Artist(l, 0), Ok(LoadValue::Artist(a))));
    assert_eq!(popular_shown(48, h.state.pages.list.show_all), 10);
    assert_eq!(show_all_label(48, false).as_deref(), Some("Show all 48"));
    h.send(Msg::List(ListMsg::ShowAll));
    assert_eq!(popular_shown(48, h.state.pages.list.show_all), 48);
    assert_eq!(show_all_label(48, true), None);
    assert_eq!(show_all_label(7, false), None);
}

#[test]
fn opening_asks_for_the_artist_and_cards_open_pages() {
    let mut h = harness();
    let a = artist(12, 1, 0);
    let l = a.link.clone();
    let fx = h.send(Msg::Nav(NavMsg::Go(Route::Found(l.clone())))).to_vec();
    assert_eq!(fx, [app::Effect::Load(LoadKey::Artist(l.clone(), 0))]);
    h.send(Msg::Loaded(LoadKey::Artist(l, 0), Ok(LoadValue::Artist(a.clone()))));
    h.send(Msg::List(ListMsg::Open(a.albums[0].clone())));
    assert_eq!(h.state.nav.current(), &Route::Found(a.albums[0].clone()));
}

#[test]
fn no_select_on_artist() {
    // the artist view never builds the select line: it has no `Select songs` start and no picks
    let mut h = harness();
    let a = artist(12, 0, 0);
    let l = a.link.clone();
    h.send(Msg::Nav(NavMsg::Go(Route::Found(l.clone()))));
    h.send(Msg::Loaded(LoadKey::Artist(l, 0), Ok(LoadValue::Artist(a))));
    assert!(!h.state.ui.picks.active);
}
