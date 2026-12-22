use app::pages::song_list::matching;
use app::testkit::{Harness, song};
use model::{Playlist, PlaylistId};
use store::PlaylistRow;

#[test]
fn title_or_artist_in_any_case() {
    let mut songs = vec![song("a"), song("b"), song("c")];
    songs[1].artist = "Bruno Mars".into();
    assert_eq!(matching(&songs, " BRUNO "), [1]);
    assert_eq!(matching(&songs, "song c"), [2]);
    assert_eq!(matching(&songs, ""), [0, 1, 2]);
    assert!(matching(&songs, "zzz").is_empty());
}

#[test]
fn a_found_song_plays_from_its_place_in_the_whole_list() {
    let mut h = Harness::start(1280, 800);
    h.frame();
    let id = PlaylistId(1);
    h.state.data.playlists = vec![PlaylistRow {
        playlist: Playlist {
            id,
            name: "chill".into(),
            created_at: 1,
            cover: None,
            name_style: None,
            name_logo: None,
            logo_tint: false,
            name_show: None,
        },
        song_count: 3,
        saved_count: 0,
    }];
    h.state.data.cover_rows = ["a", "b", "c"].map(|n| (id, song(n))).to_vec();
    h.send(app::Msg::Nav(app::NavMsg::Go(app::Route::Playlist(id))));
    h.click(engine::id("playlist.search"));
    h.type_text("song c");
    h.click(engine::sub(engine::id("playlist.row"), 2));
    h.wait_for_command(|c| matches!(c, audio::Command::PlayList { start: 2, songs, .. } if songs.len() == 3));
}
