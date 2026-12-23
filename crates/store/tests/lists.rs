use model::{PlaylistId, Song, SongId};
use store::{LastStation, PlaylistOrder, PlaylistOrders, PrefsFile, RadioFavourites, RecentSearches, song_matches};

fn song(title: &str, artist: &str) -> Song {
    Song {
        id: SongId(format!("{title}{artist}")),
        title: title.into(),
        artist: artist.into(),
        duration_sec: 1,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

fn titles(v: &[Song]) -> Vec<&str> {
    v.iter().map(|s| s.title.as_str()).collect()
}

#[test]
fn orders_arrange_like_the_menu() {
    let v = vec![song("b", "Z"), song("A", "y"), song("c", "Z"), song("a", "Z")];
    assert_eq!(titles(&PlaylistOrder::Title.arrange(v.clone())), ["A", "a", "b", "c"]);
    assert_eq!(titles(&PlaylistOrder::Artist.arrange(v.clone())), ["A", "a", "b", "c"]);
    assert_eq!(titles(&PlaylistOrder::Custom.arrange(v.clone())), ["b", "A", "c", "a"]);
    assert_eq!(titles(&PlaylistOrder::Recent.arrange(v)), ["b", "A", "c", "a"]);
    assert_eq!(PlaylistOrder::Title.label(), "Song name A–Z");
    assert_eq!(PlaylistOrder::Artist.label(), "Artist A–Z");
}

#[test]
fn order_is_kept_per_playlist() {
    let o = PlaylistOrders::new(PrefsFile::in_memory());
    assert_eq!(o.get(PlaylistId(3)), PlaylistOrder::Custom);
    o.set(PlaylistId(3), PlaylistOrder::Title);
    assert_eq!(o.get(PlaylistId(3)), PlaylistOrder::Title);
    assert_eq!(o.get(PlaylistId(4)), PlaylistOrder::Custom);
    assert_eq!(PlaylistOrders::key(PlaylistId(3)), "playlist_order_3");
}

#[test]
fn unknown_order_is_custom() {
    let p = PrefsFile::in_memory();
    p.edit().put_string("playlist_order_1", Some("NOPE")).commit().unwrap();
    assert_eq!(PlaylistOrders::new(p).get(PlaylistId(1)), PlaylistOrder::Custom);
}

#[test]
fn song_matches_every_word_anywhere() {
    let s = song("Bohemian Rhapsody", "Queen");
    assert!(song_matches(&s, "queen rhap"));
    assert!(!song_matches(&s, "queen x"));
    assert!(song_matches(&s, ""));
}

#[test]
fn station_text_is_kept_as_written() {
    let p = PrefsFile::in_memory();
    let f = RadioFavourites::new(p.clone());
    assert_eq!(f.raw(), None);
    p.edit()
        .put_string("radio_favourites", Some(r#"[{"a": 1}]"#))
        .commit()
        .unwrap();
    assert_eq!(RadioFavourites::new(p.clone()).raw().as_deref(), Some(r#"[{"a": 1}]"#));
    let l = LastStation::new(p);
    l.set_raw(Some(r#"{"a":1}"#));
    assert_eq!(l.raw().as_deref(), Some(r#"{"a":1}"#));
    l.set_raw(None);
    assert_eq!(l.raw(), None);
}

#[test]
fn recent_searches_newest_first_max_10() {
    let r = RecentSearches::new(PrefsFile::in_memory());
    for i in 0..12 {
        r.add(&format!("q{i}"));
    }
    let l = r.list();
    assert_eq!(l.len(), 10);
    assert_eq!((l[0].as_str(), l[9].as_str()), ("q11", "q2"));
    r.clear();
    r.add("  Queen ");
    r.add("x");
    r.add("queen");
    assert_eq!(r.list(), ["queen", "x"]);
    r.add("!!");
    assert_eq!(r.list().len(), 2);
    r.remove("x");
    assert_eq!(r.list(), ["queen"]);
    r.clear();
    assert!(r.list().is_empty());
}
