// Adapted from Mochy Desktop (https://github.com/ryukeicii/Mochy-Desktop), GPL-3.0.
// ready-made controls built from El boxes; their state lives in ui.memory under their Id

mod chrome;
mod field;
mod menu;
mod picker;

pub use chrome::{Control, window_controls, window_controls_for};
pub use field::{FieldOpts, FieldOut, text_field};
pub use menu::{DialogButton, dialog, menu_back, menu_divider, menu_item, menu_note, menu_panel};
pub use picker::colour_picker;

use crate::gfx::{Color, Rect};
use crate::text::TextStyle;
use crate::ui::{
    Curve, El, Id, Key, Motion, Role, Side, Tween, Ui, div, icon as glyph, key_caps, paint, row, sub, text,
};
use std::borrow::Cow;

// how a button or round button is coloured
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Accent,
    Danger,
    Ink,
}

fn small(ui: &Ui) -> Tween {
    Motion::small(ui.reduce_motion())
}

// 0 to 1 as the pointer comes onto the box (150 ms)
pub fn hover(ui: &mut Ui, id: Id) -> f32 {
    let on = ui.hovered(id);
    let tween = small(ui);
    ui.flag(sub(id, 0x48), on, tween)
}

// a hover tint under the pointer and a stronger one while pressed, a pointer cursor, the focus ring, and Space and
// Enter as a click; draws a background, so give it a box that has none of its own
pub fn press<'a>(ui: &mut Ui, id: Id, el: El<'a>) -> El<'a> {
    let ink = ui.theme().ink;
    let target = if ui.pressed(id) {
        0.10
    } else if ui.hovered(id) {
        0.05
    } else {
        0.0
    };
    let tween = small(ui);
    let tint = ui.anim(sub(id, 0x50), target, tween);
    el.id(id).bg(ink.with_alpha(tint)).role(Role::Button)
}

// moves up 2 px over 200 ms while `id`, a box the caller made the hover target, is under the pointer
pub fn lift<'a>(ui: &mut Ui, id: Id, el: El<'a>) -> El<'a> {
    let up = if ui.hovered(id) { -2.0 } else { 0.0 };
    let tween = Tween::new(if ui.reduce_motion() { 0 } else { 200 }, Curve::Ease);
    let y = ui.anim(sub(id, 0x4C), up, tween);
    el.translate(0.0, y)
}

pub fn button<'a>(ui: &mut Ui, id: Id, label: &'a str, icon: Option<&'static str>, tone: Tone) -> El<'a> {
    button_el(ui, id, Cow::Borrowed(label), icon, tone)
}

// the same with a label the box may own, for overlays that outlive the frame
fn button_el<'a>(ui: &mut Ui, id: Id, label: Cow<'a, str>, icon: Option<&'static str>, tone: Tone) -> El<'a> {
    let th = *ui.theme();
    let t = hover(ui, id);
    let (fg, bg) = match tone {
        Tone::Plain => (th.ink(0.7).lerp(th.ink, t), th.ink(0.07 * t)),
        Tone::Accent => (th.on_accent, th.accent),
        Tone::Danger => (th.on_danger, th.danger),
        Tone::Ink => (th.bg, th.ink),
    };
    row()
        .id(id)
        .gap(8.0)
        .pad(9.0, 16.0, 9.0, 16.0)
        .radius(12.0)
        .bg(bg)
        .role(Role::Button)
        .label(label.to_string())
        .child_opt(icon.map(|name| glyph(name, 18.0, fg)))
        .child(text(label, TextStyle::albert(14.0, 600).color(fg).lines(1)))
}

pub fn icon_button<'a>(ui: &mut Ui, id: Id, icon: &'static str, size: f32, glyph_px: f32, label: &'a str) -> El<'a> {
    let th = *ui.theme();
    let t = hover(ui, id);
    row()
        .id(id)
        .size(size, size)
        .no_shrink()
        .justify_center()
        .radius(size / 2.0)
        .bg(th.ink(0.08 * t))
        .role(Role::Button)
        .label(label)
        .tooltip(label, None, Side::Top)
        .child(glyph(icon, glyph_px, th.ink(0.7).lerp(th.ink, t)))
}

// a filled circle: Accent is accent on on_accent, Ink is ink on the background
pub fn round_button<'a>(ui: &mut Ui, id: Id, icon: &'static str, size: f32, tone: Tone, label: &'a str) -> El<'a> {
    let th = *ui.theme();
    let (bg, fg) = match tone {
        Tone::Accent => (th.accent, th.on_accent),
        Tone::Danger => (th.danger, th.on_danger),
        Tone::Ink => (th.ink, th.bg),
        Tone::Plain => (th.ink(0.08), th.ink),
    };
    row()
        .id(id)
        .size(size, size)
        .no_shrink()
        .justify_center()
        .circle()
        .bg(bg)
        .role(Role::Button)
        .label(label)
        .tooltip(label, None, Side::Top)
        .child(glyph(icon, (size * 0.45).round(), fg))
}

// words that underline in the ink colour under the pointer
pub fn link<'a>(ui: &mut Ui, id: Id, label: &'a str, style: TextStyle) -> El<'a> {
    let style = if ui.hovered(id) {
        style.color(ui.theme().ink).underline(3.0, 1.0)
    } else {
        style
    };
    text(label, style).id(id).self_start().role(Role::Link).label(label)
}

// shows on or off and nothing else: the row around it takes the click and the role, so it has no click of its own
pub fn switch<'a>(ui: &mut Ui, id: Id, on: bool) -> El<'a> {
    let th = *ui.theme();
    let tween = Tween::new(if ui.reduce_motion() { 0 } else { 150 }, Curve::Ease);
    let t = ui.flag(sub(id, 0x53), on, tween);
    let knob = div()
        .passive(sub(id, 0x4B))
        .absolute()
        .left(3.0 + 15.0 * t)
        .top(3.0)
        .size(13.0, 13.0)
        .circle()
        .bg(th.ink(0.5).lerp(th.on_accent, t));
    div()
        .passive(id)
        .size(38.0, 22.0)
        .no_shrink()
        .radius(11.0)
        .border(1.5, th.ink(0.28).lerp(th.accent, t))
        .bg(th.accent.with_alpha(t))
        .toggled(on)
        .child(knob)
}

// one pick out of several; the arrow keys move the pick while an item has the keyboard
pub fn segmented<'a>(ui: &mut Ui, id: Id, labels: &[&'a str], picked: usize) -> (El<'a>, Option<usize>) {
    let item = |i: usize| sub(id, i as u64 + 1);
    let last = labels.len().saturating_sub(1);
    let mut out = (0..labels.len()).find(|&i| ui.clicked(item(i)));
    if let Some(at) = (0..labels.len()).find(|&i| ui.is_focused(item(i))) {
        let to = if ui.key_pressed(Key::Right) {
            Some((at + 1).min(last))
        } else if ui.key_pressed(Key::Left) {
            Some(at.saturating_sub(1))
        } else {
            None
        };
        if let Some(to) = to {
            ui.focus(item(to));
            out = Some(to);
        }
    }
    let mut strip = row().gap(2.0).no_shrink().role(Role::Group);
    for (i, label) in labels.iter().enumerate() {
        strip = strip.child(pill(ui, item(i), label, i == picked, Role::Tab));
    }
    (strip, out.filter(|&i| i != picked))
}

// a speed preset: one segmented item on its own
pub fn chip<'a>(ui: &mut Ui, id: Id, label: &'a str, on: bool) -> El<'a> {
    pill(ui, id, label, on, Role::Button)
}

fn pill<'a>(ui: &mut Ui, id: Id, label: &'a str, on: bool, role: Role) -> El<'a> {
    let th = *ui.theme();
    let t = hover(ui, id);
    let lit = if on { 1.0 } else { t };
    let bg = if on { th.ink(0.11) } else { th.ink(0.06 * t) };
    let style = TextStyle::albert(13.0, if on { 600 } else { 400 })
        .color(th.ink(0.5).lerp(th.ink, lit))
        .lines(1);
    row()
        .id(id)
        .pad(6.0, 11.0, 6.0, 11.0)
        .radius(15.0)
        .bg(bg)
        .role(role)
        .label(label)
        .toggled(on)
        .child(text(label, style))
}

pub struct SliderLook {
    // None fills the room it is given
    pub width: Option<f32>,
    pub track: f32,
    pub fill: Color,
    pub knob: f32,
    // the knob shows only under the pointer or while dragging
    pub knob_on_hover: bool,
}

// the box and the pointer, while a press on `id` is held, was just let go or clicked; and whether it has ended
pub fn drag_point(ui: &mut Ui, id: Id) -> Option<(Rect, (f32, f32), bool)> {
    #[derive(Default)]
    struct Held(bool);
    let down = ui.held(id);
    let was = std::mem::replace(&mut ui.memory::<Held>(sub(id, 0x44)).0, down);
    if !(down || was || ui.clicked(id)) {
        return None;
    }
    Some((ui.rect(id)?, ui.pointer()?, !down))
}

// the value after a click or drag on the track (snapped to step) or a key, and whether the change is done
pub fn slider<'a>(
    ui: &mut Ui,
    id: Id,
    value: f32,
    min: f32,
    max: f32,
    step: f32,
    look: SliderLook,
) -> (El<'a>, Option<f32>, bool) {
    let th = *ui.theme();
    let span = (max - min).max(1e-6);
    let snap = |v: f32| {
        let v = if step > 0.0 {
            min + ((v - min) / step).round() * step
        } else {
            v
        };
        v.clamp(min, max)
    };
    let (mut new, mut released) = (None, false);
    if let Some((r, (px, _), ended)) = drag_point(ui, id).filter(|(r, ..)| r.w > 0.0) {
        new = Some(snap(min + (px - r.x) / r.w * span));
        released = ended;
    }
    if let Some(v) = ui.a11y_number(id) {
        new = Some(snap(v as f32));
        released = true;
    }
    if ui.is_focused(id) {
        let (k, page) = (if step > 0.0 { step } else { span / 100.0 }, span / 10.0);
        let from = new.unwrap_or(value);
        let keyed = if ui.key_pressed(Key::Right) || ui.key_pressed(Key::Up) {
            Some(from + k)
        } else if ui.key_pressed(Key::Left) || ui.key_pressed(Key::Down) {
            Some(from - k)
        } else if ui.key_pressed(Key::PageUp) {
            Some(from + page)
        } else if ui.key_pressed(Key::PageDown) {
            Some(from - page)
        } else if ui.key_pressed(Key::Home) {
            Some(min)
        } else if ui.key_pressed(Key::End) {
            Some(max)
        } else {
            None
        };
        if let Some(v) = keyed {
            new = Some(snap(v));
            released = true;
        }
    }
    let new = new.filter(|v| (v - value).abs() > 1e-6);
    let shown = new.unwrap_or(value);
    let frac = ((shown - min) / span).clamp(0.0, 1.0);
    let near = ui.hovered(id) || ui.held(id);
    let tween = small(ui);
    let knob_alpha = if look.knob_on_hover {
        ui.flag(sub(id, 0x4F), near, tween)
    } else {
        1.0
    };
    let knob = div()
        .absolute()
        .right(-look.knob / 2.0)
        .top((look.track - look.knob) / 2.0)
        .size(look.knob, look.knob)
        .circle()
        .bg(look.fill.mul_alpha(knob_alpha));
    let fill = div()
        .absolute()
        .left(0.0)
        .top(0.0)
        .bottom(0.0)
        .w_pct(frac)
        .radius(look.track / 2.0)
        .bg(look.fill)
        .child(knob);
    let track = div()
        .w_full()
        .h(look.track)
        .radius(look.track / 2.0)
        .bg(th.ink(0.14))
        .child(fill);
    let root =
        row()
            .id(id)
            .h(20.0)
            .role(Role::Slider)
            .value(format!("{shown}"))
            .range(min as f64, max as f64, step as f64);
    let root = match look.width {
        Some(w) => root.w(w).no_shrink(),
        None => root.w_full(),
    };
    (root.child(track), new, released)
}

// a select circle; None is the "some ticked" state
pub fn tick<'a>(ui: &mut Ui, on: Option<bool>) -> El<'a> {
    let th = *ui.theme();
    let mark = match on {
        Some(true) => Some(
            paint(move |p, r| {
                // the check at stroke 3 of 24, drawn at 12 px
                let mut path = crate::Path::new();
                path.move_to(r.x + 2.5, r.y + 6.0);
                path.line_to(r.x + 5.0, r.y + 8.5);
                path.line_to(r.x + 9.5, r.y + 3.5);
                let style = crate::PathStyle::Stroke {
                    width: 1.5,
                    dash: None,
                    round: true,
                };
                p.scene.path(p.text, &path, style, p.theme.on_accent);
            })
            .passive(crate::id("widgets.tick.check"))
            .size(12.0, 12.0),
        ),
        None => Some(
            div()
                .passive(crate::id("widgets.tick.bar"))
                .size(10.0, 2.0)
                .radius(1.0)
                .bg(th.on_accent),
        ),
        Some(false) => None,
    };
    let lit = on != Some(false);
    row()
        .size(20.0, 20.0)
        .no_shrink()
        .justify_center()
        .circle()
        .border(1.5, if lit { th.accent } else { th.ink(0.35) })
        .bg(if lit { th.accent } else { Color::TRANSPARENT })
        .child_opt(mark)
}

// 270 degrees of ring turning once a second; under reduced motion still, at 75%
pub fn spinner<'a>(ui: &mut Ui, size: f32, color: Color) -> El<'a> {
    let turn = if ui.reduce_motion() {
        0.0
    } else {
        ui.time().rem_euclid(1.0)
    };
    if !ui.reduce_motion() {
        ui.keep_moving();
    }
    let width = size / 10.0;
    paint(move |p, r| {
        let c = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        p.scene
            .arc(c, size / 2.0 - width * 1.5, width, turn, turn + 0.75, color);
    })
    .size(size, size)
    .no_shrink()
    .role(Role::ProgressBar)
    .label("Loading")
}

// a track circle with the first `part` (0 to 1) of a turn filled from 12 o'clock clockwise
pub fn progress_ring<'a>(size: f32, width: f32, part: f32, track: Color, fill: Color) -> El<'a> {
    let part = part.clamp(0.0, 1.0);
    paint(move |p, r| {
        let c = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        let radius = (size - width) / 2.0;
        p.scene.arc(c, radius, width, 0.0, 1.0, track);
        p.scene.arc(c, radius, width, 0.0, part, fill);
    })
    .size(size, size)
    .no_shrink()
    .role(Role::ProgressBar)
    .value(format!("{}%", (part * 100.0).round()))
}

// one key cap for each word of a shortcut like "C K"
pub fn kbd<'a>(ui: &Ui, keys: &str, small: bool) -> El<'a> {
    let th = *ui.theme();
    let (style, border, radius, pad) = if small {
        (
            TextStyle::albert(11.0, 600).color(th.ink(0.6)),
            th.ink(0.2),
            4.0,
            (1.0, 5.0),
        )
    } else {
        (
            TextStyle::albert(12.0, 600).color(th.ink(0.4)),
            th.ink(0.16),
            6.0,
            (4.0, 7.0),
        )
    };
    row()
        .gap(4.0)
        .no_shrink()
        .role(Role::Label)
        .label(keys.to_string())
        .children(key_caps(keys, ui.mac()).into_iter().map(|cap| {
            // the padding goes on a box around the words, since words drawn by a text box ignore their own
            div()
                .border(1.0, border)
                .radius(radius)
                .pad(pad.0, pad.1, pad.0, pad.1)
                .child(text(cap, style.clone().lines(1)))
        }))
}

// a strip that goes from clear to `color` toward `side`, to lay over the edge of a scrolled list
pub fn scroll_fade<'a>(color: Color, side: Side, length: f32) -> El<'a> {
    let (angle, el) = match side {
        Side::Bottom => (180.0, div().w_full().h(length)),
        Side::Top => (0.0, div().w_full().h(length)),
        Side::Right => (90.0, div().h_full().w(length)),
        Side::Left => (270.0, div().h_full().w(length)),
    };
    el.gradient(angle, &[(0.0, color.with_alpha(0.0)), (0.4, color), (1.0, color)])
}
