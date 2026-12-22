//! The Tuning tab: balance, width, gain, the limiter, two filters and night mode. Works with the equalizer off.

use super::text::{balance_text, filter_text, high_pass_from, low_pass_from, low_pass_pos, tune_db, width_text};
use crate::AppCx;
use crate::pages::kit::{action, section, seg_row, toggle_row};
use audio::FineTuneSetting;
use engine::widgets::{SliderLook, slider};
use engine::{Cursor, El, Rect, Role, TextStyle, Ui, col, div, id, paint, row, sub, text as words};

#[derive(Clone, Copy)]
pub enum Fill {
    Centre,
    Left,
    Right,
}

/// The coloured part of a track as (from, to) fractions: `at` is the handle, `mid` the resting place.
pub fn fill_span(fill: Fill, at: f32, mid: f32) -> (f32, f32) {
    match fill {
        Fill::Centre => (at.min(mid), at.max(mid)),
        Fill::Left => (0.0, at),
        Fill::Right => (at, 1.0),
    }
}

pub fn reset_tune(cx: &mut AppCx) {
    let mut s = cx.sound().clone();
    s.tune = FineTuneSetting::neutral();
    cx.set_sound(s, true);
}

struct Slide {
    title: &'static str,
    hint: Option<&'static str>,
    value: String,
    changed: bool,
    v: f32,
    range: (f32, f32),
    step: f32,
    rest: f32,
    fill: Fill,
}

/// A row with a track whose colour starts where `fill` says; the new value while dragging and whether it ended.
fn tune_row<'a>(ui: &mut Ui, rid: engine::Id, c: Slide) -> (El<'a>, Option<f32>, bool) {
    let th = *ui.theme();
    let narrow = ui.rect(rid).is_some_and(|r| r.w < 600.0);
    // the engine slider only takes input here; its own fill and knob are hidden and drawn below
    let look = SliderLook {
        width: None,
        track: 4.0,
        fill: engine::Color::TRANSPARENT,
        knob: 14.0,
        knob_on_hover: false,
    };
    let (min, max) = c.range;
    let (input, new, released) = slider(ui, sub(rid, 1), c.v, min, max, c.step, look);
    let span = max - min;
    let shown = new.unwrap_or(c.v);
    let (from, to) = fill_span(c.fill, (shown - min) / span, (c.rest - min) / span);
    let (accent, knob) = (th.accent, if c.changed { th.accent } else { th.ink(0.6) });
    let drawn = paint(move |p, r| {
        let y = r.y + r.h / 2.0;
        p.scene.fill(
            Rect::new(r.x + r.w * from, y - 2.0, r.w * (to - from), 4.0),
            2.0,
            accent,
        );
        p.scene.fill(
            Rect::new(r.x + r.w * (shown - min) / span - 2.0, y - 9.0, 4.0, 18.0),
            2.0,
            knob,
        );
    });
    let stack = div().child(input).child(
        drawn
            .absolute()
            .left(0.0)
            .right(0.0)
            .top(0.0)
            .bottom(0.0)
            .passive(sub(rid, 2)),
    );
    let stack = if narrow {
        stack.grow(1.0)
    } else {
        stack.w(290.0).no_shrink()
    };
    let ink = if c.changed { th.accent } else { th.ink(0.7) };
    let val = words(
        c.value,
        TextStyle::albert(13.0, if c.changed { 700 } else { 600 })
            .color(ink)
            .tabular(),
    )
    .w(80.0)
    .no_shrink()
    .align_end();
    let mut label = col()
        .grow(1.0)
        .min_w(0.0)
        .child(words(c.title, TextStyle::albert(15.0, 600).color(th.ink(1.0))));
    if let Some(h) = c.hint {
        label =
            label.child(words(h, TextStyle::albert(13.0, 400).color(th.ink(0.52)).lines(3)).margin(3.0, 0.0, 0.0, 0.0));
    }
    let el = row()
        .passive(rid)
        .w_full()
        .align_center()
        .gap(24.0)
        .min_h(64.0)
        .pad(15.0, 0.0, 15.0, 0.0);
    (el.child(label).child(stack).child(val), new, released)
}

/// One slider: apply `set` to a copy of the tuning, saved when the drag ends.
fn slide<'a>(
    cx: &mut AppCx,
    ui: &mut Ui,
    me: engine::Id,
    n: u64,
    c: Slide,
    set: &dyn Fn(&mut FineTuneSetting, f32),
) -> El<'a> {
    let (el, new, done) = tune_row(ui, sub(me, n), c);
    if new.is_some() || done {
        let mut s = cx.sound().clone();
        if let Some(v) = new {
            set(&mut s.tune, v);
        }
        cx.set_sound(s, done);
    }
    el
}

pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
    let th = *ui.theme();
    let me = id("equalizer.tuning");
    let s = cx.sound().clone();
    let t = s.tune;
    let neutral = t == FineTuneSetting::neutral();

    let reset_id = sub(me, 1);
    if !neutral && ui.clicked(reset_id) {
        reset_tune(cx);
    }
    let mut reset = row()
        .id(reset_id)
        .role(Role::Button)
        .label("Reset")
        .child(action("Reset", false));
    reset = if neutral {
        reset.opacity(0.35)
    } else {
        reset.cursor(Cursor::Pointer)
    };
    let top = row()
        .align_center()
        .child(
            words(
                "Works with the equalizer off too. Reset goes back to how the music was recorded.",
                TextStyle::albert(13.0, 400).color(th.ink(0.45)),
            )
            .grow(1.0),
        )
        .child(reset);

    let stereo = vec![
        slide(
            cx,
            ui,
            me,
            10,
            Slide {
                title: "Balance",
                hint: None,
                value: balance_text(t.balance),
                changed: t.balance != 0,
                v: t.balance as f32,
                range: (-100.0, 100.0),
                step: 1.0,
                rest: 0.0,
                fill: Fill::Centre,
            },
            &|t, v| t.balance = v.round() as i32,
        ),
        slide(
            cx,
            ui,
            me,
            11,
            Slide {
                title: "Stereo width",
                hint: None,
                value: width_text(t.width),
                changed: t.width != 100,
                v: t.width as f32,
                range: (0.0, 200.0),
                step: 1.0,
                rest: 100.0,
                fill: Fill::Centre,
            },
            &|t, v| t.width = v.round() as i32,
        ),
    ];
    let gain = slide(
        cx,
        ui,
        me,
        12,
        Slide {
            title: "Gain",
            hint: None,
            value: tune_db(t.gain_db),
            changed: t.gain_db != 0,
            v: t.gain_db as f32,
            range: (-15.0, 15.0),
            step: 1.0,
            rest: 0.0,
            fill: Fill::Centre,
        },
        &|t, v| t.gain_db = v.round() as i32,
    );
    let lim_id = sub(me, 13);
    let (limiter, flip) = toggle_row(
        ui,
        lim_id,
        "Volume limiter",
        Some("Keeps peaks under −1 dB so a boost can't distort."),
        t.limiter,
    );
    if let Some(on) = flip {
        let mut n = cx.sound().clone();
        n.tune.limiter = on;
        cx.set_sound(n, true);
    }
    let filters = vec![
        slide(
            cx,
            ui,
            me,
            14,
            Slide {
                title: "High-pass",
                hint: Some("Removes low rumble."),
                value: filter_text(t.high_pass_hz),
                changed: t.high_pass_hz != 0,
                v: t.high_pass_hz as f32,
                range: (0.0, 500.0),
                step: 1.0,
                rest: 0.0,
                fill: Fill::Left,
            },
            &|t, v| t.high_pass_hz = high_pass_from(v as f64),
        ),
        slide(
            cx,
            ui,
            me,
            15,
            Slide {
                title: "Low-pass",
                hint: Some("Softens harsh highs."),
                value: filter_text(t.low_pass_hz),
                changed: t.low_pass_hz != 0,
                v: low_pass_pos(t.low_pass_hz) as f32,
                range: (1000.0, 20_000.0),
                step: 0.0,
                rest: 20_000.0,
                fill: Fill::Right,
            },
            &|t, v| t.low_pass_hz = low_pass_from(v as f64),
        ),
    ];
    let (night, pick) = seg_row(
        ui,
        sub(me, 16),
        "Strength",
        Some("Evens out loud and quiet parts, so you can play it low."),
        &["Off", "Light", "Strong"],
        Some(t.night.clamp(0, 2) as usize),
    );
    if let Some(i) = pick {
        let mut n = cx.sound().clone();
        n.tune.night = i as i32;
        cx.set_sound(n, true);
    }

    col()
        .child(top)
        .child(section(Some("Stereo"), stereo))
        .child(section(Some("Volume"), vec![gain, limiter]))
        .child(section(Some("Filters"), filters))
        .child(section(Some("Night mode"), vec![night]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;

    #[test]
    fn spans() {
        assert_eq!(fill_span(Fill::Centre, 0.6, 0.5), (0.5, 0.6));
        assert_eq!(fill_span(Fill::Centre, 0.3, 0.5), (0.3, 0.5));
        assert_eq!(fill_span(Fill::Left, 0.3, 0.0), (0.0, 0.3));
        assert_eq!(fill_span(Fill::Right, 0.3, 1.0), (0.3, 1.0));
    }

    #[test]
    fn reset_is_neutral() {
        testkit::with_fake_cx(|cx| {
            let mut s = cx.sound().clone();
            s.tune.gain_db = 3;
            cx.set_sound(s, true);
            reset_tune(cx);
            let t = &cx.sound().tune;
            assert_eq!(
                (
                    t.balance,
                    t.width,
                    t.gain_db,
                    t.limiter,
                    t.high_pass_hz,
                    t.low_pass_hz,
                    t.night
                ),
                (0, 100, 0, false, 0, 0, 0)
            );
        });
    }
}
