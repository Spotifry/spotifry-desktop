//! The Graph tab: the curve you shape, and the music moving under it.

use super::text::{db_text, hz_label, mb_at};
use super::{done, shape};
use crate::AppCx;
use audio::dsp::spectrum::{BANDS, band_center_hz};
use audio::eq::{EQ_MAX_MB, EqDesign};
use engine::{Cursor, El, Path, PathStyle, Rect, TextStyle, Ui, col, id, paint, text as words};

const FLOOR: f32 = -75.0;
const MIN_HZ: f64 = 20.0;
const MAX_HZ: f64 = 20_000.0;
const HEIGHT: f32 = 270.0;
const GRID: [(i32, &str); 5] = [(1200, "+12"), (600, "+6"), (0, "0"), (-600, "−6"), (-1200, "−12")];

/// What the music looks like on screen: each band follows the sound up quickly and down slowly.
pub struct LiveSpectrum {
    pub shown: Vec<f32>,
}

impl LiveSpectrum {
    pub fn new(n: usize) -> Self {
        Self { shown: vec![FLOOR; n] }
    }

    /// `raw` is the latest picture, or None when nothing plays.
    pub fn step(&mut self, raw: Option<&[f32]>) {
        for (i, shown) in self.shown.iter_mut().enumerate() {
            let to = match raw {
                Some(r) if !r.is_empty() => {
                    let at = |j: usize| r[j.min(r.len() - 1)].max(FLOOR);
                    (at(i.saturating_sub(1)) + 2.0 * at(i) + at(i + 1)) / 4.0
                }
                _ => FLOOR,
            };
            let k = if to > *shown { 0.3 } else { 0.12 };
            *shown += (to - *shown) * k;
        }
    }
}

impl Default for LiveSpectrum {
    fn default() -> Self {
        Self::new(BANDS)
    }
}

/// A gentle lift for the highs, as in a spectrum that falls off with pitch: +3 dB per octave above 1 kHz.
pub fn tilt_db(hz: f64) -> f64 {
    3.0 * (hz / 1000.0).log2()
}

/// Where frequencies and levels sit inside the drawing. Top is +12 dB.
#[derive(Clone, Copy)]
struct Plot {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl Plot {
    fn new(r: Rect) -> Self {
        Self {
            left: r.x + 52.0,
            top: r.y + 16.0,
            right: r.x + r.w - 20.0,
            bottom: r.y + r.h - 30.0,
        }
    }

    fn x(&self, hz: f64) -> f32 {
        self.left + ((hz / MIN_HZ).log10() / (MAX_HZ / MIN_HZ).log10()) as f32 * (self.right - self.left)
    }

    fn y(&self, mb: f32) -> f32 {
        self.top + (EQ_MAX_MB as f32 - mb) / (2 * EQ_MAX_MB) as f32 * (self.bottom - self.top)
    }

    fn nearest(&self, x: f32, hz: &[f64]) -> usize {
        (0..hz.len())
            .min_by(|&a, &b| (self.x(hz[a]) - x).abs().total_cmp(&(self.x(hz[b]) - x).abs()))
            .unwrap_or(0)
    }
}

#[derive(Default)]
struct Held {
    live: LiveSpectrum,
    drag: Option<usize>,
}

pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
    let gid = id("equalizer.graph");
    let s = cx.sound().clone();
    let hz = s.eq_shape.hz;

    cx.player.spectrum.set_listening(true);
    let raw = cx.player.spectrum.next(ui.dt() * 1000.0);
    let (clicked, pressed) = (ui.clicked(gid), ui.pressed(gid));
    let pointer = ui.pointer().zip(ui.rect(gid));
    let held = ui.memory::<Held>(gid);
    held.live.step(raw.as_ref().map(|a| &a[..]));
    let shown = held.live.shown.clone();
    let mut drag = held.drag;
    if let Some(((px, py), r)) = pointer {
        let p = Plot::new(r);
        if pressed {
            let b = drag.unwrap_or_else(|| p.nearest(px, &hz));
            drag = Some(b);
            shape(cx, &[(b, mb_at(py as f64, p.top as f64, p.bottom as f64))]);
        } else if drag.take().is_some() {
            done(cx);
        } else if clicked {
            shape(
                cx,
                &[(p.nearest(px, &hz), mb_at(py as f64, p.top as f64, p.bottom as f64))],
            );
            done(cx);
        }
    } else if drag.take().is_some() {
        done(cx);
    }
    ui.memory::<Held>(gid).drag = drag;
    ui.keep_moving();

    let levels = s.eq_levels_mb;
    let on = s.eq_on;
    let design = EqDesign::new(&levels, 48_000, &s.eq_shape);
    let hint = words(
        "Drag a point up for more of that sound, down for less.",
        TextStyle::albert(13.0, 400).color(ui.theme().ink(0.45)),
    )
    .margin(10.0, 0.0, 0.0, 52.0);

    let canvas = paint(move |p, r| {
        let th = *p.theme;
        let (accent, plot) = (th.accent, Plot::new(r));
        let label = TextStyle::albert(11.0, 400).color(th.ink(0.35));
        let stroke = |width| PathStyle::Stroke {
            width,
            dash: None,
            round: true,
        };
        for (mb, t) in GRID {
            let y = plot.y(mb as f32);
            p.scene.fill(
                Rect::new(plot.left, y - 0.5, plot.right - plot.left, 1.0),
                0.0,
                th.ink(if mb == 0 { 0.16 } else { 0.06 }),
            );
            let (w, h) = p.text.measure(t, &label);
            p.scene.text(p.text, t, plot.left - 8.0 - w, y - h / 2.0, &label);
        }
        for &f in &hz {
            let t = hz_label(f);
            let (w, _) = p.text.measure(&t, &label);
            p.scene.text(p.text, &t, plot.x(f) - w / 2.0, plot.bottom + 8.0, &label);
        }

        // the music: shaped by the curve and turned down by its preamp, only while the equalizer is on
        let pre = 20.0 * design.preamp.log10() as f32;
        let pts: Vec<(f32, f32)> = (0..BANDS)
            .map(|i| {
                let c = band_center_hz(i) as f64;
                let shaped = if on { design.response_db(c) as f32 + pre } else { 0.0 };
                let v = ((shown[i] + tilt_db(c) as f32 + shaped - FLOOR) / 75.0).clamp(0.0, 1.0);
                (plot.x(c), plot.bottom - v * (plot.bottom - plot.top) * 0.7)
            })
            .collect();
        let mut hill = Path::new();
        hill.move_to(plot.left, pts[0].1);
        hill.line_to(pts[0].0, pts[0].1);
        let mut at = pts[0];
        for w in pts.windows(2) {
            let end = ((w[0].0 + w[1].0) / 2.0, (w[0].1 + w[1].1) / 2.0);
            let q = |a: f32, c: f32, e: f32| (a + 2.0 / 3.0 * (c - a), e + 2.0 / 3.0 * (c - e));
            let (x1, x2) = q(at.0, w[0].0, end.0);
            let (y1, y2) = q(at.1, w[0].1, end.1);
            hill.cubic_to(x1, y1, x2, y2, end.0, end.1);
            at = end;
        }
        let last = pts[BANDS - 1];
        hill.line_to(last.0, last.1);
        hill.line_to(plot.right, last.1);
        let line = hill.clone();
        hill.line_to(plot.right, plot.bottom);
        hill.line_to(plot.left, plot.bottom);
        hill.close();
        // shortcut: paths take one flat colour, so the hill is not a top-to-bottom fade; use a gradient mask if wanted
        p.scene.path(p.text, &hill, PathStyle::Fill, th.ink(0.08));
        p.scene.path(p.text, &line, stroke(1.0), th.ink(0.18));

        // the curve you shaped
        let zero = plot.y(0.0);
        let curve: Vec<(f32, f32)> = (0..160)
            .map(|i| {
                let f = MIN_HZ * (MAX_HZ / MIN_HZ).powf(i as f64 / 159.0);
                (
                    plot.x(f),
                    plot.y((design.response_db(f) * 100.0).clamp(-1200.0, 1200.0) as f32),
                )
            })
            .collect();
        let mut fill = Path::new();
        fill.move_to(curve[0].0, zero);
        let mut stroked = Path::new();
        stroked.move_to(curve[0].0, curve[0].1);
        for &(x, y) in &curve {
            fill.line_to(x, y);
            stroked.line_to(x, y);
        }
        fill.line_to(curve[159].0, zero);
        fill.close();
        p.scene.path(p.text, &fill, PathStyle::Fill, accent.mul_alpha(0.10));
        p.scene.path(p.text, &stroked, stroke(2.5), accent);

        for (b, &f) in hz.iter().enumerate() {
            let (x, y) = (plot.x(f), plot.y(levels[b] as f32));
            let halo = if drag == Some(b) { 13.0 } else { 10.0 };
            p.scene.path(
                p.text,
                &Path::circle(x, y, halo),
                PathStyle::Fill,
                accent.mul_alpha(0.25),
            );
            p.scene.path(p.text, &Path::circle(x, y, 3.5), PathStyle::Fill, accent);
            if drag == Some(b) {
                let t = format!("{} dB", db_text(levels[b]));
                let bold = TextStyle::albert(13.0, 700).color(th.ink(1.0));
                let (w, h) = p.text.measure(&t, &bold);
                let tx = (x - w / 2.0).clamp(plot.left, (plot.right - w).max(plot.left));
                let ty = (y - 16.0 - h).clamp(plot.top, plot.bottom - h);
                p.scene.text(p.text, &t, tx, ty, &bold);
            }
        }
    });

    col()
        .child(canvas.id(gid).cursor(Cursor::Pointer).w_full().h(HEIGHT))
        .child(hint)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rises_fast_falls_slow() {
        let mut s = LiveSpectrum::new(3);
        s.shown = vec![-75.0; 3];
        s.step(Some(&[-15.0, -15.0, -15.0]));
        assert!((s.shown[1] - (-57.0)).abs() < 0.01);
        s.shown = vec![-15.0; 3];
        s.step(None);
        assert!((s.shown[1] - (-22.2)).abs() < 0.01);
    }

    #[test]
    fn neighbours_soften() {
        let mut s = LiveSpectrum::new(3);
        s.shown = vec![0.0; 3];
        s.step(Some(&[0.0, -40.0, 0.0]));
        assert!((s.shown[1] + 2.4).abs() < 0.01);
    }

    #[test]
    fn tilt() {
        assert!(tilt_db(1000.0).abs() < 1e-6);
        assert!((tilt_db(2000.0) - 3.0).abs() < 1e-4);
    }

    #[test]
    fn nearest_band() {
        let p = Plot::new(Rect::new(0.0, 0.0, 800.0, 270.0));
        let hz = audio::eq::EQ_CENTERS_HZ;
        for (i, f) in hz.iter().enumerate() {
            assert_eq!(p.nearest(p.x(*f), &hz), i);
        }
    }
}
