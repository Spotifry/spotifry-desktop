//! Edit Home (mockup `home-e1.html`): every section folds to a bar to drag or move with the arrows, Shown or Hidden,
//! Reset to default, Done. The song playing now stays on top; the cards under it stay first and can only be hidden.

use super::home_layout::{Layout, Section};
use crate::{AppCx, art_at};
use engine::{Color, Cursor, El, Fit, Id, Role, TextStyle, Ui, col, div, icon, id, image, row, spacer, sub, text};

const BAR_H: f32 = 64.0;
const BAR_GAP: f32 = 8.0;
const PITCH: f32 = BAR_H + BAR_GAP;

fn ids(i: usize) -> (Id, Id, Id, Id) {
    let bar = sub(id("home.edit.bar"), i as u64);
    (sub(bar, 1), sub(bar, 2), sub(bar, 3), sub(bar, 4))
}

const CARDS_EYE: u64 = 0xcafe;

/// A round 34 px button for the arrows.
fn arrow<'a>(ui: &Ui, bid: Id, glyph: &'static str, label: &'static str) -> El<'a> {
    let th = ui.theme();
    let hot = ui.hovered(bid);
    div()
        .id(bid)
        .size(34.0, 34.0)
        .circle()
        .bg(th.ink(if hot { 0.08 } else { 0.0 }))
        .align_center()
        .justify_center()
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(label)
        .child(icon(glyph, 18.0, if hot { th.ink } else { th.ink(0.55) }))
}

fn eye<'a>(ui: &Ui, bid: Id, shown: bool, name: &str) -> El<'a> {
    let th = ui.theme();
    let hot = ui.hovered(bid);
    let ink = if hot { th.ink } else { th.ink(0.55) };
    let words = if shown { "Shown" } else { "Hidden" };
    row()
        .id(bid)
        .h(34.0)
        .gap(8.0)
        .pad(0.0, 12.0, 0.0, 12.0)
        .radius(17.0)
        .align_center()
        .bg(th.ink(if hot { 0.08 } else { 0.0 }))
        .cursor(Cursor::Pointer)
        .role(Role::Toggle)
        .toggled(shown)
        .label(format!("Show {name}"))
        .child(icon(if shown { "eye" } else { "eye-off" }, 18.0, ink))
        .child(text(words, TextStyle::albert(13.0, 600).color(ink).lines(1)))
}

fn preview<'a>(ui: &mut Ui, cx: &AppCx, s: Section) -> El<'a> {
    let th = *ui.theme();
    let tile = div().size(52.0, 40.0).no_shrink().radius(6.0).clip().bg(th.ink(0.08));
    match (s, super::home_shelves::preview(cx, s)) {
        (_, Some(url)) => {
            tile.child(image(ui.images.get(&art_at(&url, false), 52.0, 40.0, 2.0), Fit::Cover).size(52.0, 40.0))
        }
        (Section::Most, None) => tile
            .align_center()
            .justify_center()
            .child(text("1–10", TextStyle::albert(13.0, 700).color(th.ink(0.6)))),
        (Section::Cards, None) => tile
            .align_center()
            .justify_center()
            .child(icon("radio", 18.0, th.ink(0.6))),
        _ => tile
            .align_center()
            .justify_center()
            .child(icon("note", 18.0, th.ink(0.6))),
    }
}

struct Bar<'a> {
    s: Section,
    shown: bool,
    /// The grip and the arrows; `None` for the cards, which stay first.
    moves: Option<(Id, El<'a>, El<'a>)>,
    eye: El<'a>,
}

fn bar<'a>(ui: &mut Ui, cx: &AppCx, b: Bar<'a>, lifted: bool) -> El<'a> {
    let th = *ui.theme();
    let fixed = b.moves.is_none();
    let (grip, arrows) = match b.moves {
        Some((gid, up, down)) => (
            div()
                .id(gid)
                .w(24.0)
                .h(BAR_H)
                .no_shrink()
                .align_center()
                .justify_center()
                .role(Role::Button)
                .label(format!("Drag {}", b.s.name()))
                .child(icon("grip", 18.0, th.ink(0.35))),
            row().gap(2.0).child(up).child(down),
        ),
        None => (div().w(24.0).no_shrink(), row().w(70.0)),
    };
    let fill = match () {
        _ if lifted => th.ink(0.12),
        _ if fixed => Color::TRANSPARENT,
        _ => th.ink(0.045),
    };
    let dim = if b.shown { 1.0 } else { 0.45 };
    let mut el = row()
        .w_full()
        .h(BAR_H)
        .align_center()
        .gap(16.0)
        .pad(0.0, 14.0, 0.0, 10.0)
        .radius(12.0)
        .bg(fill)
        .child(grip.opacity(dim))
        .child(preview(ui, cx, b.s).opacity(dim))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .opacity(dim)
                .child(text(b.s.name(), TextStyle::manrope(16.0, 700).color(th.ink).lines(1)))
                .child(text(
                    b.s.line(),
                    TextStyle::albert(13.0, 400).color(th.ink(0.5)).lines(1),
                )),
        )
        .child(arrows.opacity(dim))
        .child(b.eye);
    el = if lifted {
        el.ring(1.5, 0.0, th.accent).ring_inside()
    } else {
        el.ring(1.0, 0.0, th.ink(0.06)).ring_inside()
    };
    el
}

fn header<'a>(ui: &Ui, reset: Id, done: Id) -> El<'a> {
    let th = ui.theme();
    let lit = ui.hovered(reset);
    row()
        .w_full()
        .align_center()
        .gap(14.0)
        .margin(44.0, 0.0, 8.0, 0.0)
        .pad(14.0, 0.0, 14.0, 0.0)
        .child(text("Edit Home", TextStyle::manrope(28.0, 700).color(th.ink).lines(1)))
        .child(text(
            "Drag to change the order. Hide what you don't use.",
            TextStyle::albert(14.0, 400).color(th.ink(0.55)).lines(1),
        ))
        .child(spacer())
        .child(
            div()
                .id(reset)
                .pad(9.0, 14.0, 9.0, 14.0)
                .radius(18.0)
                .bg(th.ink(if lit { 0.07 } else { 0.0 }))
                .cursor(Cursor::Pointer)
                .role(Role::Button)
                .label("Reset to default")
                .child(text(
                    "Reset to default",
                    TextStyle::albert(14.0, 600).color(if lit { th.ink } else { th.ink(0.6) }),
                )),
        )
        .child(
            div()
                .id(done)
                .pad(10.0, 20.0, 10.0, 20.0)
                .radius(20.0)
                .bg(if ui.hovered(done) {
                    th.accent.lerp(Color::WHITE, 0.08)
                } else {
                    th.accent
                })
                .cursor(Cursor::Pointer)
                .role(Role::Button)
                .label("Done")
                .child(text("Done", TextStyle::albert(14.0, 700).color(th.on_accent))),
        )
}

/// The page while editing; `done` turns true when Done is pressed. Every change is written to the prefs at once.
pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx, done: &mut bool) -> El<'a> {
    let th = *ui.theme();
    let (reset, finish) = (id("home.edit.reset"), id("home.edit.done"));
    let list = id("home.edit.list");
    let cards_eye = sub(list, CARDS_EYE);

    // this frame's clicks first, so the bars below are drawn from the new layout
    let now = Layout::read(&cx.settings);
    let n = now.order.len();
    let drag = ui.reorder(list, n, PITCH, |i| ids(i).0);
    let mut next = match drag.dropped {
        Some((from, to)) => now.moved(from, to),
        None => now.clone(),
    };
    for (i, s) in now.order.iter().enumerate() {
        let (_, up, down, eye) = ids(i);
        if ui.clicked(up) && i > 0 {
            next = next.moved(i, i - 1);
        }
        if ui.clicked(down) && i + 1 < n {
            next = next.moved(i, i + 1);
        }
        if ui.clicked(eye) {
            next = next.toggled(*s);
        }
    }
    if ui.clicked(cards_eye) {
        next = next.toggled(Section::Cards);
    }
    if ui.clicked(reset) {
        next = Layout::default();
    }
    if next != now {
        next.write(&cx.settings);
    }
    if ui.clicked(finish) {
        *done = true;
    }

    let cards = Bar {
        s: Section::Cards,
        shown: next.shown(Section::Cards),
        moves: None,
        eye: eye(ui, cards_eye, next.shown(Section::Cards), &Section::Cards.name()),
    };
    let mut bars = col().w_full().gap(BAR_GAP).child(bar(ui, cx, cards, false));
    for (i, s) in next.order.iter().copied().enumerate() {
        let (grip, up, down, eye_id) = ids(i);
        let b = Bar {
            s,
            shown: next.shown(s),
            moves: Some((
                grip,
                arrow(ui, up, "chevron-up", "Move up"),
                arrow(ui, down, "chevron-down", "Move down"),
            )),
            eye: eye(ui, eye_id, next.shown(s), &s.name()),
        };
        let el = bar(ui, cx, b, drag.lifts(i));
        let dy = ui.reorder_shift(&drag, i, PITCH);
        bars = bars.child(el.translate(0.0, dy));
    }
    col().w_full().child(header(ui, reset, finish)).child(bars).child(
        text(
            "Playing now always stays on top. Changes are saved on this computer.",
            TextStyle::albert(13.0, 400).color(th.ink(0.45)),
        )
        .margin(18.0, 0.0, 0.0, 0.0),
    )
}
