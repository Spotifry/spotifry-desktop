use app::pages::now_playing::{self, Msg as NpMsg, NpTab, by_line, from_line, repeat_tip, shuffle_tip};
use app::testkit::{Harness, fake_state, harness, song, with_state_cx};
use app::{AppCx, AppState, DataMsg, Msg, NavMsg, Overlay, Route, escape};
use engine::{id, testing};
use model::RepeatMode;

#[test]
fn from_line_words() {
    let mut d = audio::PlayerDetail {
        from: Some("Songs for the long drive".into()),
        ..Default::default()
    };
    assert_eq!(from_line(&d, None), "Playing from Songs for the long drive");
    assert_eq!(from_line(&d, Some("General")), "Discord · General");
    d.from = None;
    assert_eq!(from_line(&d, None), "Now playing");
}

#[test]
fn by_line_adds_the_album() {
    let mut s = song("a");
    assert_eq!(by_line(&s), "Artist");
    s.album = Some("Blue".into());
    assert_eq!(by_line(&s), "Artist · Blue");
}

#[test]
fn tips() {
    assert_eq!(shuffle_tip(false, false), "Shuffle off");
    assert_eq!(shuffle_tip(true, false), "Shuffle on");
    assert_eq!(shuffle_tip(true, true), "Smart shuffle on");
    assert_eq!(repeat_tip(RepeatMode::Off), "Repeat off");
    assert_eq!(repeat_tip(RepeatMode::All), "Repeat all");
    assert_eq!(repeat_tip(RepeatMode::One), "Repeat this song");
}

fn playing(id: &str) -> model::PlayerState {
    model::PlayerState {
        song: Some(song(id)),
        queue: vec![song(id)],
        index: 0,
        duration_ms: 180_000,
        ..Default::default()
    }
}

struct Menu;

impl Overlay for Menu {
    fn view(&mut self, _ui: &mut engine::Ui, _cx: &mut AppCx) -> Option<engine::Overlay> {
        None
    }
}

#[test]
fn song_change_closes_menus() {
    let mut ui = testing::ui_only();
    let mut h = harness();
    h.send(Msg::Data(DataMsg::Player(playing("a"))));
    with_state_cx(&h.state, |cx| {
        now_playing::close_menus_on_song_change(&mut ui, cx);
        cx.overlays.open(Box::new(Menu));
        now_playing::close_menus_on_song_change(&mut ui, cx);
        assert!(cx.overlays.is_open(), "the same song keeps the menu");
    });
    h.send(Msg::Data(DataMsg::Player(playing("b"))));
    with_state_cx(&h.state, |cx| {
        cx.overlays.open(Box::new(Menu));
        now_playing::close_menus_on_song_change(&mut ui, cx);
        assert!(!cx.overlays.is_open(), "another song closes it");
    });
}

fn draw(state: &AppState) -> engine::Ui {
    let mut ui = testing::ui_only();
    with_state_cx(state, |cx| {
        for _ in 0..2 {
            testing::layout(&mut ui, 1280.0, 800.0, |ui| {
                let back = now_playing::back(ui, cx);
                engine::div()
                    .w_pct(1.0)
                    .h_pct(1.0)
                    .child(now_playing::view(ui, cx))
                    .child(back)
            });
        }
    });
    ui
}

#[test]
fn full_lyrics_from_side_panel() {
    let mut h = harness();
    h.send(Msg::Data(DataMsg::Player(playing("a"))));
    h.send(Msg::NowPlaying(NpMsg::FullLyrics(true)));
    h.send(Msg::Nav(NavMsg::Go(Route::NowPlaying)));
    assert!(h.state.pages.now_playing.full_lyrics);
    let ui = draw(&h.state);
    assert!(ui.rect(id("np.full")).is_some(), "full lyrics drawn");
    assert!(ui.rect(id("np.back")).is_none(), "the left block and Back hide");
    // leaving Now playing ends it
    h.send(Msg::Nav(NavMsg::Back));
    assert!(!h.state.pages.now_playing.full_lyrics);
}

#[test]
fn esc_closes_sound_path_first() {
    let mut h = harness();
    h.send(Msg::Data(DataMsg::Player(playing("a"))));
    h.send(Msg::Nav(NavMsg::Go(Route::NowPlaying)));
    h.send(Msg::NowPlaying(NpMsg::SoundPath(true)));
    let m = escape(&h.state).expect("esc does something");
    assert_eq!(m, Msg::NowPlaying(NpMsg::SoundPath(false)));
    h.send(m);
    assert!(!h.state.pages.now_playing.sound_path);
    assert_eq!(escape(&h.state), Some(Msg::Nav(NavMsg::Back)));
}

#[test]
fn tabs_and_page_draw() {
    let mut h = harness();
    h.send(Msg::Data(DataMsg::Player(playing("a"))));
    h.send(Msg::Nav(NavMsg::Go(Route::NowPlaying)));
    h.send(Msg::NowPlaying(NpMsg::Tab(NpTab::Queue)));
    assert_eq!(h.state.pages.now_playing.tab, NpTab::Queue);
    // past the rise-in
    h.state.pages.now_playing.opened_at -= std::time::Duration::from_secs(1);
    let ui = draw(&h.state);
    let back = ui.rect(id("np.back")).expect("Back");
    assert_eq!(back.x, 18.0); // pill starts 10 px left so its text lines up at 28
    let tabs = ui.rect(id("np.tabs")).expect("tabs");
    assert_eq!(tabs.y + tabs.h, 800.0 - 36.0);
}

#[test]
fn nothing_playing() {
    let ui = draw(&fake_state());
    assert!(ui.rect(id("np.empty")).is_some());
    assert!(ui.rect(id("np.back")).is_some(), "Back still shows");
}

#[test]
fn more_opens_the_song_menu() {
    let mut h = harness();
    h.send(Msg::Data(DataMsg::Player(playing("a"))));
    let out = h.send(Msg::NowPlaying(NpMsg::More((10.0, 20.0))));
    assert!(matches!(
        out,
        [app::Effect::Dialog(app::Dialog::SongMenu { song, at: (10.0, 20.0), .. })] if song.id.0 == "a"
    ));
}

#[test]
fn seek_drag_then_release() {
    let mut h = harness();
    h.send(Msg::NowPlaying(NpMsg::SeekDrag(Some(5_000))));
    assert_eq!(h.state.pages.now_playing.seek_drag, Some(5_000));
    let out = h.send(Msg::NowPlaying(NpMsg::Seek(6_000)));
    assert_eq!(out, &[app::Effect::Player(audio::Command::Seek(6_000))]);
    assert_eq!(h.state.pages.now_playing.seek_drag, None);
    assert_eq!(h.state.position_ms, 6_000, "the bar shows the jump, not the old place");
}

#[test]
fn artist_name_opens_their_page() {
    let mut h = Harness::start(1280, 800);
    h.state = fake_state();
    h.state.player = playing("a");
    h.post(Msg::Nav(NavMsg::Go(Route::NowPlaying)));
    h.click(id("np.artist"));
    h.wait_until("the artist page", |h| matches!(h.state.nav.current(), Route::Found(_)));
}
