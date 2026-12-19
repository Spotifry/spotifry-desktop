use app::testkit::{harness, song, with_fake_cx};
use app::widgets::{select_bar, select_line};
use app::{Msg, NavMsg, Picks, PicksMsg, select_line_text};

#[test]
fn toggle_and_range() {
    let mut p = Picks::default();
    p.toggle(2);
    p.range(5);
    assert_eq!(p.ids, [2, 3, 4, 5].into());
    p.range(0);
    assert_eq!(p.ids, [0, 1, 2, 3, 4, 5].into());
}

#[test]
fn range_without_last_ticks_one() {
    let mut p = Picks::default();
    p.range(7);
    assert_eq!(p.ids, [7].into());
    assert!(p.active);
}

#[test]
fn range_over_large_list() {
    let mut p = Picks::default();
    p.toggle(10);
    p.range(4_990);
    assert_eq!(p.ids.len(), 4_981);
}

#[test]
fn leave_clears() {
    let mut p = Picks::default();
    p.toggle(1);
    p.leave();
    assert!(!p.active && p.ids.is_empty() && p.last.is_none());
}

#[test]
fn bar_lines() {
    assert_eq!(select_line_text(0, 0), "Tick songs to save them");
    assert_eq!(select_line_text(3, 0), "3 songs to save");
    assert_eq!(select_line_text(1, 0), "1 song to save");
    assert_eq!(
        select_line_text(3, 1),
        "1 of these is already saved. It won’t be saved again."
    );
    assert_eq!(
        select_line_text(3, 2),
        "2 of these are already saved. They won’t be saved again."
    );
}

#[test]
fn picks_die_with_their_page() {
    let mut h = harness();
    h.send(Msg::Picks(PicksMsg::Toggle(0)));
    assert!(h.state.ui.picks.active);
    h.send(Msg::Nav(NavMsg::Back));
    assert!(!h.state.ui.picks.active);
}

#[test]
fn picks_leave_when_the_visit_changes() {
    let mut h = harness();
    h.send(Msg::Picks(PicksMsg::Toggle(0)));
    h.send(Msg::Nav(NavMsg::Go(app::Route::Radio)));
    assert!(!h.state.ui.picks.active);
}

#[test]
fn views_draw_in_both_modes() {
    with_fake_cx(|cx| {
        let songs = [song("a"), song("b")];
        let mut ui = engine::testing::ui_only();
        let _ = select_line::view(&mut ui, cx, &songs, "2 songs");
        let _ = select_bar::view(&mut ui, cx, &songs);
    });
}
