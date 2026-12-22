// the element tree on the cpu: layout, hits, clicks, cursor and motion, no gpu needed

use engine::testing::{self, layout, ui_only};
use engine::ui::marquee_offset;
use engine::{Color, Cursor, Curve, Mods, Motion, Tween, Ui, col, div, id, row};

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

fn rect(ui: &Ui, name: &str) -> (f32, f32, f32, f32) {
    let r = ui.rect(id(name)).unwrap_or_else(|| panic!("{name} was not laid out"));
    (r.x, r.y, r.w, r.h)
}

#[test]
fn row_with_grow() {
    let mut ui = ui_only();
    layout(&mut ui, 400.0, 100.0, |_| {
        row()
            .child(div().id(id("a")).w(100.0).h(10.0))
            .child(div().id(id("b")).grow(1.0).h(10.0))
    });
    let (ax, _, aw, _) = rect(&ui, "a");
    let (bx, _, bw, _) = rect(&ui, "b");
    assert!(near(ax, 0.0) && near(aw, 100.0), "{ax} {aw}");
    assert!(near(bx, 100.0) && near(bw, 300.0), "{bx} {bw}");
}

#[test]
fn grid_five_equal_columns() {
    use engine::Track::Fr;
    let mut ui = ui_only();
    layout(&mut ui, 1068.0, 400.0, |_| {
        div()
            .grid(&[Fr(1.0); 5])
            .gap(28.0)
            .children((0..5).map(|i| div().id(engine::id_at("cell", i)).h(50.0)))
    });
    for i in 0..5 {
        let r = ui.rect(engine::id_at("cell", i)).unwrap();
        assert!(near(r.w, 191.2), "{i}: {r:?}");
        assert!(near(r.x, i as f32 * (191.2 + 28.0)), "{i}: {r:?}");
    }
}

#[test]
fn absolute_insets() {
    let mut ui = ui_only();
    layout(&mut ui, 1280.0, 800.0, |_| {
        div().child(div().id(id("fab")).absolute().right(28.0).bottom(26.0).size(76.0, 76.0))
    });
    let (x, y, w, h) = rect(&ui, "fab");
    assert_eq!((x, y, w, h), (1176.0, 698.0, 76.0, 76.0));
}

#[test]
fn aspect_one_square() {
    let mut ui = ui_only();
    layout(&mut ui, 800.0, 600.0, |_| {
        col().align_start().child(div().id(id("sq")).w(232.0).aspect(1.0))
    });
    let (_, _, w, h) = rect(&ui, "sq");
    assert_eq!((w, h), (232.0, 232.0));
}

fn two_overlapping(ui: &mut Ui) {
    layout(ui, 300.0, 300.0, |_| {
        div()
            .child(
                div()
                    .id(id("top"))
                    .absolute()
                    .left(0.0)
                    .top(0.0)
                    .size(100.0, 100.0)
                    .z(1),
            )
            .child(div().id(id("under")).absolute().left(50.0).top(50.0).size(100.0, 100.0))
    });
}

#[test]
fn topmost_box_gets_hover() {
    let mut ui = ui_only();
    two_overlapping(&mut ui);
    testing::pointer(&mut ui, 75.0, 75.0);
    two_overlapping(&mut ui);
    assert!(ui.hovered(id("top")));
    assert!(!ui.hovered(id("under")));
    testing::pointer(&mut ui, 140.0, 140.0);
    two_overlapping(&mut ui);
    assert!(ui.hovered(id("under")) && !ui.hovered(id("top")));
}

fn button(ui: &mut Ui, disabled: bool) {
    layout(ui, 300.0, 300.0, |_| {
        col()
            .child(div().id(id("ok")).size(100.0, 40.0).disabled(disabled))
            .child(div().id(id("other")).size(100.0, 40.0))
    });
}

#[test]
fn click_needs_press_and_release_on_same_box() {
    let mut ui = ui_only();
    button(&mut ui, false);
    testing::pointer(&mut ui, 50.0, 20.0);
    testing::press(&mut ui, Mods::default());
    button(&mut ui, false);
    assert!(ui.pressed(id("ok")) && !ui.clicked(id("ok")));
    testing::release(&mut ui);
    button(&mut ui, false);
    assert!(ui.clicked(id("ok")));
    button(&mut ui, false);
    assert!(!ui.clicked(id("ok")), "a click lasts one frame");

    // pressed on one box, let go over another
    testing::press(&mut ui, Mods::default());
    button(&mut ui, false);
    testing::pointer(&mut ui, 50.0, 60.0);
    testing::release(&mut ui);
    button(&mut ui, false);
    assert!(!ui.clicked(id("ok")) && !ui.clicked(id("other")));
}

#[test]
fn right_click_is_context() {
    let mut ui = ui_only();
    button(&mut ui, false);
    testing::pointer(&mut ui, 50.0, 20.0);
    testing::right_click(&mut ui);
    button(&mut ui, false);
    assert!(ui.context_clicked(id("ok")));
    assert!(!ui.clicked(id("ok")) && !ui.pressed(id("ok")));
}

#[test]
fn mac_ctrl_click_is_context() {
    let mut ui = ui_only();
    testing::set_mac(&mut ui, true);
    assert!(ui.mac());
    button(&mut ui, false);
    testing::pointer(&mut ui, 50.0, 20.0);
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    testing::press(&mut ui, ctrl);
    button(&mut ui, false);
    assert!(ui.context_clicked(id("ok")));
    testing::release(&mut ui);
    button(&mut ui, false);
    assert!(!ui.clicked(id("ok")));
}

#[test]
fn press_mods_remembered() {
    let mut ui = ui_only();
    button(&mut ui, false);
    testing::pointer(&mut ui, 50.0, 20.0);
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    testing::press(&mut ui, shift);
    button(&mut ui, false);
    testing::release(&mut ui);
    button(&mut ui, false);
    assert!(ui.clicked(id("ok")));
    assert!(ui.press_mods().shift && !ui.press_mods().ctrl);
}

#[test]
fn disabled_box_ignores_clicks() {
    let mut ui = ui_only();
    button(&mut ui, true);
    testing::pointer(&mut ui, 50.0, 20.0);
    testing::press(&mut ui, Mods::default());
    button(&mut ui, true);
    testing::release(&mut ui);
    button(&mut ui, true);
    assert!(!ui.clicked(id("ok")) && !ui.hovered(id("ok")));
}

#[test]
fn tween_lands_on_target() {
    let mut ui = ui_only();
    let t = Tween::new(250, Curve::Decelerate);
    let mut v = 0.0;
    layout(&mut ui, 10.0, 10.0, |ui| {
        v = ui.anim(id("x"), 0.0, t);
        div()
    });
    assert_eq!(v, 0.0);
    layout(&mut ui, 10.0, 10.0, |ui| {
        v = ui.anim(id("x"), 1.0, t);
        div()
    });
    assert_eq!(v, 0.0);
    testing::advance(&mut ui, 100);
    layout(&mut ui, 10.0, 10.0, |ui| {
        v = ui.anim(id("x"), 1.0, t);
        div()
    });
    assert!(v > 0.5 && v < 1.0, "decelerate is past half way early: {v}");
    testing::advance(&mut ui, 150);
    layout(&mut ui, 10.0, 10.0, |ui| {
        v = ui.anim(id("x"), 1.0, t);
        div()
    });
    assert_eq!(v, 1.0);
}

#[test]
fn reduce_motion_snaps() {
    assert_eq!(Motion::moving(true).ms, 0);
    assert_eq!(Motion::small(true).ms, 0);
    assert_eq!(Motion::enter(true), Tween::new(120, Curve::Linear));
    assert_eq!(Motion::exit(true), Tween::new(120, Curve::Linear));
    assert_eq!(Motion::enter(false), Tween::new(250, Curve::Decelerate));
    assert_eq!(Motion::exit(false), Tween::new(180, Curve::Accelerate));
    assert_eq!(Motion::moving(false), Tween::new(300, Curve::Standard));
    assert_eq!(Motion::mark(false), Tween::new(250, Curve::Standard));
    assert_eq!(Motion::small(false), Tween::new(150, Curve::Standard));
}

#[test]
fn bezier_endpoints() {
    for c in [
        Curve::Standard,
        Curve::Decelerate,
        Curve::Accelerate,
        Curve::Linear,
        Curve::Ease,
        Curve::Grow,
        Curve::Bezier(0.4, 0.0, 0.2, 1.0),
    ] {
        assert!(c.at(0.0).abs() < 1e-4, "{c:?}");
        assert!((c.at(1.0) - 1.0).abs() < 1e-4, "{c:?}");
    }
    // css ease is about 0.8 half way through
    assert!((Curve::Ease.at(0.5) - 0.8024).abs() < 2e-3, "{}", Curve::Ease.at(0.5));
}

#[test]
fn colour_tween_halfway() {
    let mut ui = ui_only();
    let t = Tween::new(600, Curve::Linear);
    let mut c = Color::BLACK;
    layout(&mut ui, 10.0, 10.0, |ui| {
        c = ui.anim_color(id("c"), Color::BLACK, t);
        div()
    });
    layout(&mut ui, 10.0, 10.0, |ui| {
        c = ui.anim_color(id("c"), Color::WHITE, t);
        div()
    });
    assert_eq!(c, Color::BLACK);
    testing::advance(&mut ui, 300);
    layout(&mut ui, 10.0, 10.0, |ui| {
        c = ui.anim_color(id("c"), Color::WHITE, t);
        div()
    });
    assert!(
        near(c.r, 0.5) && near(c.g, 0.5) && near(c.b, 0.5) && near(c.a, 1.0),
        "{c:?}"
    );
}

#[test]
fn marquee_waits_then_moves() {
    assert_eq!(marquee_offset(2.4, 300.0, 200.0, false), 0.0);
    assert!(near(marquee_offset(3.5, 300.0, 200.0, false), 40.0));
    // one run is (300 + 40) / 40 = 8.5 s, then it rests 2.5 s and goes again
    assert_eq!(marquee_offset(2.5 + 8.5 + 1.0, 300.0, 200.0, false), 0.0);
    assert!(near(marquee_offset(2.5 + 8.5 + 2.5 + 1.0, 300.0, 200.0, false), 40.0));
    assert_eq!(marquee_offset(10.0, 300.0, 200.0, true), 0.0);
    // text that fits never moves
    assert_eq!(marquee_offset(5.0, 150.0, 200.0, false), 0.0);
}

#[test]
fn settled_ui_needs_no_frame() {
    let mut ui = ui_only();
    let t = Tween::new(250, Curve::Standard);
    layout(&mut ui, 10.0, 10.0, |ui| {
        ui.anim(id("x"), 0.0, t);
        div()
    });
    let moving = layout(&mut ui, 10.0, 10.0, |ui| {
        ui.anim(id("x"), 1.0, t);
        div()
    });
    assert!(moving.moving);
    testing::advance(&mut ui, 300);
    layout(&mut ui, 10.0, 10.0, |ui| {
        ui.anim(id("x"), 1.0, t);
        div()
    });
    let end = layout(&mut ui, 10.0, 10.0, |ui| {
        ui.anim(id("x"), 1.0, t);
        div()
    });
    assert!(!end.moving && end.wake.is_none(), "{end:?}");
}

#[test]
fn clickable_shows_pointer_cursor() {
    let mut ui = ui_only();
    let build = |ui: &mut Ui| {
        layout(ui, 300.0, 300.0, |_| {
            col()
                .child(div().id(id("btn")).size(100.0, 40.0))
                .child(div().id(id("field")).size(100.0, 40.0).cursor(Cursor::Text))
                .child(div().size(100.0, 40.0))
        })
    };
    build(&mut ui);
    testing::pointer(&mut ui, 50.0, 20.0);
    build(&mut ui);
    assert_eq!(ui.cursor(), Cursor::Pointer);
    testing::pointer(&mut ui, 50.0, 60.0);
    build(&mut ui);
    assert_eq!(ui.cursor(), Cursor::Text);
    testing::pointer(&mut ui, 50.0, 100.0);
    build(&mut ui);
    assert_eq!(ui.cursor(), Cursor::Default);
}

// scrolling: a page 400 tall holding rows 50 tall, under a 50 px bar
fn page(ui: &mut Ui, rows: usize) -> engine::ui::FrameEnd {
    layout(ui, 300.0, 450.0, |_| {
        col().child(div().h(50.0)).child(
            col()
                .scroll_y(id("page"))
                .h(400.0)
                .children((0..rows).map(|i| div().id(engine::id_at("row", i)).h(50.0).no_shrink())),
        )
    })
}

fn y_offset(ui: &Ui) -> f32 {
    ui.scroll_offset(id("page")).1
}

#[test]
fn scroll_wheel_notch_glides_48px() {
    let mut ui = ui_only();
    page(&mut ui, 40);
    testing::pointer(&mut ui, 100.0, 200.0);
    testing::wheel(&mut ui, 0.0, -1.0);
    let end = page(&mut ui, 40);
    assert!(end.moving, "a notch glides");
    assert!(y_offset(&ui) < 48.0);
    testing::advance(&mut ui, 1000);
    let end = page(&mut ui, 40);
    assert!((y_offset(&ui) - 48.0).abs() < 0.05, "{}", y_offset(&ui));
    // the rows moved up with it, and nothing moves once it lands
    assert!((ui.rect(engine::id_at("row", 0)).unwrap().y - 2.0).abs() < 0.05);
    assert!(!end.moving || !page(&mut ui, 40).moving);
}

#[test]
fn scroll_wheel_clamps_at_end() {
    let mut ui = ui_only();
    page(&mut ui, 10);
    testing::pointer(&mut ui, 100.0, 200.0);
    for _ in 0..20 {
        testing::wheel(&mut ui, 0.0, -1.0);
    }
    page(&mut ui, 10);
    testing::advance(&mut ui, 1000);
    page(&mut ui, 10);
    assert!(near(y_offset(&ui), 100.0), "{}", y_offset(&ui));
    for _ in 0..20 {
        testing::wheel(&mut ui, 0.0, 1.0);
    }
    page(&mut ui, 10);
    testing::advance(&mut ui, 1000);
    page(&mut ui, 10);
    assert_eq!(y_offset(&ui), 0.0);
}

#[test]
fn scroll_reduced_motion_jumps() {
    let mut ui = ui_only();
    ui.set_reduce_motion(true);
    page(&mut ui, 40);
    testing::pointer(&mut ui, 100.0, 200.0);
    testing::wheel(&mut ui, 0.0, -1.0);
    page(&mut ui, 40);
    assert_eq!(y_offset(&ui), 48.0);
}

#[test]
fn scroll_touchpad_moves_directly() {
    let mut ui = ui_only();
    page(&mut ui, 40);
    testing::pointer(&mut ui, 100.0, 200.0);
    testing::touchpad(&mut ui, 0.0, 30.0);
    page(&mut ui, 40);
    assert_eq!(y_offset(&ui), 30.0);
    testing::touchpad(&mut ui, 0.0, -100.0);
    page(&mut ui, 40);
    assert_eq!(y_offset(&ui), 0.0, "no rubber band past the top");
}

// touchpad deltas at 1000 px/s for 100 ms, then the fingers lift after `pause` ms
fn fling(ui: &mut Ui, pause: u32) -> f32 {
    page(ui, 400);
    testing::pointer(ui, 100.0, 200.0);
    for _ in 0..10 {
        testing::advance(ui, 10);
        testing::touchpad(ui, 0.0, 10.0);
        page(ui, 400);
    }
    testing::advance(ui, pause);
    testing::touchpad_end(ui);
    page(ui, 400);
    y_offset(ui)
}

#[cfg(target_os = "linux")]
#[test]
fn scroll_inertia_after_fling_on_linux() {
    let mut ui = ui_only();
    let lifted = fling(&mut ui, 0);
    assert_eq!(lifted, 100.0);
    testing::advance(&mut ui, 500);
    assert!(page(&mut ui, 400).moving);
    let travel = y_offset(&ui) - lifted;
    assert!((travel - 291.0).abs() <= 5.0, "{travel}");
    assert!(ui.scrolled_recently(id("page"), 0.1));
    // v = 1000 e^(-2.4 t) falls under 24 px/s after about 1.56 s, having gone (1000 - 24) / 2.4
    testing::advance(&mut ui, 1500);
    page(&mut ui, 400);
    let end = page(&mut ui, 400);
    assert!(!end.moving, "{end:?}");
    assert!((y_offset(&ui) - lifted - 406.7).abs() < 1.0, "{}", y_offset(&ui));
}

#[test]
fn scroll_no_inertia_after_pause() {
    let mut ui = ui_only();
    let lifted = fling(&mut ui, 85);
    testing::advance(&mut ui, 500);
    page(&mut ui, 400);
    assert_eq!(y_offset(&ui), lifted);
    testing::advance(&mut ui, 1000);
    page(&mut ui, 400);
    assert_eq!(y_offset(&ui), lifted);
}

#[test]
fn scroll_wheel_stops_inertia() {
    let mut ui = ui_only();
    let lifted = fling(&mut ui, 0);
    testing::advance(&mut ui, 100);
    testing::touchpad(&mut ui, 0.0, 0.0);
    page(&mut ui, 400);
    let stopped = y_offset(&ui);
    assert!(stopped >= lifted);
    testing::advance(&mut ui, 500);
    page(&mut ui, 400);
    assert_eq!(y_offset(&ui), stopped);
}

#[test]
fn hand_scroll_is_recent_and_scroll_to_is_not() {
    let mut ui = ui_only();
    page(&mut ui, 40);
    ui.scroll_to(id("page"), 120.0, false);
    page(&mut ui, 40);
    assert_eq!(y_offset(&ui), 120.0);
    assert!(!ui.scrolled_recently(id("page"), 5.0));
    testing::pointer(&mut ui, 100.0, 200.0);
    testing::touchpad(&mut ui, 0.0, 10.0);
    page(&mut ui, 40);
    assert!(ui.scrolled_recently(id("page"), 1.0));
    testing::advance(&mut ui, 2000);
    page(&mut ui, 40);
    assert!(!ui.scrolled_recently(id("page"), 1.0));
    assert!(ui.scrolled_recently(id("page"), 3.0));
}

fn list(ui: &mut Ui, count: usize, columns: usize, built: &mut Vec<usize>) {
    layout(ui, 600.0, 800.0, |ui| {
        let list = engine::VirtualList {
            id: id("list"),
            count,
            columns,
            row_height: 62.0,
            gap: 0.0,
            overscan: 6,
        };
        let content = ui.virtual_list(&list, |_, i| {
            built.push(i);
            div().h(62.0)
        });
        col().scroll_y(id("list")).h_full().child(content)
    });
}

#[test]
fn scroll_virtual_list_builds_only_visible_rows() {
    let mut ui = ui_only();
    let mut built = Vec::new();
    list(&mut ui, 10_000, 1, &mut built);
    assert_eq!(built, (0..19).collect::<Vec<_>>(), "first frame uses the window height");
    ui.scroll_to(id("list"), 31_000.0, false);
    built.clear();
    list(&mut ui, 10_000, 1, &mut built);
    assert_eq!(built, (494..519).collect::<Vec<_>>());
    // row 500 sits at the top of the view
    ui.scroll_to(id("list"), 1.0e9, false);
    list(&mut ui, 10_000, 1, &mut Vec::new());
    assert_eq!(y_offset_of(&ui, "list"), 620_000.0 - 800.0);
}

fn y_offset_of(ui: &Ui, name: &str) -> f32 {
    ui.scroll_offset(id(name)).1
}

#[test]
fn scroll_virtual_grid_rows() {
    let mut ui = ui_only();
    let mut built = Vec::new();
    list(&mut ui, 23, 5, &mut built);
    assert_eq!(built, (0..23).collect::<Vec<_>>());
    // 5 rows of 62 are shorter than the view, so nothing scrolls
    ui.scroll_to(id("list"), 1.0e9, false);
    list(&mut ui, 23, 5, &mut Vec::new());
    assert_eq!(y_offset_of(&ui, "list"), 0.0);
    // 400 items make 80 rows
    list(&mut ui, 400, 5, &mut Vec::new());
    ui.scroll_to(id("list"), 1.0e9, false);
    list(&mut ui, 400, 5, &mut Vec::new());
    assert_eq!(y_offset_of(&ui, "list"), 80.0 * 62.0 - 800.0);
}

#[test]
fn scroll_thumb_length_has_minimum() {
    assert_eq!(engine::ui::thumb_len(800.0, 800.0, 620_000.0), Some(32.0));
    assert_eq!(engine::ui::thumb_len(800.0, 800.0, 1600.0), Some(400.0));
    // the track is shorter than the view under a frosted title bar
    assert_eq!(engine::ui::thumb_len(724.0, 800.0, 1600.0), Some(362.0));
}

#[test]
fn scroll_scrollbar_hidden_when_content_fits() {
    assert_eq!(engine::ui::thumb_len(800.0, 800.0, 800.0), None);
    let mut ui = ui_only();
    page(&mut ui, 8);
    assert!(ui.rect(engine::ui::scrollbar_id(id("page"))).is_none());
    page(&mut ui, 9);
    let bar = ui
        .rect(engine::ui::scrollbar_id(id("page")))
        .expect("a bar once it overflows");
    assert!(
        near(bar.right(), 300.0) && near(bar.y, 50.0) && near(bar.h, 400.0),
        "{bar:?}"
    );
}

#[test]
fn scroll_scrollbar_drag_moves_page() {
    let mut ui = ui_only();
    // 2000 tall in a 400 view: thumb 80, track 400, 1600 to go
    page(&mut ui, 40);
    page(&mut ui, 40);
    testing::pointer(&mut ui, 296.0, 60.0);
    testing::press(&mut ui, Mods::default());
    page(&mut ui, 40);
    assert_eq!(y_offset(&ui), 0.0, "grabbed on the thumb, nothing moves yet");
    testing::pointer(&mut ui, 296.0, 220.0);
    page(&mut ui, 40);
    assert!(near(y_offset(&ui), 160.0 / 320.0 * 1600.0), "{}", y_offset(&ui));
    assert!(ui.scrolled_recently(id("page"), 0.5));
    testing::release(&mut ui);
    page(&mut ui, 40);
    // a press on the track jumps the thumb's middle there
    testing::pointer(&mut ui, 296.0, 440.0);
    testing::press(&mut ui, Mods::default());
    page(&mut ui, 40);
    testing::release(&mut ui);
    page(&mut ui, 40);
    assert_eq!(y_offset(&ui), 1600.0);
}

#[test]
fn scroll_sticky_header_stays_at_top() {
    let mut ui = ui_only();
    let build = |ui: &mut Ui| {
        layout(ui, 300.0, 450.0, |_| {
            col().child(div().h(50.0)).child(
                col()
                    .scroll_y(id("page"))
                    .h(400.0)
                    .child(div().h(100.0).no_shrink())
                    .child(div().id(id("head")).h(40.0).no_shrink().sticky_top(10.0))
                    .child(div().id(id("after")).h(2000.0).no_shrink()),
            )
        })
    };
    build(&mut ui);
    assert!(near(rect(&ui, "head").1, 150.0));
    ui.scroll_to(id("page"), 300.0, false);
    build(&mut ui);
    build(&mut ui);
    assert!(near(rect(&ui, "head").1, 50.0 + 10.0), "{:?}", rect(&ui, "head"));
    // it stays on top of the rows that scroll under it
    testing::pointer(&mut ui, 100.0, 70.0);
    build(&mut ui);
    assert!(ui.hovered(id("head")) && !ui.hovered(id("after")));
}

fn shelf(ui: &mut Ui, vertical_parent: bool) {
    layout(ui, 400.0, 400.0, |_| {
        let row = row()
            .scroll_x(id("shelf"))
            .w(400.0)
            .h(100.0)
            .children((0..10).map(|_| div().size(100.0, 100.0).no_shrink()));
        if vertical_parent {
            col()
                .scroll_y(id("page"))
                .h(400.0)
                .child(row)
                .child(div().h(1000.0).no_shrink())
        } else {
            col().child(row)
        }
    });
}

#[test]
fn scroll_shift_wheel_scrolls_shelf() {
    let mut ui = ui_only();
    ui.set_reduce_motion(true);
    shelf(&mut ui, false);
    testing::pointer(&mut ui, 100.0, 50.0);
    // a plain wheel over a shelf with no page around it does nothing
    testing::wheel(&mut ui, 0.0, -1.0);
    shelf(&mut ui, false);
    assert_eq!(ui.scroll_offset(id("shelf")), (0.0, 0.0));
    testing::wheel_shift(&mut ui, 0.0, -1.0);
    shelf(&mut ui, false);
    assert_eq!(ui.scroll_offset(id("shelf")), (48.0, 0.0));
    // with a page around it, the plain wheel moves the page and shift moves the shelf
    shelf(&mut ui, true);
    testing::wheel(&mut ui, 0.0, -1.0);
    shelf(&mut ui, true);
    assert_eq!(ui.scroll_offset(id("page")), (0.0, 48.0));
    assert_eq!(ui.scroll_offset(id("shelf")), (48.0, 0.0));
}

#[test]
fn scroll_into_view_minimal() {
    let mut ui = ui_only();
    ui.set_reduce_motion(true);
    page(&mut ui, 40);
    // row 10 (500..550 in the content) is below the 400 view: scroll so its bottom sits 8 px above the end
    let r = ui.rect(engine::id_at("row", 10)).unwrap();
    ui.scroll_into_view(id("page"), r);
    page(&mut ui, 40);
    assert_eq!(y_offset(&ui), 550.0 + 8.0 - 400.0);
    // already inside: nothing moves
    let r = ui.rect(engine::id_at("row", 8)).unwrap();
    ui.scroll_into_view(id("page"), r);
    page(&mut ui, 40);
    assert_eq!(y_offset(&ui), 158.0);
    // above: its top lands 8 px under the view's top
    let r = ui.rect(engine::id_at("row", 2)).unwrap();
    ui.scroll_into_view(id("page"), r);
    page(&mut ui, 40);
    assert_eq!(y_offset(&ui), 100.0 - 8.0);
}

// keyboard focus

use engine::testing::{key, press, release};
use engine::{Key, Shortcut, key_caps};

fn three(ui: &mut Ui) {
    layout(ui, 300.0, 100.0, |_| {
        row()
            .child(div().id(id("a")).size(50.0, 50.0))
            .child(div().passive(id("skip")).size(50.0, 50.0))
            .child(div().passive(id("stop")).focusable().size(50.0, 50.0))
            .child(div().id(id("c")).size(50.0, 50.0))
    });
}

fn tab(ui: &mut Ui, shift: bool) {
    key(
        ui,
        Key::Tab,
        Mods {
            shift,
            ..Mods::default()
        },
    );
    three(ui);
}

#[test]
fn tab_moves_in_paint_order_and_wraps() {
    let mut ui = ui_only();
    three(&mut ui);
    for name in ["a", "stop", "c", "a"] {
        tab(&mut ui, false);
        assert!(ui.is_focused(id(name)), "{name}");
    }
}

#[test]
fn shift_tab_goes_back() {
    let mut ui = ui_only();
    three(&mut ui);
    tab(&mut ui, true);
    assert!(ui.is_focused(id("c")));
    tab(&mut ui, true);
    assert!(ui.is_focused(id("stop")));
}

#[test]
fn keyboard_mode_on_key_off_on_click() {
    let mut ui = ui_only();
    three(&mut ui);
    assert!(!ui.keyboard_mode());
    tab(&mut ui, false);
    assert!(ui.keyboard_mode());
    testing::pointer(&mut ui, 10.0, 40.0);
    press(&mut ui, Mods::default());
    three(&mut ui);
    assert!(!ui.keyboard_mode());
    assert!(ui.is_focused(id("a")));
}

#[test]
fn ring_only_in_keyboard_mode() {
    let mut ui = ui_only();
    three(&mut ui);
    tab(&mut ui, false);
    three(&mut ui);
    assert!(ui.focus_ring().is_some());
    testing::pointer(&mut ui, 160.0, 40.0);
    press(&mut ui, Mods::default());
    three(&mut ui);
    release(&mut ui);
    three(&mut ui);
    assert!(ui.is_focused(id("c")) && ui.focus_ring().is_none());
}

#[test]
fn space_presses_focused() {
    let mut ui = ui_only();
    three(&mut ui);
    ui.focus(id("a"));
    key(&mut ui, Key::Space, Mods::default());
    three(&mut ui);
    assert!(ui.clicked(id("a")));
    // a focus-only stop is not a button
    ui.focus(id("stop"));
    key(&mut ui, Key::Enter, Mods::default());
    three(&mut ui);
    assert!(!ui.clicked(id("stop")));
}

#[test]
fn parse_shortcuts() {
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    let p = |s, mac| Shortcut::parse(s, mac).unwrap();
    assert_eq!((p("C K", false).key, p("C K", false).mods), (Key::Char('k'), ctrl));
    assert_eq!(
        p("C K", true).mods,
        Mods {
            logo: true,
            ..Mods::default()
        }
    );
    assert_eq!(
        p("Shift →", false),
        Shortcut {
            key: Key::Right,
            mods: Mods {
                shift: true,
                ..Mods::default()
            }
        }
    );
    assert_eq!(
        p("Alt ←", false).mods,
        Mods {
            alt: true,
            ..Mods::default()
        }
    );
    assert_eq!(
        p("⌃ ⌘ F", false).mods,
        Mods {
            ctrl: true,
            logo: true,
            ..Mods::default()
        }
    );
    assert_eq!(p("?", false).key, Key::Char('?'));
    assert_eq!(p("F11", false).key, Key::F(11));
    assert_eq!(p("Esc", false).key, Key::Escape);
    assert!(Shortcut::parse("F13", false).is_none());
}

#[test]
fn key_caps_names() {
    assert_eq!(key_caps("C K", true), ["⌘", "K"]);
    assert_eq!(key_caps("C K", false), ["Ctrl", "K"]);
    assert_eq!(key_caps("Shift →", false), ["Shift", "→"]);
    assert_eq!(key_caps("Shift →", true), ["⇧", "→"]);
}

#[test]
fn shortcut_fires_once() {
    let mut ui = ui_only();
    let s = Shortcut::parse("C K", false).unwrap();
    key(
        &mut ui,
        Key::Char('k'),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    );
    layout(&mut ui, 10.0, 10.0, |ui| {
        assert!(ui.shortcut(&s));
        assert!(!ui.shortcut(&s));
        div()
    });
    layout(&mut ui, 10.0, 10.0, |ui| {
        assert!(!ui.shortcut(&s));
        div()
    });
}

#[test]
fn plain_keys_suppressed_while_typing() {
    let mut ui = ui_only();
    let (m, ck) = (
        Shortcut::parse("M", false).unwrap(),
        Shortcut::parse("C K", false).unwrap(),
    );
    let frame = |ui: &mut Ui| {
        layout(ui, 100.0, 50.0, |ui| {
            ui.text_field(id("field"));
            div().child(div().id(id("field")).size(50.0, 50.0))
        })
    };
    frame(&mut ui);
    ui.focus(id("field"));
    frame(&mut ui);
    key(&mut ui, Key::Char('m'), Mods::default());
    key(
        &mut ui,
        Key::Char('k'),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    );
    key(&mut ui, Key::F(5), Mods::default());
    layout(&mut ui, 100.0, 50.0, |ui| {
        ui.text_field(id("field"));
        assert!(ui.typing());
        assert!(!ui.shortcut(&m));
        assert!(ui.shortcut(&ck));
        assert!(ui.key_pressed(Key::F(5)));
        div()
    });
    // an Esc nobody took leaves the field
    key(&mut ui, Key::Escape, Mods::default());
    frame(&mut ui);
    assert!(!ui.is_focused(id("field")));
}

// ---- overlays ----

mod overlay {
    use super::*;
    use engine::testing::{advance, key, pointer, press, release};
    use engine::{Anchor, Key, Overlay, Rect, Side};

    const W: f32 = 1280.0;
    const H: f32 = 800.0;

    fn popup(name: &str, anchor: Anchor, modal: bool, veil: bool, w: f32, h: f32) -> Overlay {
        Overlay {
            id: id(name),
            anchor,
            modal,
            veil,
            el: div().id(id(name)).size(w, h),
        }
    }

    // a page with one button under the top left corner, and these overlays on top
    fn frame(ui: &mut Ui, overlays: Vec<Overlay>) {
        layout(ui, W, H, |ui| {
            for o in overlays {
                ui.overlay(o);
            }
            div().child(div().id(id("under")).size(200.0, 60.0))
        });
    }

    // time passes until the fade and rise are done
    fn settled(ui: &mut Ui, mk: impl Fn() -> Vec<Overlay>) {
        frame(ui, mk());
        advance(ui, 300);
        frame(ui, mk());
    }

    fn at(ui: &Ui, name: &str) -> Rect {
        ui.rect(id(name)).unwrap_or_else(|| panic!("{name} is not on screen"))
    }

    #[test]
    fn menu_flips_above_near_bottom() {
        let mut ui = ui_only();
        let mk = || {
            vec![popup(
                "menu",
                Anchor::Below(Rect::new(100.0, 760.0, 120.0, 32.0)),
                false,
                false,
                290.0,
                200.0,
            )]
        };
        settled(&mut ui, mk);
        let r = at(&ui, "menu");
        assert!(near(r.y, 760.0 - 6.0 - 200.0) && near(r.x, 100.0), "{r:?}");
        // with room below it opens there
        let mut ui = ui_only();
        let mk = || {
            vec![popup(
                "menu",
                Anchor::Below(Rect::new(100.0, 100.0, 120.0, 32.0)),
                false,
                false,
                290.0,
                200.0,
            )]
        };
        settled(&mut ui, mk);
        assert!(near(at(&ui, "menu").y, 138.0));
    }

    #[test]
    fn clamped_inside_window() {
        for (anchor, want) in [
            (
                Anchor::Below(Rect::new(1200.0, 100.0, 60.0, 30.0)),
                (W - 8.0 - 290.0, 136.0),
            ),
            (Anchor::Point(5.0, 5.0), (8.0, 8.0)),
            (Anchor::Point(1270.0, 790.0), (980.0, 590.0)),
        ] {
            let mut ui = ui_only();
            settled(&mut ui, || vec![popup("menu", anchor, false, false, 290.0, 200.0)]);
            let r = at(&ui, "menu");
            assert!(near(r.x, want.0) && near(r.y, want.1), "{anchor:?}: {r:?}");
            assert!(r.x >= 8.0 && r.y >= 8.0 && r.right() <= W - 8.0 && r.bottom() <= H - 8.0);
        }
        let mut ui = ui_only();
        settled(&mut ui, || vec![popup("dlg", Anchor::Center, true, true, 440.0, 300.0)]);
        let r = at(&ui, "dlg");
        assert!(near(r.x, 420.0) && near(r.y, 250.0), "{r:?}");
    }

    #[test]
    fn outside_press_dismisses_popup() {
        let mut ui = ui_only();
        let mk = || vec![popup("menu", Anchor::Point(400.0, 300.0), false, false, 290.0, 200.0)];
        settled(&mut ui, mk);
        // inside does nothing
        pointer(&mut ui, 500.0, 350.0);
        press(&mut ui, Mods::default());
        layout(&mut ui, W, H, |ui| {
            assert!(!ui.dismissed(id("menu")));
            div()
        });
        release(&mut ui);
        frame(&mut ui, mk());
        pointer(&mut ui, 50.0, 30.0);
        press(&mut ui, Mods::default());
        layout(&mut ui, W, H, |ui| {
            assert!(ui.dismissed(id("menu")));
            div()
        });
        layout(&mut ui, W, H, |ui| {
            assert!(!ui.dismissed(id("menu")), "one frame only");
            div()
        });
    }

    #[test]
    fn modal_blocks_hits_below() {
        let click_under = |modal: bool| {
            let mut ui = ui_only();
            let mk = || vec![popup("dlg", Anchor::Point(600.0, 300.0), modal, false, 300.0, 200.0)];
            settled(&mut ui, mk);
            pointer(&mut ui, 50.0, 30.0);
            frame(&mut ui, mk());
            press(&mut ui, Mods::default());
            frame(&mut ui, mk());
            release(&mut ui);
            layout(&mut ui, W, H, |ui| {
                ui.overlay(popup("dlg", Anchor::Point(600.0, 300.0), modal, false, 300.0, 200.0));
                assert_eq!(ui.hovered(id("under")), !modal);
                div().child(div().id(id("under")).size(200.0, 60.0))
            });
            ui.clicked(id("under"))
        };
        assert!(click_under(false));
        assert!(!click_under(true));
    }

    #[test]
    fn veil_press_dismisses_dialog() {
        let mut ui = ui_only();
        let mk = || vec![popup("dlg", Anchor::Center, true, true, 440.0, 300.0)];
        settled(&mut ui, mk);
        pointer(&mut ui, 50.0, 30.0);
        press(&mut ui, Mods::default());
        layout(&mut ui, W, H, |ui| {
            assert!(ui.dismissed(id("dlg")));
            div().child(div().id(id("under")).size(200.0, 60.0))
        });
        release(&mut ui);
        frame(&mut ui, mk());
        assert!(!ui.clicked(id("under")), "the veil took the press");
    }

    #[test]
    fn esc_closes_topmost_only() {
        let mut ui = ui_only();
        let mk = || {
            vec![
                popup("a", Anchor::Point(100.0, 100.0), false, false, 100.0, 100.0),
                popup("b", Anchor::Point(300.0, 100.0), false, false, 100.0, 100.0),
            ]
        };
        settled(&mut ui, mk);
        key(&mut ui, Key::Escape, Mods::default());
        layout(&mut ui, W, H, |ui| {
            assert!(ui.dismissed(id("b")) && !ui.dismissed(id("a")));
            assert!(!ui.key_pressed(Key::Escape), "the overlay used it up");
            div()
        });
        // b gone: the next Esc is a's
        frame(
            &mut ui,
            vec![popup("a", Anchor::Point(100.0, 100.0), false, false, 100.0, 100.0)],
        );
        key(&mut ui, Key::Escape, Mods::default());
        layout(&mut ui, W, H, |ui| {
            assert!(ui.dismissed(id("a")));
            div()
        });
    }

    fn with_tip(ui: &mut Ui) {
        layout(ui, W, H, |_| {
            div().child(
                div()
                    .id(id("btn"))
                    .absolute()
                    .left(300.0)
                    .top(300.0)
                    .size(40.0, 40.0)
                    .tooltip("Home", Some("C K"), Side::Right),
            )
        });
    }

    #[test]
    fn tooltip_waits_450ms() {
        let mut ui = ui_only();
        with_tip(&mut ui);
        pointer(&mut ui, 310.0, 310.0);
        with_tip(&mut ui);
        advance(&mut ui, 400);
        with_tip(&mut ui);
        assert!(ui.rect(id("ui.tip")).is_none());
        advance(&mut ui, 60);
        with_tip(&mut ui);
        let tip = at(&ui, "ui.tip");
        assert!(near(tip.x, 348.0) && near(tip.y + tip.h / 2.0, 320.0), "{tip:?}");
        // a press hides it until the pointer leaves
        press(&mut ui, Mods::default());
        with_tip(&mut ui);
        advance(&mut ui, 300);
        with_tip(&mut ui);
        advance(&mut ui, 300);
        with_tip(&mut ui);
        assert!(ui.rect(id("ui.tip")).is_none());
    }

    #[test]
    fn keyboard_tooltip_above_anchor() {
        let mut ui = ui_only();
        with_tip(&mut ui);
        ui.focus(id("btn"));
        key(&mut ui, Key::Char('x'), Mods::default());
        with_tip(&mut ui);
        advance(&mut ui, 500);
        with_tip(&mut ui);
        let tip = at(&ui, "ui.tip");
        assert!(near(tip.bottom(), 300.0 - 8.0), "{tip:?}");
        assert!(near(tip.x + tip.w / 2.0, 320.0), "{tip:?}");
    }

    // frames every 100 ms for secs seconds; true if the box was there at the end
    fn run_for(ui: &mut Ui, ms: u32, name: &str) -> bool {
        for _ in 0..ms / 100 {
            advance(ui, 100);
            frame(ui, vec![]);
        }
        ui.rect(id(name)).is_some()
    }

    #[test]
    fn toast_lives_5s_or_8s_with_action() {
        for (action, life) in [(None, 5000), (Some(("Undo", id("undo"))), 8000)] {
            let mut ui = ui_only();
            layout(&mut ui, W, H, |ui| {
                ui.toast("Saved", action);
                div()
            });
            assert!(ui.rect(id("ui.toast")).is_some());
            assert!(run_for(&mut ui, life - 200, "ui.toast"), "still up at {}", life - 200);
            // gone after it fades out
            assert!(run_for(&mut ui, 200 + 200, "ui.toast"), "fading");
            assert!(!run_for(&mut ui, 300, "ui.toast"), "gone after {life} ms and the fade");
        }
    }

    #[test]
    fn toast_sits_above_the_bottom() {
        let mut ui = ui_only();
        layout(&mut ui, W, H, |ui| {
            ui.toast("Saved", None);
            div()
        });
        run_for(&mut ui, 300, "ui.toast");
        assert!(near(at(&ui, "ui.toast").bottom(), H - 34.0));
        ui.set_toast_bottom(120.0);
        run_for(&mut ui, 100, "ui.toast");
        assert!(near(at(&ui, "ui.toast").bottom(), H - 120.0));
    }

    #[test]
    fn toast_action_click_closes() {
        let mut ui = ui_only();
        layout(&mut ui, W, H, |ui| {
            ui.toast("Removed from the queue", Some(("Undo", id("undo"))));
            div()
        });
        run_for(&mut ui, 400, "ui.toast");
        let a = at(&ui, "undo");
        pointer(&mut ui, a.x + a.w / 2.0, a.y + a.h / 2.0);
        frame(&mut ui, vec![]);
        press(&mut ui, Mods::default());
        frame(&mut ui, vec![]);
        release(&mut ui);
        layout(&mut ui, W, H, |ui| {
            assert!(ui.clicked(id("undo")));
            div()
        });
        assert!(!run_for(&mut ui, 500, "ui.toast"));
    }

    #[test]
    fn closing_overlay_draws_until_exit_ends() {
        let mut ui = ui_only();
        let mk = || vec![popup("menu", Anchor::Point(400.0, 300.0), false, false, 290.0, 200.0)];
        settled(&mut ui, mk);
        frame(&mut ui, vec![]);
        advance(&mut ui, 100);
        frame(&mut ui, vec![]);
        assert!(ui.rect(id("menu")).is_some(), "still drawn at 100 ms");
        advance(&mut ui, 100);
        frame(&mut ui, vec![]);
        assert!(ui.rect(id("menu")).is_none(), "gone after 180 ms");
    }

    #[test]
    fn overlays_render() {
        let Some(mut h) = engine::testing::headless() else {
            return;
        };
        let img = h.settle(600, 400, 1.0, |ui| {
            ui.overlay(popup("dlg", Anchor::Center, true, true, 300.0, 200.0));
            ui.toast("Saved", Some(("Undo", id("undo"))));
            div().bg(Color::rgba(0.2, 0.3, 0.5, 1.0)).size(600.0, 400.0)
        });
        assert_eq!(img.dimensions(), (600, 400));
    }
}

#[test]
fn back_button_is_seen_for_one_frame() {
    let mut ui = ui_only();
    layout(&mut ui, 100.0, 100.0, |_| div());
    assert!(!ui.back_pressed());
    testing::back_click(&mut ui);
    layout(&mut ui, 100.0, 100.0, |_| div());
    assert!(ui.back_pressed());
    layout(&mut ui, 100.0, 100.0, |_| div());
    assert!(!ui.back_pressed());
}

#[test]
fn fake_window_and_waker() {
    if let Some(win) = testing::fake_window() {
        win.waker().wake();
    }
    let hit = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let h = hit.clone();
    engine::Waker::new(std::sync::Arc::new(move || {
        h.store(true, std::sync::atomic::Ordering::SeqCst)
    }))
    .wake();
    assert!(hit.load(std::sync::atomic::Ordering::SeqCst));
}

#[test]
fn shift_wheel_zooms_a_zone_instead_of_scrolling() {
    let mut ui = ui_only();
    ui.set_reduce_motion(true);
    let mut zoomed = 0.0;
    let mut frame = |ui: &mut Ui| {
        layout(ui, 400.0, 400.0, |ui| {
            zoomed = ui.zoom_wheel(id("zone"));
            col()
                .scroll_y(id("page"))
                .h(400.0)
                .child(div().id(id("zone")).h(1000.0).no_shrink())
        });
        zoomed
    };
    frame(&mut ui);
    testing::pointer(&mut ui, 100.0, 50.0);
    frame(&mut ui);
    testing::wheel_shift(&mut ui, 0.0, -1.0);
    assert_eq!(frame(&mut ui), 48.0);
    frame(&mut ui);
    assert_eq!(ui.scroll_offset(id("page")), (0.0, 0.0));
    // without shift the zone doesn't zoom and the page scrolls
    testing::wheel(&mut ui, 0.0, -1.0);
    assert_eq!(frame(&mut ui), 0.0);
    frame(&mut ui);
    assert_eq!(ui.scroll_offset(id("page")), (0.0, 48.0));
}

#[test]
fn sideways_swipe_turns_on_release() {
    let mut ui = testing::ui_only();
    let mut frame = |swipe: Option<(f32, f32)>, wait: u32| {
        testing::advance(&mut ui, wait);
        match swipe {
            Some((dx, dy)) => testing::touchpad(&mut ui, dx, dy),
            None => testing::touchpad_end(&mut ui),
        }
        testing::layout(&mut ui, 800.0, 600.0, |_| div());
        (ui.back_pressed(), ui.forward_pressed(), ui.pan_progress())
    };
    assert_eq!(frame(Some((-60.0, 0.0)), 500), (false, false, Some((false, 0.5))));
    assert_eq!(frame(Some((-100.0, 0.0)), 16), (false, false, Some((false, 1.0))));
    assert_eq!(frame(None, 16), (true, false, None));
    // the momentum that follows turns nothing more
    assert_eq!(frame(Some((-200.0, 0.0)), 16), (false, false, None));
    frame(Some((200.0, 0.0)), 500);
    assert_eq!(frame(None, 16), (false, true, None));
    // taken back before lifting
    frame(Some((-200.0, 0.0)), 500);
    frame(Some((150.0, 0.0)), 16);
    assert_eq!(frame(None, 16), (false, false, None));
    // a slanted scroll is a scroll
    assert_eq!(frame(Some((200.0, 150.0)), 500), (false, false, None));
}
