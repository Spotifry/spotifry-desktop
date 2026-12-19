use app::pages::library::{Msg as LibMsg, playlist_card_line, playlist_order, tilde};
use app::testkit::{fake_state, harness, song};
use app::{Dialog, Effect, Msg, Route};
use model::{Playlist, PlaylistId};
use std::path::Path;
use store::PlaylistRow;

fn row(songs: u32, saved: u32) -> PlaylistRow {
    PlaylistRow {
        playlist: Playlist {
            id: PlaylistId(1),
            name: "x".into(),
            created_at: 0,
            cover: None,
            name_style: None,
            name_logo: None,
            logo_tint: false,
            name_show: None,
        },
        song_count: songs,
        saved_count: saved,
    }
}

fn named(id: i64, made: i64) -> PlaylistRow {
    let mut r = row(1, 1);
    r.playlist.id = PlaylistId(id);
    r.playlist.created_at = made;
    r
}

#[test]
fn card_lines() {
    assert_eq!(playlist_card_line(&row(24, 20)), "24 songs · 20 saved");
    assert_eq!(playlist_card_line(&row(1, 1)), "1 song · 1 saved");
    assert_eq!(playlist_card_line(&row(0, 0)), "No songs yet");
}

#[test]
fn home_is_a_tilde() {
    assert_eq!(tilde(Path::new("/home/a/Music"), Path::new("/home/a")), "~/Music");
    assert_eq!(tilde(Path::new("/srv/Music"), Path::new("/home/a")), "/srv/Music");
}

#[test]
fn new_playlist_opens_dialog() {
    let mut h = harness();
    assert_eq!(
        h.send(Msg::Library(LibMsg::NewPlaylist)),
        [Effect::Dialog(Dialog::NewPlaylist {
            open_after: true,
            then_add: None
        })]
    );
    assert_eq!(h.send(Msg::Library(LibMsg::Import)), [Effect::Dialog(Dialog::Import)]);
}

#[test]
fn pick_folder() {
    let mut h = harness();
    assert_eq!(h.send(Msg::Library(LibMsg::PickFolder)), [Effect::PickMusicFolder]);
}

#[test]
fn playlists_by_newest_listen_then_newest_made() {
    let mut s = fake_state();
    s.data.playlists = vec![named(1, 10), named(2, 30), named(3, 20)];
    // playlist 3 holds the newest listen, 1 an older one; 2 was never played
    s.data.cover_rows = vec![
        (PlaylistId(1), song("old")),
        (PlaylistId(3), song("new")),
        (PlaylistId(2), song("never")),
    ];
    s.data.recent = vec![song("new"), song("old")];
    let ids: Vec<i64> = playlist_order(&s).iter().map(|r| r.playlist.id.0).collect();
    assert_eq!(ids, [3, 1, 2]);
}

#[test]
fn opening_and_playing_a_playlist() {
    let mut h = harness();
    h.state.data.playlists = vec![named(1, 10)];
    h.state.data.cover_rows = vec![(PlaylistId(1), song("a")), (PlaylistId(1), song("b"))];
    h.send(Msg::Library(LibMsg::OpenPlaylist(PlaylistId(1))));
    assert_eq!(h.state.nav.current(), &Route::Playlist(PlaylistId(1)));
    let e = h.send(Msg::Library(LibMsg::PlayPlaylist(PlaylistId(1))));
    assert!(matches!(e, [Effect::Player(audio::Command::PlayList { songs, start: 0, .. })] if songs.len() == 2));
}

#[test]
fn folder_play_all_comes_from_this_computer() {
    let mut h = harness();
    h.state.data.folder_songs = vec![song("a")];
    let e = h.send(Msg::Library(LibMsg::FolderPlayAll));
    assert!(matches!(e, [Effect::Player(audio::Command::PlayList { from: Some(f), .. })] if f == "On this computer"));
    assert!(h.send(Msg::Library(LibMsg::FolderShuffle)).len() == 1);
}

#[test]
fn every_view_draws_full_and_empty() {
    use app::{LibraryView, Page};
    let mut full = fake_state();
    full.data.playlists = vec![named(1, 10), named(2, 20)];
    full.data.cover_rows = (0..5).map(|i| (PlaylistId(1), song(&format!("s{i}")))).collect();
    full.data.folder = Some("/home/a/Music".into());
    full.data.folder_songs = vec![song("f")];
    for state in [full, fake_state()] {
        for view in [LibraryView::Playlists, LibraryView::Artists, LibraryView::Folder] {
            app::testkit::with_state_cx(&state, |cx| {
                let mut page = app::pages::library::LibraryPage::new(view);
                let mut ui = engine::testing::ui_only();
                engine::testing::layout(&mut ui, 1280.0, 800.0, |ui| page.view(ui, cx));
                engine::testing::layout(&mut ui, 1280.0, 800.0, |ui| page.view(ui, cx));
            });
        }
    }
}
