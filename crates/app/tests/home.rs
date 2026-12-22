use app::pages::home::{HeroButton, MixKind, Msg as HomeMsg, greeting, hero_button, hero_kicker, hour_kind, mix_cards};
use app::testkit::{Harness, fake_state, harness, song};
use app::{AppState, Dialog, Effect, Msg, Route, SongMenuExtra};
use audio::Command;
use model::Song;

fn mix(kind: &'static str) -> store::TimeMix {
    store::TimeMix {
        kind,
        songs: vec![song("a"), song("b")],
        plays: 12,
    }
}

fn titled(t: &str) -> Song {
    Song {
        title: t.into(),
        ..song("last")
    }
}

fn playing_from(from: &str) -> AppState {
    let mut s = fake_state();
    s.player.queue = vec![song("a")];
    s.player.song = Some(song("a"));
    s.player.playing = true;
    s.detail.from = Some(from.into());
    s
}

fn paused_last() -> AppState {
    let mut s = fake_state();
    s.data.recent = vec![song("a")];
    s
}

#[test]
fn greetings() {
    assert_eq!(greeting(9, "Ali"), "Good morning, Ali");
    assert_eq!(greeting(13, ""), "Good afternoon.");
    assert_eq!(greeting(21, " Ali "), "Good evening, Ali");
}

#[test]
fn kinds() {
    assert_eq!(hour_kind(5), MixKind::Morning);
    assert_eq!(hour_kind(12), MixKind::Afternoon);
    assert_eq!(hour_kind(21), MixKind::Evening);
    assert_eq!(hour_kind(4), MixKind::Night);
}

#[test]
fn mixes_start_with_current_hour_then_last_song() {
    let c = mix_cards(&[mix("Morning"), mix("Evening")], Some(&titled("Love Galore")), 19);
    assert_eq!(
        (c[0].title.as_str(), c[0].hours.as_str(), c[0].now),
        ("Your evenings", "6 pm to 10 pm", true)
    );
    assert_eq!(c[1].title, "Mix from Love Galore");
    assert_eq!(c[1].hours, "then similar songs");
    assert_eq!(c[1].from, "Mix from Love Galore");
    assert_eq!(c[1].songs.len(), 1);
    assert_eq!(
        (c[2].title.as_str(), c[2].hours.as_str(), c[2].now),
        ("Your mornings", "5 am to 12 pm", false)
    );
    // no mix for this hour yet: the mix from the last song leads
    let c = mix_cards(&[mix("Morning")], Some(&titled("Love Galore")), 19);
    assert_eq!(c[0].title, "Mix from Love Galore");
}

#[test]
fn night_names() {
    let c = mix_cards(&[mix("Night"), mix("Afternoon")], None, 1);
    assert_eq!(c[0].title, "Late nights");
    assert_eq!(c[0].hours, "10 pm to 5 am");
    assert_eq!(c[1].hours, "12 pm to 6 pm");
}

#[test]
fn hero_button_states() {
    assert_eq!(hero_button(&playing_from("X")), HeroButton::Pause);
    let mut paused = playing_from("X");
    paused.player.playing = false;
    paused.player.duration_ms = 1000;
    paused.player.position_ms = 400;
    assert_eq!(hero_button(&paused), HeroButton::Play);
    assert_eq!(hero_button(&paused_last()), HeroButton::Play);
    paused.player.position_ms = 1000;
    assert_eq!(hero_button(&paused), HeroButton::PlayAgain);
}

#[test]
fn kicker() {
    assert_eq!(
        hero_kicker(&playing_from("Your evenings")),
        "Playing now · from Your evenings"
    );
    assert_eq!(hero_kicker(&paused_last()), "Last played");
    let mut s = playing_from("Mix");
    s.detail.from = None;
    assert_eq!(hero_kicker(&s), "Playing now");
    s.player.playing = false;
    s.detail.from = Some("Mix".into());
    assert_eq!(hero_kicker(&s), "Paused · from Mix");
}

#[test]
fn for_you_not_this_song() {
    let mut h = harness();
    h.state.data.for_you = Some(vec![song("f")]);
    let e = h.send(Msg::Home(HomeMsg::ForYouMenu(0, (0.0, 0.0)))).to_vec();
    assert!(matches!(&e[0], Effect::Dialog(Dialog::SongMenu { extra, .. }) if extra == &[SongMenuExtra::NotThisSong]));
}

#[test]
fn plays_and_saves() {
    let mut h = harness();
    h.state.data.recent = vec![song("a"), song("b")];
    h.state.data.for_you = Some(vec![song("f")]);
    let e = h.send(Msg::Home(HomeMsg::PlayRecent(1))).to_vec();
    assert!(
        matches!(&e[0], Effect::Player(Command::PlayList { start: 1, from: Some(f), .. }) if f == "Recently played")
    );
    let e = h.send(Msg::Home(HomeMsg::ShuffleRecent)).to_vec();
    assert!(matches!(&e[0], Effect::Player(Command::ShuffleList { songs, .. }) if songs.len() == 2));
    let e = h.send(Msg::Home(HomeMsg::PlayForYou(0))).to_vec();
    assert!(matches!(&e[0], Effect::Player(Command::PlayList { from: Some(f), .. }) if f == "Recommendation"));
    // the hero is the last played song, played alone from Home
    let e = h.send(Msg::Home(HomeMsg::PlayHero)).to_vec();
    assert!(
        matches!(&e[0], Effect::Player(Command::PlayList { songs, from: Some(f), .. }) if songs.len() == 1 && f == "Home")
    );
    assert_eq!(
        h.send(Msg::Home(HomeMsg::SaveHero)).to_vec(),
        vec![Effect::Save(song("a"))]
    );
    h.state.data.saved_ids.insert(song("a").id);
    assert_eq!(
        h.send(Msg::Home(HomeMsg::SaveHero)).to_vec(),
        vec![Effect::Unsave(song("a").id)]
    );
}

#[test]
fn the_mix_from_the_last_song_plays_it_alone() {
    let mut h = harness();
    h.state.data.recent = vec![titled("Love Galore")];
    let e = h.send(Msg::Home(HomeMsg::PlayMixFrom)).to_vec();
    assert!(
        matches!(&e[0], Effect::Player(Command::PlayList { songs, start: 0, from: Some(f) })
        if songs.len() == 1 && f == "Mix from Love Galore")
    );
}

#[test]
fn links_go_to_their_pages() {
    let mut h = harness();
    assert_eq!(
        h.send(Msg::Home(HomeMsg::ImportPlaylist)).to_vec(),
        vec![Effect::Dialog(Dialog::Import)]
    );
    h.send(Msg::Home(HomeMsg::OpenRadio));
    assert_eq!(*h.state.nav.current(), Route::Radio);
}

#[test]
fn draws_full_and_empty_home() {
    use app::Page;
    let mut full = fake_state();
    full.data.recent = vec![song("a"), song("b"), song("c")];
    full.data.for_you = Some(vec![song("f")]);
    full.data.week_songs = 3;
    for state in [full, fake_state()] {
        app::testkit::with_state_cx(&state, |cx| {
            let mut page = app::pages::home::HomePage::new();
            let mut ui = engine::testing::ui_only();
            engine::testing::layout(&mut ui, 1280.0, 800.0, |ui| page.view(ui, cx));
            engine::testing::layout(&mut ui, 1280.0, 800.0, |ui| page.view(ui, cx));
        });
    }
}

#[test]
fn hero_pause_shows_the_space_tip_once() {
    let mut h = harness();
    h.state = playing_from("Home");
    let e = h.send(Msg::Home(HomeMsg::PlayHero)).to_vec();
    assert!(matches!(&e[0], Effect::Player(Command::Toggle)));
    assert!(h.state.ui.space_tip);
}

#[test]
fn empty_space_keeps_the_arrow() {
    let mut h = Harness::start(1280, 800);
    h.state = playing_from("Home");
    let cover = engine::id("home.cover");
    assert_eq!(h.cursor_beside(cover, 900.0), engine::Cursor::Default);
}
