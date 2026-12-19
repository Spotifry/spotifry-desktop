//! The Bands tab: ten sliders to draw a curve, and one band's frequency, level and width below.

use super::text::{db_text, hz_label, hz_text, mb_at, q_word, sweep};
use super::{done, shape};
use crate::AppCx;
use crate::pages::kit::{action, slide_row};
use audio::eq::{EQ_BANDS, EQ_MAX_MB, eq_hz_at, eq_hz_pos, eq_presets, eq_q_at, eq_q_pos};
use audio::{BandShape, SoundSettings};
use engine::{Color, Cursor, El, Path, PathStyle, Rect, Role, TextStyle, Ui, col, id, paint, row, sub, text as words};

const HEIGHT: f32 = 250.0;
const TOP: f32 = 34.0;
const GAP: f32 = 30.0;
const STEP_MB: i32 = 50;

/// Whether "back" has anything to undo: a band moved from its place, or levels that differ from the last preset.
pub fn can_go_back(shape: &BandShape, levels: &[i32; EQ_BANDS], base: Option<&[i32; EQ_BANDS]>) -> bool {
    !shape.is_default() || base.is_some_and(|b| b != levels)
}

/// The column under `x` (from the left edge of a strip `width` wide).
pub fn column_at(x: f32, width: f32) -> usize {
    ((x / width * EQ_BANDS as f32) as isize).clamp(0, EQ_BANDS as isize - 1) as usize
}

pub fn editor_title(band: usize, hz: f64) -> String {
    format!("Band {} of {EQ_BANDS} · {}", band + 1, hz_text(hz.round() as i32))
}

/// The level in millibels for a slider position in dB, snapped to half a dB.
pub fn level_from_slider(db: f32) -> i32 {
    (((db * 100.0 / STEP_MB as f32).round() as i32) * STEP_MB).clamp(-EQ_MAX_MB, EQ_MAX_MB)
}

fn base_levels(s: &SoundSettings) -> Option<[i32; EQ_BANDS]> {
    let base = s.eq_base.as_deref()?;
    eq_presets().into_iter().find(|(n, _)| *n == base).map(|(_, l)| l)
}

/// The settings after "Back to …" / "Reset bands": the last preset with its own levels, or every band in its place.
fn back_set(s: &SoundSettings) -> SoundSettings {
    let mut s = s.clone();
    s.eq_shape = BandShape::DEFAULT;
    if let (Some(l), Some(b)) = (base_levels(&s), s.eq_base.clone()) {
        s.eq_preset = Some(b);
        s.eq_levels_mb = l;
    }
    s
}

#[derive(Default)]
struct Held {
    selected: usize,
    last: Option<(usize, i32)>,
}

pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
    let th = *ui.theme();
    let me = id("equalizer.bands");
    let gid = sub(me, 1);
    let s = cx.sound().clone();
    let levels = s.eq_levels_mb;
    let base = base_levels(&s);
    let go_back = can_go_back(&s.eq_shape, &levels, base.as_ref());

    let back_id = sub(me, 2);
    if go_back && ui.clicked(back_id) {
        cx.set_sound(back_set(&s), true);
    }

    let (clicked, pressed) = (ui.clicked(gid), ui.pressed(gid));
    let pointer = ui.pointer().zip(ui.rect(gid));
    let hot = pointer
        .filter(|(_, r)| ui.hovered(gid) && r.w > 0.0)
        .map(|((px, _), r)| column_at(px - r.x, r.w));
    let mut held = std::mem::take(ui.memory::<Held>(gid));
    if let Some(((px, py), r)) = pointer.filter(|(_, r)| r.w > 0.0) {
        let at = (
            column_at(px - r.x, r.w),
            mb_at((py - r.y) as f64, TOP as f64, (r.h - GAP) as f64),
        );
        if pressed {
            match held.last {
                Some((b, mb)) => shape(cx, &sweep(b, mb, at.0, at.1)),
                None => shape(cx, &[at]),
            }
            held.last = Some(at);
            held.selected = at.0;
        } else if held.last.take().is_some() {
            done(cx);
        } else if clicked {
            held.selected = at.0;
            shape(cx, &[at]);
            done(cx);
        }
    } else if held.last.take().is_some() {
        done(cx);
    }
    let b = held.selected.min(EQ_BANDS - 1);
    let (prev, next) = (sub(me, 3), sub(me, 4));
    if b > 0 && ui.clicked(prev) {
        held.selected = b - 1;
    }
    if b < EQ_BANDS - 1 && ui.clicked(next) {
        held.selected = b + 1;
    }
    let moved = s.eq_shape.moved(b);
    let reset_id = sub(me, 5);
    if moved && ui.clicked(reset_id) {
        let d = BandShape::DEFAULT;
        let mut n = s.clone();
        n.eq_shape = s.eq_shape.with(b, d.hz[b], d.q[b]);
        cx.set_sound(n, true);
    }
    let selected = held.selected;
    *ui.memory::<Held>(gid) = held;

    let shape_now = s.eq_shape;
    let canvas = paint(move |p, r| {
        let th = *p.theme;
        let (w, bottom) = (r.w / EQ_BANDS as f32, r.y + r.h - GAP);
        let (top, track) = (r.y + TOP, 3.0);
        let y = |mb: i32| top + (EQ_MAX_MB - mb) as f32 / (2 * EQ_MAX_MB) as f32 * (bottom - top);
        for c in 0..EQ_BANDS {
            let x = r.x + w * c as f32;
            let wash = if c == selected {
                0.07
            } else if hot == Some(c) {
                0.04
            } else {
                0.0
            };
            if wash > 0.0 {
                p.scene.fill(Rect::new(x, r.y, w, r.h), 10.0, th.ink(wash));
            }
            let cx = x + w / 2.0;
            p.scene
                .fill(Rect::new(cx - track / 2.0, top, track, bottom - top), 1.5, th.ink(0.14));
            p.scene
                .fill(Rect::new(cx - 6.0, y(0) - 0.5, 12.0, 1.0), 0.0, th.ink(0.25));
            let (y0, y1) = (y(0), y(levels[c]));
            p.scene.fill(
                Rect::new(cx - track / 2.0, y0.min(y1), track, (y1 - y0).abs()),
                1.5,
                th.accent,
            );
            p.scene.path(
                p.text,
                &Path::circle(cx, y1, 12.0),
                PathStyle::Fill,
                Color::hex(0x08090B).mul_alpha(0.9),
            );
            p.scene
                .path(p.text, &Path::circle(cx, y1, 8.0), PathStyle::Fill, th.accent);

            let centred = |p: &mut engine::Painter, t: &str, st: &TextStyle, ty: f32| {
                let (tw, _) = p.text.measure(t, st);
                p.scene.text(p.text, t, cx - tw / 2.0, ty, st);
            };
            centred(
                p,
                &db_text(levels[c]),
                &TextStyle::albert(12.0, 400).color(th.ink(0.75)),
                r.y + 8.0,
            );
            let mv = shape_now.moved(c);
            let st = if mv {
                TextStyle::albert(11.0, 700).color(th.accent)
            } else {
                TextStyle::albert(11.0, 400).color(th.ink(if c == selected { 1.0 } else { 0.45 }))
            };
            centred(p, &hz_label(shape_now.hz[c]), &st, bottom + 8.0);
            if mv {
                p.scene.path(
                    p.text,
                    &Path::circle(cx, r.y + r.h - 5.0, 2.0),
                    PathStyle::Fill,
                    th.accent,
                );
            }
        }
    });

    let hint = words(
        "Drag a slider, or sweep across them to draw a curve. Click one to fine-tune it below.",
        TextStyle::albert(13.0, 400).color(th.ink(0.45)),
    )
    .grow(1.0);
    let label = super::text::back_label(s.eq_base.as_deref().filter(|_| base.is_some()));
    let mut back = row()
        .id(back_id)
        .role(Role::Button)
        .label(label.clone())
        .no_shrink()
        .child(action_owned(&label, th.accent));
    back = if go_back {
        back.cursor(Cursor::Pointer)
    } else {
        back.opacity(0.35)
    };

    // the band editor
    let step_btn = |i, glyph: &'static str, on: bool| {
        let e = row()
            .id(i)
            .role(Role::Button)
            .label(if glyph == "‹" { "Previous band" } else { "Next band" })
            .pad(2.0, 12.0, 2.0, 12.0)
            .radius(8.0)
            .focusable()
            .child(words(
                glyph,
                TextStyle::albert(22.0, 400).color(th.ink(if on { 1.0 } else { 0.4 })),
            ));
        if on { e.cursor(Cursor::Pointer) } else { e }
    };
    let hz = shape_now.hz[b];
    let q = shape_now.q[b];
    let (e_hz, e_lvl, e_q) = (sub(me, 10), sub(me, 11), sub(me, 12));
    let hz_text_s = hz_text(hz.round() as i32);
    let (r_hz, hz_new, hz_done) = slide_row(
        ui,
        e_hz,
        "Frequency",
        Some("Which part of the sound this band changes."),
        hz_text_s,
        eq_hz_pos(hz) as f32,
        0.0,
        1.0,
        0.0,
    );
    let (r_lvl, lvl_new, lvl_done) = slide_row(
        ui,
        e_lvl,
        "Level",
        None,
        format!("{} dB", db_text(levels[b])),
        levels[b] as f32 / 100.0,
        -12.0,
        12.0,
        0.5,
    );
    let (r_q, q_new, q_done) = slide_row(
        ui,
        e_q,
        "Width",
        Some("Narrow fixes one spot. Wide shapes a whole range."),
        q_word(q).to_string(),
        eq_q_pos(q) as f32,
        0.0,
        1.0,
        0.0,
    );
    let reshape = |hz: f64, q: f64, cx: &mut AppCx| {
        let mut n = s.clone();
        n.eq_shape = shape_now.with(b, hz, q);
        n.eq_on = true;
        cx.set_sound(n, false);
    };
    if let Some(t) = hz_new {
        reshape(eq_hz_at(t as f64), q, cx);
    }
    if let Some(t) = q_new {
        reshape(hz, eq_q_at(t as f64), cx);
    }
    if let Some(v) = lvl_new {
        shape(cx, &[(b, level_from_slider(v))]);
    }
    if hz_done || lvl_done || q_done {
        done(cx);
    }

    let mut reset = row()
        .id(reset_id)
        .role(Role::Button)
        .label("Reset this band")
        .child(action("Reset this band", false));
    reset = if moved {
        reset.cursor(Cursor::Pointer)
    } else {
        reset.opacity(0.35)
    };
    let one = col()
        .margin(28.0, 0.0, 0.0, 0.0)
        .child(
            row()
                .align_center()
                .child(
                    words(
                        editor_title(b, hz),
                        TextStyle::albert(15.0, 600).color(th.ink(1.0)).lines(1),
                    )
                    .grow(1.0),
                )
                .child(step_btn(prev, "‹", b > 0))
                .child(step_btn(next, "›", b < EQ_BANDS - 1))
                .child(reset.margin(0.0, 0.0, 0.0, 10.0)),
        )
        .child(r_hz)
        .child(r_lvl)
        .child(r_q);

    col()
        .child(row().align_center().margin(0.0, 0.0, 10.0, 0.0).child(hint).child(back))
        .child(canvas.id(gid).cursor(Cursor::Pointer).w_full().h(HEIGHT))
        .child(one)
}

fn action_owned<'a>(t: &str, accent: Color) -> El<'a> {
    words(t.to_string(), TextStyle::albert(14.0, 600).color(accent).lines(1)).no_shrink()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rock() -> [i32; EQ_BANDS] {
        eq_presets().into_iter().find(|(n, _)| *n == "Rock").unwrap().1
    }
    fn flat() -> [i32; EQ_BANDS] {
        [0; EQ_BANDS]
    }
    fn moved_shape() -> BandShape {
        BandShape::DEFAULT.with(2, 140.0, 1.0)
    }

    #[test]
    fn can_go_back_cases() {
        assert!(!can_go_back(&BandShape::DEFAULT, &rock(), Some(&rock())));
        assert!(can_go_back(&BandShape::DEFAULT, &flat(), Some(&rock())));
        assert!(can_go_back(&moved_shape(), &rock(), None));
        assert!(!can_go_back(&BandShape::DEFAULT, &flat(), None));
    }

    #[test]
    fn column_hit() {
        assert_eq!(column_at(5.0, 900.0), 0);
        assert_eq!(column_at(899.0, 900.0), 9);
        assert_eq!(column_at(-3.0, 900.0), 0);
    }

    #[test]
    fn editor_title_words() {
        assert_eq!(editor_title(3, 250.0), "Band 4 of 10 · 250 Hz");
    }

    #[test]
    fn level_slider_snaps() {
        assert_eq!(level_from_slider(-2.13), -200);
        assert_eq!(level_from_slider(13.0), 1200);
    }

    #[test]
    fn back_goes_to_the_preset() {
        let mut s = SoundSettings::read(&audio::fake::MemoryPrefs::default());
        s.eq_base = Some("Rock".into());
        s.eq_preset = None;
        s.eq_shape = moved_shape();
        let n = back_set(&s);
        assert_eq!(n.eq_levels_mb, rock());
        assert_eq!(n.eq_preset.as_deref(), Some("Rock"));
        assert!(n.eq_shape.is_default());
    }
}
