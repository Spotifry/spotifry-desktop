// the colour square and hue bar of the accent colour dialog

use super::drag_point;
use crate::color::from_hsv;
use crate::gfx::Color;
use crate::ui::{El, Id, Role, Ui, col, div, sub};

const W: f32 = 260.0;
const SQUARE_H: f32 = 160.0;
const BAR_H: f32 = 22.0;
const KNOB: f32 = 18.0;

fn knob<'a>(x: f32, y: f32, fill: Color) -> El<'a> {
    div()
        .absolute()
        .left(x - KNOB / 2.0)
        .top(y)
        .size(KNOB, KNOB)
        .circle()
        .bg(fill)
        .border(2.0, Color::WHITE)
}

// hue (0 to 360), saturation and value (0 to 1) picked by clicking or dragging on the square and the bar;
// says whether this frame changed them
pub fn colour_picker<'a>(ui: &mut Ui, id: Id, hsv: &mut (f32, f32, f32)) -> (El<'a>, bool) {
    let (square, bar) = (sub(id, 1), sub(id, 2));
    let before = *hsv;
    if let Some((r, (px, py), _)) = drag_point(ui, square).filter(|(r, ..)| r.w > 0.0 && r.h > 0.0) {
        hsv.1 = ((px - r.x) / r.w).clamp(0.0, 1.0);
        hsv.2 = 1.0 - ((py - r.y) / r.h).clamp(0.0, 1.0);
    }
    if let Some((r, (px, _), _)) = drag_point(ui, bar).filter(|(r, ..)| r.w > 0.0) {
        hsv.0 = ((px - r.x) / r.w).clamp(0.0, 1.0) * 360.0;
    }
    let (h, s, v) = *hsv;
    let hue = from_hsv(h, 1.0, 1.0);
    let picked = from_hsv(h, s, v);
    let white_to_hue = div()
        .absolute()
        .inset(0.0)
        .gradient(90.0, &[(0.0, Color::WHITE), (1.0, hue)])
        .child(
            div()
                .absolute()
                .inset(0.0)
                .gradient(180.0, &[(0.0, Color::BLACK.with_alpha(0.0)), (1.0, Color::BLACK)]),
        )
        .radius(12.0)
        .clip();
    let square_el = div()
        .id(square)
        .size(W, SQUARE_H)
        .role(Role::Slider)
        .label("Colour shade")
        .child(white_to_hue)
        .child(knob(s * W, (1.0 - v) * SQUARE_H - KNOB / 2.0, picked));
    let stops: Vec<(f32, Color)> = (0..7)
        .map(|i| (i as f32 / 6.0, from_hsv(i as f32 * 60.0, 1.0, 1.0)))
        .collect();
    let bar_el = div()
        .id(bar)
        .size(W, BAR_H)
        .role(Role::Slider)
        .label("Hue")
        .child(
            div()
                .absolute()
                .inset(0.0)
                .radius(BAR_H / 2.0)
                .gradient(90.0, &stops)
                .clip(),
        )
        .child(knob(h / 360.0 * W, 2.0, hue));
    let el = col().gap(14.0).no_shrink().child(square_el).child(bar_el);
    (el, (h, s, v) != before)
}
