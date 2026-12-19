// widgets driven on the cpu: pointer and keys in, values and results out

use engine::testing::{self, layout, ui_only};
use engine::text::{TextStyle, TextSystem};
use engine::widgets::{FieldOpts, FieldOut, text_field};
use engine::{Key, Mods, Ui, col, id};
use std::sync::Arc;

const FIELD: &str = "field";

fn style() -> TextStyle {
    TextStyle::albert(17.0, 500)
}

// one frame with the field at the top-left of a 300 x 100 window, 20 px in
fn frame(ui: &mut Ui, value: &mut String) -> FieldOut {
    let mut out = FieldOut::default();
    layout(ui, 300.0, 100.0, |ui| {
        let opts = FieldOpts {
            style: style(),
            ..FieldOpts::default()
        };
        let (el, o) = text_field(ui, id(FIELD), value, opts);
        out = o;
        col().p(20.0).child(el)
    });
    out
}

fn x_of(s: &str) -> f32 {
    TextSystem::new_fast(Arc::new(|| {})).measure(s, &style()).0
}

fn click(ui: &mut Ui, value: &mut String, x: f32) {
    testing::pointer(ui, 20.0 + x, 25.0);
    testing::press(ui, Mods::default());
    testing::release(ui);
    frame(ui, value);
}

#[test]
fn field_click_places_caret() {
    let (mut ui, mut value) = (ui_only(), String::from("abcdef"));
    frame(&mut ui, &mut value);
    click(&mut ui, &mut value, x_of("abc"));
    assert!(ui.is_focused(id(FIELD)));
    testing::type_text(&mut ui, "X");
    let out = frame(&mut ui, &mut value);
    assert_eq!(value, "abcXdef");
    assert!(out.changed);
}

#[test]
fn field_double_click_selects_word() {
    let (mut ui, mut value) = (ui_only(), String::from("hello world"));
    frame(&mut ui, &mut value);
    let x = x_of("hello wo");
    click(&mut ui, &mut value, x);
    testing::advance(&mut ui, 100);
    click(&mut ui, &mut value, x);
    testing::type_text(&mut ui, "X");
    frame(&mut ui, &mut value);
    assert_eq!(value, "hello X");
}

#[test]
fn field_enter_submits_esc_cancels() {
    let (mut ui, mut value) = (ui_only(), String::from("name"));
    ui.focus(id(FIELD));
    frame(&mut ui, &mut value);
    testing::key(&mut ui, Key::Enter, Mods::default());
    let out = frame(&mut ui, &mut value);
    assert!(out.submitted && !out.cancelled);
    testing::key(&mut ui, Key::Escape, Mods::default());
    let out = frame(&mut ui, &mut value);
    assert!(out.cancelled && !out.submitted);
    assert!(!ui.is_focused(id(FIELD)));
}

#[test]
fn field_ctrl_a_and_backspace_clear() {
    let (mut ui, mut value) = (ui_only(), String::from("some words"));
    ui.focus(id(FIELD));
    frame(&mut ui, &mut value);
    let cmd = if ui.mac() {
        Mods {
            logo: true,
            ..Mods::default()
        }
    } else {
        Mods {
            ctrl: true,
            ..Mods::default()
        }
    };
    testing::key(&mut ui, Key::Char('a'), cmd);
    testing::key(&mut ui, Key::Backspace, Mods::default());
    frame(&mut ui, &mut value);
    assert_eq!(value, "");
}

// ---- the plain controls ----

use engine::widgets::{
    DialogButton, SliderLook, Tone, button, colour_picker, dialog, icon_button, link, menu_item, menu_panel,
    round_button, segmented, slider, spinner, switch, tick, window_controls_for,
};
use engine::{Anchor, Chrome, Color, Role, div, sub};

fn look() -> SliderLook {
    SliderLook {
        width: Some(290.0),
        track: 3.0,
        fill: Color::hex(0xFF8A3D),
        knob: 14.0,
        knob_on_hover: false,
    }
}

#[test]
fn switch_knob_positions() {
    // the knob sits 3 px in from the padding edge (inside the 1.5 px border), 18 px when on
    for (on, want) in [(false, 3.0), (true, 18.0)] {
        let mut ui = ui_only();
        layout(&mut ui, 100.0, 40.0, |ui| col().child(switch(ui, id("sw"), on)));
        let (outer, knob) = (ui.rect(id("sw")).unwrap(), ui.rect(sub(id("sw"), 0x4B)).unwrap());
        assert_eq!((outer.w, outer.h, knob.w), (38.0, 22.0, 13.0));
        assert_eq!(knob.x - outer.x - 1.5, want);
        assert_eq!(knob.y - outer.y - 1.5, 3.0);
    }
}

// one frame with the slider at the top-left of a 300 x 40 window
fn slide(ui: &mut Ui, value: f32) -> (Option<f32>, bool) {
    let mut out = (None, false);
    layout(ui, 300.0, 40.0, |ui| {
        let (el, v, done) = slider(ui, id("sl"), value, 0.0, 100.0, 1.0, look());
        out = (v, done);
        col().child(el)
    });
    out
}

#[test]
fn slider_click_sets_value() {
    let mut ui = ui_only();
    slide(&mut ui, 0.0);
    testing::pointer(&mut ui, 145.0, 10.0);
    testing::press(&mut ui, Mods::default());
    testing::release(&mut ui);
    assert_eq!(slide(&mut ui, 0.0), (Some(50.0), true));
}

#[test]
fn slider_drag_follows_then_releases() {
    let mut ui = ui_only();
    slide(&mut ui, 0.0);
    testing::pointer(&mut ui, 29.0, 10.0);
    testing::press(&mut ui, Mods::default());
    assert_eq!(slide(&mut ui, 0.0), (Some(10.0), false));
    // out past the end of the track, still held
    testing::pointer(&mut ui, 900.0, 80.0);
    assert_eq!(slide(&mut ui, 10.0), (Some(100.0), false));
    testing::release(&mut ui);
    assert_eq!(slide(&mut ui, 100.0), (None, true));
}

#[test]
fn slider_keys() {
    let mut ui = ui_only();
    ui.focus(id("sl"));
    slide(&mut ui, 50.0);
    for (key, value, want) in [
        (Key::Right, 50.0, 51.0),
        (Key::Left, 50.0, 49.0),
        (Key::PageUp, 50.0, 60.0),
        (Key::PageDown, 50.0, 40.0),
        (Key::Home, 50.0, 0.0),
        (Key::End, 50.0, 100.0),
    ] {
        testing::key(&mut ui, key, Mods::default());
        assert_eq!(slide(&mut ui, value), (Some(want), true), "{key:?}");
    }
}

fn pick(ui: &mut Ui, picked: usize) -> Option<usize> {
    let mut out = None;
    layout(ui, 300.0, 60.0, |ui| {
        let (el, o) = segmented(ui, id("seg"), &["Off", "Low", "High"], picked);
        out = o;
        col().child(el)
    });
    out
}

#[test]
fn segmented_click_and_arrows() {
    let mut ui = ui_only();
    pick(&mut ui, 0);
    let second = ui.rect(sub(id("seg"), 2)).unwrap();
    testing::pointer(&mut ui, second.x + 5.0, second.y + 5.0);
    testing::press(&mut ui, Mods::default());
    testing::release(&mut ui);
    assert_eq!(pick(&mut ui, 0), Some(1));
    // the click left the keyboard on that item
    testing::key(&mut ui, Key::Right, Mods::default());
    assert_eq!(pick(&mut ui, 1), Some(2));
    testing::key(&mut ui, Key::Right, Mods::default());
    assert_eq!(pick(&mut ui, 2), None);
}

#[test]
fn tick_tristate() {
    let (bar, check) = (id("widgets.tick.bar"), id("widgets.tick.check"));
    for (on, has_bar, has_check) in [
        (None, true, false),
        (Some(true), false, true),
        (Some(false), false, false),
    ] {
        let mut ui = ui_only();
        layout(&mut ui, 40.0, 40.0, |ui| col().child(tick(ui, on)));
        assert_eq!(
            (ui.rect(bar).map(|r| (r.w, r.h)), ui.rect(check).map(|r| r.w)),
            (has_bar.then_some((10.0, 2.0)), has_check.then_some(12.0)),
            "{on:?}"
        );
    }
}

#[test]
fn spinner_keeps_moving_and_stills_on_reduce() {
    let mut ui = ui_only();
    let end = layout(&mut ui, 40.0, 40.0, |ui| col().child(spinner(ui, 20.0, Color::WHITE)));
    assert!(end.moving);
    ui.set_reduce_motion(true);
    let end = layout(&mut ui, 40.0, 40.0, |ui| col().child(spinner(ui, 20.0, Color::WHITE)));
    assert!(!end.moving);
}

// one frame of a three item menu: which item has the highlight, and which was clicked
fn menu(ui: &mut Ui) -> ([bool; 3], Option<usize>) {
    let mut out = ([false; 3], None);
    layout(ui, 400.0, 300.0, |ui| {
        let ids = [id("m0"), id("m1"), id("m2")];
        let items = vec![
            menu_item(ui, ids[0], Some("play"), "Play next", None, Tone::Plain),
            menu_item(ui, ids[1], None, "Speed", Some("1.0x"), Tone::Plain),
            menu_item(ui, ids[2], None, "Remove", None, Tone::Danger),
        ];
        let panel = menu_panel(ui, id("panel"), 290.0, items);
        out = (ids.map(|i| ui.is_focused(i)), ids.iter().position(|i| ui.clicked(*i)));
        col().child(panel)
    });
    out
}

#[test]
fn menu_arrow_keys_highlight_and_enter_picks() {
    let mut ui = ui_only();
    menu(&mut ui);
    for (key, lit) in [
        (Key::Down, [true, false, false]),
        (Key::Down, [false, true, false]),
        (Key::Up, [true, false, false]),
        (Key::Up, [false, false, true]),
        (Key::Down, [true, false, false]),
    ] {
        testing::key(&mut ui, key, Mods::default());
        assert_eq!(menu(&mut ui).0, lit, "{key:?}");
    }
    testing::key(&mut ui, Key::Down, Mods::default());
    menu(&mut ui);
    testing::key(&mut ui, Key::Enter, Mods::default());
    assert_eq!(menu(&mut ui).1, Some(1));
}

fn ask(ui: &mut Ui) -> (bool, bool) {
    let mut out = (false, false);
    layout(ui, 800.0, 600.0, |ui| {
        let buttons = vec![
            DialogButton {
                id: id("cancel"),
                label: "Cancel",
                tone: Tone::Plain,
                primary: false,
                cancel: true,
            },
            DialogButton {
                id: id("make"),
                label: "Create",
                tone: Tone::Accent,
                primary: true,
                cancel: false,
            },
        ];
        let o = dialog(ui, id("dlg"), "New playlist", Some("Name it."), 440.0, div(), buttons);
        assert!(o.modal && o.veil && matches!(o.anchor, Anchor::Center));
        out = (ui.clicked(id("make")), ui.clicked(id("cancel")));
        ui.overlay(o);
        div()
    });
    out
}

#[test]
fn dialog_enter_is_primary_esc_is_cancel() {
    let mut ui = ui_only();
    ask(&mut ui);
    ask(&mut ui);
    testing::key(&mut ui, Key::Enter, Mods::default());
    assert_eq!(ask(&mut ui), (true, false));
    testing::key(&mut ui, Key::Escape, Mods::default());
    assert_eq!(ask(&mut ui), (false, true));
}

#[test]
fn dialog_enter_on_focused_cancel_is_cancel() {
    let mut ui = ui_only();
    ask(&mut ui);
    ask(&mut ui);
    ui.focus(id("cancel"));
    ask(&mut ui);
    testing::key(&mut ui, Key::Enter, Mods::default());
    let (make, cancel) = ask(&mut ui);
    assert!(!make, "Enter on a focused Cancel must not press Create");
    assert!(cancel);
}

#[test]
fn window_controls_empty_on_mac() {
    let ctl = |own_controls| Chrome {
        own_controls,
        left_inset: 0.0,
        bar_height: 52.0,
    };
    let first = sub(id("widgets.window"), 1);
    let mut ui = ui_only();
    layout(&mut ui, 200.0, 60.0, |ui| {
        col().child(window_controls_for(ui, ctl(false), false).0)
    });
    assert!(ui.rect(first).is_none());
    layout(&mut ui, 200.0, 60.0, |ui| {
        col().child(window_controls_for(ui, ctl(true), false).0)
    });
    let (a, b) = (ui.rect(first).unwrap(), ui.rect(sub(id("widgets.window"), 2)).unwrap());
    assert_eq!((a.w, a.h, b.x - a.x), (30.0, 30.0, 34.0));
    testing::pointer(&mut ui, a.x + 5.0, a.y + 5.0);
    testing::press(&mut ui, Mods::default());
    testing::release(&mut ui);
    let mut hit = None;
    layout(&mut ui, 200.0, 60.0, |ui| {
        let (el, h) = window_controls_for(ui, ctl(true), false);
        hit = h;
        col().child(el)
    });
    assert_eq!(hit, Some(engine::widgets::Control::Minimise));
}

fn pickc(ui: &mut Ui, hsv: &mut (f32, f32, f32)) -> bool {
    let mut changed = false;
    layout(ui, 300.0, 300.0, |ui| {
        let (el, c) = colour_picker(ui, id("cp"), hsv);
        changed = c;
        col().child(el)
    });
    changed
}

#[test]
fn colour_picker_drag_maps_hsv() {
    let mut ui = ui_only();
    let mut hsv = (30.0, 1.0, 1.0);
    pickc(&mut ui, &mut hsv);
    testing::pointer(&mut ui, 130.0, 40.0);
    testing::press(&mut ui, Mods::default());
    testing::release(&mut ui);
    assert!(pickc(&mut ui, &mut hsv));
    assert_eq!(hsv, (30.0, 0.5, 0.75));
    // the hue bar sits under the square and the 14 px gap
    let bar = ui.rect(sub(id("cp"), 2)).unwrap();
    testing::pointer(&mut ui, 130.0, bar.y + 10.0);
    testing::press(&mut ui, Mods::default());
    testing::release(&mut ui);
    assert!(pickc(&mut ui, &mut hsv));
    assert_eq!(hsv, (180.0, 0.5, 0.75));
}

#[test]
fn buttons_have_roles_and_labels() {
    let mut ui = ui_only();
    layout(&mut ui, 10.0, 10.0, |ui| {
        let rl = |el: &engine::El<'_>| {
            let (r, l) = el.role_label();
            (r, l.map(str::to_string))
        };
        let b = button(ui, id("b"), "Create", None, Tone::Accent);
        assert_eq!(rl(&b), (Some(Role::Button), Some("Create".into())));
        let b = icon_button(ui, id("ib"), "play", 36.0, 18.0, "Play");
        assert_eq!(rl(&b), (Some(Role::Button), Some("Play".into())));
        let b = round_button(ui, id("rb"), "play", 48.0, Tone::Ink, "Play or pause");
        assert_eq!(rl(&b), (Some(Role::Button), Some("Play or pause".into())));
        let b = link(ui, id("l"), "Learn more", TextStyle::albert(14.0, 500));
        assert_eq!(rl(&b), (Some(Role::Link), Some("Learn more".into())));
        let b = menu_item(ui, id("mi"), None, "Remove", None, Tone::Danger);
        assert_eq!(rl(&b), (Some(Role::MenuItem), Some("Remove".into())));
        let (b, _, _) = slider(ui, id("s"), 1.0, 0.0, 2.0, 1.0, look());
        assert_eq!(b.role_label().0, Some(Role::Slider));
        div()
    });
}
