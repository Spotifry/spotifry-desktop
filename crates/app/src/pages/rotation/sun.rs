//! The 24 hours of the day as a burning sun: each ray's direction is a time, its length the minutes heard then.

use super::text::sun_label;
use engine::color::{from_hsv, hsv};
use engine::{Color, Cursor, El, Layer, Rect, TextStyle, Ui, paint};
use std::f32::consts::{PI, TAU};
use std::time::Duration;

const RAYS: usize = 288;
const RAYS_SMALL: usize = 72;
const HOLD_MS: f32 = 300.0;
const LIVE_FRAME_MS: u64 = 33;
const INNER: f32 = 0.205;
const REACH: f32 = 0.285;

/// Where the sun is now; the page keeps it so the sun doesn't grow again each time it comes back into view.
#[derive(Clone, Debug, Default)]
pub struct SunMotion {
    pub now: [f32; 24],
    pub scale: f32,
    pub clock: f32,
    /// How much the flames move: eases out when music pauses, so they settle instead of jumping.
    pub wave: f32,
    pub moving: bool,
}

impl SunMotion {
    pub fn step(&mut self, target: &[f32; 24], scale: f32, live: bool, dt_ms: f32) {
        let k = 1.0 - (-dt_ms / HOLD_MS).exp();
        let mut moving = false;
        for (n, t) in self.now.iter_mut().zip(target) {
            let d = t - *n;
            *n += d * k;
            moving |= d.abs() > 0.002;
        }
        let d = scale - self.scale;
        self.scale += d * k;
        moving |= d.abs() > 0.002;
        let w = if live { 1.0 } else { 0.0 } - self.wave;
        self.wave += w * k;
        if w.abs() > 0.01 {
            moving = true;
        } else if !live {
            self.wave = 0.0;
        }
        self.clock += dt_ms / 1000.0;
        self.moving = moving;
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SunOpts {
    pub small: bool,
    pub selected: Option<u8>,
    pub labels: bool,
}

impl Default for SunOpts {
    fn default() -> Self {
        Self {
            small: false,
            selected: None,
            labels: true,
        }
    }
}

fn frac(x: f64) -> f64 {
    x - x.floor()
}

/// A fixed unevenness per ray, the look of fire.
pub fn spread(i: usize) -> f32 {
    frac((i as f64 * 12.9898).sin() * 43758.5453) as f32
}

/// Which hour a click at (x, y) on a sun `w` wide falls on: midnight at the top, going clockwise. None in the middle.
pub fn hour_at(x: f32, y: f32, w: f32) -> Option<u8> {
    let (dx, dy) = (x - w / 2.0, y - w / 2.0);
    if dx.hypot(dy) / w < 0.2 {
        return None;
    }
    let a = (dy.atan2(dx) + PI / 2.0 + TAU) % TAU;
    Some(((a / TAU * 24.0).round() as usize % 24) as u8)
}

/// Between two hours the length eases from one to the other, so an hour with listening shows as one round tongue.
pub fn value_at(now: &[f32; 24], a: f32) -> f32 {
    let h = (a / TAU * 24.0 + 24.0) % 24.0;
    let i = h.floor();
    let s = (1.0 - ((h - i) * PI).cos()) / 2.0;
    let i = i as usize % 24;
    (now[i] * (1.0 - s) + now[(i + 1) % 24] * s).max(0.0)
}

fn shares(hours: &[u64; 24]) -> [f32; 24] {
    let peak = hours.iter().copied().max().unwrap_or(0).max(1) as f32;
    hours.map(|h| h as f32 / peak)
}

fn deeper(c: Color) -> Color {
    let (h, s, v) = hsv(c);
    from_hsv(h - 4.0, (s + 0.18).min(1.0), v * 0.91)
}

fn ray_length(m: &SunMotion, i: usize, rays: usize, moving: bool) -> f32 {
    let a = i as f32 / rays as f32 * TAU;
    let wave = if moving {
        1.0 + m.wave * (0.07 * (m.clock * 1.7 + 9.0 * a).sin() + 0.05 * (m.clock * 2.9 - 17.0 * a).sin())
    } else {
        1.0
    };
    value_at(&m.now, a).powf(0.7) * (0.5 + 0.5 * spread(i * (RAYS / rays))) * wave * m.scale
}

fn sample(stops: &[(f32, Color); 4], t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    for w in stops.windows(2) {
        if t <= w[1].0 {
            return w[0].1.lerp(w[1].1, (t - w[0].0) / (w[1].0 - w[0].0));
        }
    }
    stops[3].1
}

/// A round-capped line, as a run of dots: the scene has no slanted line, see requests.md.
fn line(p: &mut engine::Painter<'_>, from: (f32, f32), to: (f32, f32), width: f32, color: impl Fn(f32) -> Color) {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let len = dx.hypot(dy);
    let n = (len / (width * 0.8).max(0.5)).ceil().max(1.0) as usize;
    for k in 0..=n {
        let t = k as f32 / n as f32;
        let (x, y) = (from.0 + dx * t, from.1 + dy * t);
        p.scene.fill(
            Rect::new(x - width / 2.0, y - width / 2.0, width, width),
            width / 2.0,
            color(t),
        );
    }
}

/// The sun and the tap on it: `Some(Some(h))` on a ray's hour, `Some(None)` in the middle.
pub fn sun<'a>(
    ui: &mut Ui,
    hours: &[u64; 24],
    scale: f32,
    live: bool,
    motion: &'a mut SunMotion,
    opts: SunOpts,
) -> (El<'a>, Option<Option<u8>>) {
    let live = live && !ui.reduce_motion();
    let dt = (ui.dt() * 1000.0).min(50.0);
    motion.step(&shares(hours), scale, live, dt);
    if motion.moving {
        ui.keep_moving();
    } else if live {
        ui.wake_in(Duration::from_millis(LIVE_FRAME_MS));
    }

    let id = engine::id("sun");
    let tap = (!opts.small && ui.clicked(id))
        .then(|| ui.pointer().zip(ui.rect(id)))
        .flatten()
        .map(|((x, y), r)| hour_at(x - r.x, y - r.y, r.w.min(r.h)));

    let th = ui.theme();
    let (hot, ink) = (th.accent, th.ink.mul_alpha(0.62));
    let m = motion.clone();
    let el = paint(move |p, r| {
        let small = opts.small;
        let w = r.w.min(r.h);
        let c = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        let inner = if small { 0.17 } else { INNER };
        let reach = if small { 0.31 } else { REACH };
        let rays = if small { RAYS_SMALL } else { RAYS };
        let (r0, mx) = (w * inner, w * reach);
        let at = |i: usize, rad: f32| {
            let a = i as f32 / rays as f32 * TAU;
            (c.0 + a.sin() * rad, c.1 - a.cos() * rad)
        };

        // the glow: rings out to the outline through every 4th ray end, blurred, never inside the inner disc
        let step = if small { 2 } else { 4 };
        let outline: Vec<f32> = (0..rays)
            .step_by(step)
            .map(|i| (inner + reach * ray_length(&m, i, rays, false) * 0.9) * w)
            .collect();
        let edge = |j: usize| {
            let (k, f) = (j / step, (j % step) as f32 / step as f32);
            outline[k] + (outline[(k + 1) % outline.len()] - outline[k]) * f
        };
        let blur = w * if small { 0.05 } else { 0.08 };
        p.scene
            .push_layer(Layer::new(Rect::new(c.0 - w, c.1 - w, w * 2.0, w * 2.0)).blur(blur));
        let glow = hot.with_alpha(0.62);
        let mut rad = r0;
        while rad < w {
            let reaches: Vec<bool> = (0..rays).map(|j| edge(j) >= rad + 1.0).collect();
            if !reaches.iter().any(|b| *b) {
                break;
            }
            let mut j = 0;
            while j < rays {
                if reaches[j] {
                    let from = j;
                    while j < rays && reaches[j] {
                        j += 1;
                    }
                    p.scene.arc(
                        c,
                        rad + 1.0,
                        2.0,
                        from as f32 / rays as f32,
                        j as f32 / rays as f32,
                        glow,
                    );
                }
                j += 1;
            }
            rad += 2.0;
        }
        p.scene.pop_layer();

        let stops = [
            (0.0, deeper(hot)),
            (0.35, hot),
            (0.72, hot.lerp(Color::rgba(1.0, 1.0, 1.0, 1.0), 0.45)),
            (1.0, hot.lerp(Color::rgba(1.0, 1.0, 1.0, 1.0), 0.85)),
        ];
        let tone = |rad: f32| sample(&stops, rad / (r0 + mx));
        let pick = opts.selected.map(|h| h as f32 / 24.0 * rays as f32);
        let half = rays as f32 / 48.0;
        let live_rays = m.wave > 0.0;

        if !small {
            let a = if opts.selected.is_none() { 0.3 } else { 0.07 };
            for i in (0..rays).step_by(3) {
                let len = (ray_length(&m, i, rays, live_rays) * mx * 0.72).max(0.5);
                line(p, at(i, r0 + 1.0), at(i, r0 + 1.0 + len), w * 0.016, |t| {
                    tone(r0 + len * t).mul_alpha(a)
                });
            }
        }
        for i in 0..rays {
            let dim = match pick {
                Some(pk) => {
                    let d = (i as f32 - pk).abs();
                    if d.min(rays as f32 - d) <= half { 1.0 } else { 0.18 }
                }
                None => 1.0,
            };
            let alpha = dim * (0.55 + 0.45 * spread(i * (RAYS / rays)));
            let len = (ray_length(&m, i, rays, live_rays) * mx).max(w * 0.0033);
            let width = w * if small { 0.012 } else { 0.0058 };
            line(p, at(i, r0 + 1.0), at(i, r0 + 1.0 + len), width, |t| {
                tone(r0 + len * t).mul_alpha(alpha)
            });
        }

        if !small && opts.labels {
            let style = TextStyle::albert(11.0, 400).color(ink);
            let rl = r0 - 12.0;
            for (h, dx, dy) in [(0, 0.0, -rl), (6, rl, 0.0), (12, 0.0, rl), (18, -rl, 0.0)] {
                let s = sun_label(h);
                let (tw, th) = p.text.measure(&s, &style);
                p.scene
                    .text(p.text, &s, c.0 + dx - tw / 2.0, c.1 + dy - th / 2.0, &style);
            }
        }
    })
    .aspect(1.0)
    .cursor(Cursor::Pointer);
    (if opts.small { el } else { el.id(id) }, tap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hour_hits() {
        let w = 360.0;
        assert_eq!(hour_at(180.0, 10.0, w), Some(0));
        assert_eq!(hour_at(350.0, 180.0, w), Some(6));
        assert_eq!(hour_at(180.0, 350.0, w), Some(12));
        assert_eq!(hour_at(10.0, 180.0, w), Some(18));
        assert_eq!(hour_at(180.0, 180.0, w), None);
        assert_eq!(hour_at(180.0 + 60.0, 180.0, w), None);
    }

    #[test]
    fn values_ease_between_hours() {
        let mut n = [0.0; 24];
        n[0] = 1.0;
        let tau = std::f32::consts::TAU;
        assert!((value_at(&n, 0.0) - 1.0).abs() < 1e-5);
        assert!((value_at(&n, tau / 48.0) - 0.5).abs() < 1e-5);
        assert!(value_at(&n, tau / 24.0).abs() < 1e-5);
    }

    #[test]
    fn spread_is_fixed() {
        assert!((spread(1) - frac((12.9898f64).sin() * 43758.5453) as f32).abs() < 1e-6);
        assert!((0..288).all(|i| (0.0..1.0).contains(&spread(i))));
    }

    #[test]
    fn settles() {
        let mut m = SunMotion::default();
        let target = [1.0; 24];
        for _ in 0..200 {
            m.step(&target, 1.0, false, 16.0);
        }
        assert!((m.now[5] - 1.0).abs() < 0.01 && !m.moving);
    }
}
