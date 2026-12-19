use app::pages::side_panel::*;
use app::testkit::{fake_state, harness, song, with_state_cx};
use app::{Effect, Msg, Pref, Route, ShellMsg};
use sources::LyricLine;

#[test]
fn allowed_pages() {
    for r in [Route::Settings, Route::Equalizer, Route::MusicBot, Route::NowPlaying] {
        assert!(!panel_allowed(&r));
    }
    assert!(panel_allowed(&Route::Home));
}

#[test]
fn width_and_docking() {
    assert_eq!(panel_width(1100.0), 330.0);
    assert_eq!(panel_width(1149.0), 330.0);
    assert_eq!(panel_width(1200.0), 380.0);
    assert!(panel_docked(1100.0, true, &Route::Home));
    assert!(!panel_docked(1099.0, true, &Route::Home));
    assert!(!panel_docked(1400.0, false, &Route::Home));
    assert!(!panel_docked(1400.0, true, &Route::Settings));
}

#[test]
fn tips() {
    assert_eq!(panel_tip(false, false), "No side panel on this page");
    assert_eq!(panel_tip(true, true), "Hide lyrics and up next");
    assert_eq!(panel_tip(false, true), "Show lyrics and up next");
}

#[test]
fn three_lines() {
    let lines = vec![
        LyricLine::line(0, "a"),
        LyricLine::line(1000, " "),
        LyricLine::line(2000, "c"),
    ];
    let s = |t: &str, b| (t.to_string(), b);
    assert_eq!(mini_lines(&lines, 1500), [s("a", false), s("♪", true), s("c", false)]);
    assert_eq!(mini_lines(&lines, 0), [s("", false), s("a", true), s("♪", false)]);
    assert_eq!(mini_lines(&lines, 5000), [s("♪", false), s("c", true), s("", false)]);
    assert_eq!(mini_lines(&lines, -5), [s("", false), s("", false), s("a", false)]);
}

#[test]
fn rows_that_fit() {
    assert_eq!(fit_rows(56.0 * 3.0 + 38.0), 3);
    assert_eq!(fit_rows(56.0 * 3.0 + 37.0), 2);
    assert_eq!(fit_rows(10.0), 0);
}

#[test]
fn button_keeps_the_choice_when_wide_and_lays_over_when_narrow() {
    let mut h = harness();
    let out = h.send(Msg::Shell(ShellMsg::TogglePanel)).to_vec();
    assert_eq!(out, vec![Effect::Pref(Pref::SidePanel(true))]);
    assert!(h.state.ui.panel_pref);
    h.send(Msg::Shell(ShellMsg::Wide(false)));
    assert!(h.send(Msg::Shell(ShellMsg::TogglePanel)).is_empty());
    assert!(h.state.ui.panel_over && h.state.ui.panel_pref);
    // a click beside, or another page, closes it
    h.send(Msg::Shell(ShellMsg::CloseOver));
    assert!(!h.state.ui.panel_over);
    h.send(Msg::Shell(ShellMsg::TogglePanel));
    h.send(Msg::Nav(app::NavMsg::Go(Route::Search)));
    assert!(!h.state.ui.panel_over);
}

#[test]
fn queue_swaps_in_and_closes() {
    let mut h = harness();
    h.send(Msg::Shell(ShellMsg::OpenQueue));
    assert!(h.state.ui.panel_queue);
    h.send(Msg::Queue(app::pages::queue::Msg::Close));
    assert!(!h.state.ui.panel_queue);
}

#[test]
fn draws_docked_and_empty() {
    for songs in [vec![], vec![song("a")]] {
        let mut s = fake_state();
        s.ui.panel_pref = true;
        s.data.recent = songs;
        with_state_cx(&s, |cx| {
            let mut ui = engine::testing::ui_only();
            for _ in 0..3 {
                engine::testing::layout(&mut ui, 1280.0, 800.0, |ui| {
                    engine::div().w_pct(1.0).h_pct(1.0).child(view(ui, cx))
                });
            }
            assert!(ui.rect(engine::id("sp.slot")).is_none() || room(&mut ui, cx) > 0.0);
        });
    }
}
