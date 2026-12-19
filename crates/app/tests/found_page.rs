use app::pages::song_list::{Msg as ListMsg, NOTHING, error_text, found_kicker, save_plan};
use app::testkit::{harness, song};
use app::{Effect, LoadKey, LoadValue, Msg, NavMsg, PlaylistOp, Route};
use sources::{PageContent, PageLink, SearchType, Track};
use std::collections::HashSet;

fn link() -> PageLink {
    PageLink {
        kind: SearchType::Albums,
        url: "https://www.youtube.com/playlist?list=OLAK".into(),
        name: "Blonde".into(),
        by: "Frank Ocean".into(),
        thumbnail_url: None,
        songs: Some(2),
        year: Some(2016),
    }
}

fn content(kind: &str, year: Option<u16>, n: usize) -> PageContent {
    PageContent {
        name: "Blonde".into(),
        by: "Frank Ocean".into(),
        kind: kind.into(),
        year,
        thumbnail_url: None,
        songs: (0..n)
            .map(|i| Track {
                song: song(&format!("s{i}")),
                album: None,
                is_video: false,
            })
            .collect(),
    }
}

fn opened(n: usize) -> app::testkit::Harness {
    let mut h = harness();
    h.send(Msg::Nav(NavMsg::Go(Route::Found(link()))));
    let key = LoadKey::Page(link(), 0);
    h.send(Msg::Loaded(key, Ok(LoadValue::Page(content("Album", Some(2016), n)))));
    h
}

#[test]
fn kickers() {
    assert_eq!(found_kicker(&content("Album", Some(2016), 0)), "Album · 2016");
    assert_eq!(found_kicker(&content("Single", None, 0)), "Single");
    assert_eq!(found_kicker(&content("Playlist", None, 0)), "Playlist");
}

#[test]
fn opening_never_plays() {
    let mut h = harness();
    let fx = h.send(Msg::Nav(NavMsg::Go(Route::Found(link()))));
    assert_eq!(fx, [Effect::Load(LoadKey::Page(link(), 0))]);
    // going back to it asks nothing again
    let fx = h.send(Msg::Nav(NavMsg::Go(Route::Found(link()))));
    assert!(fx.is_empty());
}

#[test]
fn error_and_retry() {
    let mut h = harness();
    h.send(Msg::Nav(NavMsg::Go(Route::Found(link()))));
    h.send(Msg::Loaded(LoadKey::Page(link(), 0), Err("offline".into())));
    assert_eq!(
        error_text("Blonde"),
        "Couldn't open Blonde. Check your connection, then try again."
    );
    let fx = h.send(Msg::List(ListMsg::Retry));
    assert_eq!(fx, [Effect::Load(LoadKey::Page(link(), 1))]);
}

#[test]
fn nothing_to_play() {
    let mut h = opened(0);
    assert_eq!(NOTHING, "Nothing to play here.");
    assert!(h.send(Msg::List(ListMsg::PlayAll)).is_empty());
    assert!(h.send(Msg::List(ListMsg::SaveAsPlaylist)).is_empty());
}

#[test]
fn plays_from_the_page_name() {
    let mut h = opened(3);
    let fx = h.send(Msg::List(ListMsg::Shuffle));
    assert!(matches!(fx, [Effect::Player(_)]));
}

#[test]
fn save_as_playlist() {
    let mut h = opened(2);
    let fx = h.send(Msg::List(ListMsg::SaveAsPlaylist)).to_vec();
    let [Effect::Playlist(PlaylistOp::SaveAs { name, songs })] = &fx[..] else {
        panic!("{fx:?}")
    };
    assert_eq!((name.as_str(), songs.len()), ("Blonde", 2));
}

#[test]
fn plan_leaves_saved_out() {
    let songs = vec![song("a"), song("b")];
    let saved: HashSet<_> = [songs[0].id.clone()].into();
    let (fresh, already) = save_plan(&songs, &saved);
    assert_eq!((fresh.len(), already), (1, 1));
}

#[test]
fn artist_click_asks_once() {
    let mut h = opened(1);
    let fx = h.send(Msg::List(ListMsg::OpenArtist));
    assert_eq!(fx, [Effect::Load(LoadKey::ArtistLookup("Frank Ocean".into()))]);
}
