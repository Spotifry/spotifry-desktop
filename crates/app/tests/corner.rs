use app::pages::corner_tags;
use app::testkit::{fake_state, harness, song, with_state_cx};
use app::window::corner::{CornerMsg, corner_visible, ring_fraction, shown_tags, slow, view};
use app::{Effect, Msg, Route};
use audio::{Command, SleepCommand, SleepState};
use engine::{id_at, testing};
use std::time::{Duration, Instant};

#[test]
fn ring() {
    assert_eq!(ring_fraction(30_000, 120_000), 0.25);
    assert_eq!(ring_fraction(5, 0), 0.0);
    assert_eq!(ring_fraction(200, 100), 1.0);
}

#[test]
fn slow_after_eight_seconds() {
    let t0 = Instant::now();
    assert!(!slow(None, t0 + Duration::from_secs(60)));
    assert!(!slow(Some(t0), t0 + Duration::from_millis(7_999)));
    assert!(slow(Some(t0), t0 + Duration::from_secs(8)));
}

#[test]
fn visible() {
    let mut s = fake_state();
    assert!(!corner_visible(&s), "nothing to show");
    s.data.recent = vec![song("a")];
    assert!(corner_visible(&s));
    s.nav.go(Route::NowPlaying);
    assert!(!corner_visible(&s));
    s.pages.now_playing.full_lyrics = true;
    assert!(corner_visible(&s), "Full lyrics shows it");
    s.ui.picks.start();
    assert!(!corner_visible(&s), "picking hides it");
}

#[test]
fn play_on_last_played_plays_it() {
    let mut h = harness();
    h.state.data.recent = vec![song("a")];
    let out = h.send(Msg::Corner(CornerMsg::Toggle));
    assert!(matches!(
        out,
        [Effect::Player(Command::PlayList { songs, start: 0, from: Some(f) })] if songs.len() == 1 && f == "Home"
    ));
}

fn thirty_minutes() -> app::AppState {
    let mut s = fake_state();
    s.data.recent = vec![song("a")];
    s.detail.sleep = SleepState::Minutes {
        minutes: 30,
        ends_at: 1_800_000,
    };
    s.detail.sleep_left_ms = Some(1_800_000);
    s
}

/// The tags the corner draws, by their boxes.
fn drawn_tags(cx: &mut app::AppCx) -> usize {
    let mut ui = testing::ui_only();
    for _ in 0..2 {
        testing::layout(&mut ui, 1280.0, 800.0, |ui| {
            engine::div().w_pct(1.0).h_pct(1.0).child(view(ui, cx))
        });
    }
    (0..8)
        .take_while(|i| ui.rect(id_at("corner.tag", *i)).is_some())
        .count()
}

#[test]
fn tags_come_from_07() {
    with_state_cx(&thirty_minutes(), |cx| {
        cx.send(Command::Sleep(SleepCommand::Minutes(30)));
        let want = corner_tags(cx);
        assert_eq!(shown_tags(cx).into_iter().map(|t| t.1).collect::<Vec<_>>(), want);
        assert_eq!(drawn_tags(cx), want.len());
    });
}

#[test]
fn tags_come_from_07_one_sleep_tag() {
    with_state_cx(&thirty_minutes(), |cx| {
        let want = corner_tags(cx);
        assert_eq!(want.len(), 1);
        let shown = shown_tags(cx);
        assert_eq!(shown, vec![("moon", want[0].clone())]);
        assert_eq!(drawn_tags(cx), 1);
    });
}

#[test]
fn ring_sits_in_the_corner() {
    with_state_cx(&thirty_minutes(), |cx| {
        let mut ui = testing::ui_only();
        for _ in 0..3 {
            testing::layout(&mut ui, 1280.0, 800.0, |ui| {
                engine::div().w_pct(1.0).h_pct(1.0).child(view(ui, cx))
            });
        }
        let r = ui.rect(engine::id("corner.ring")).expect("ring");
        assert_eq!(
            (r.x, r.y, r.w, r.h),
            (1280.0 - 28.0 - 76.0, 800.0 - 26.0 - 76.0, 76.0, 76.0)
        );
    });
}

#[test]
fn pointer_play_buttons_show_the_space_tip() {
    for m in [
        Msg::Corner(CornerMsg::Toggle),
        Msg::NowPlaying(app::pages::now_playing::Msg::Toggle),
    ] {
        let mut h = harness();
        h.state.player.queue = vec![song("a")];
        h.state.player.song = Some(song("a"));
        let out = h.send(m).to_vec();
        assert!(out.contains(&Effect::Player(Command::Toggle)));
        assert!(h.state.ui.space_tip, "the Space tip shows");
    }
}
