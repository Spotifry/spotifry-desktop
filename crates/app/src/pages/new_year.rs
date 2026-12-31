//! New Year 2027: a greeting and fireworks on Home and a thank-you after the update, drawn like the phone's
//! (`ui/newyear` there). It ends by itself after `LAST_DAY`; this file and its few callers can go then.

use crate::{AppCx, Overlay};
use engine::widgets::{Tone, button};
use engine::{
    Anchor, Color, El, Glow, Key, Painter, Rect, Role, Scene, Shadow, TextStyle, Ui, col, id, paint, row, text,
};
use jiff::civil::{Date, date};
use std::sync::atomic::{AtomicBool, Ordering};

const FIRST_DAY: Date = date(2026, 12, 31);
const LAST_DAY: Date = date(2027, 1, 7);

const GOLD: Color = Color::hex(0xFFC24D);
const HOT: Color = Color::hex(0xFFF4DC);
const ROSE: Color = Color::hex(0xFF6F7D);
const EMBER: Color = Color::hex(0xFF8A3D);

pub fn is_new_year(day: Date) -> bool {
    (FIRST_DAY..=LAST_DAY).contains(&day)
}

/// Home's greeting on these days, `None` on every other.
pub fn greeting(day: Date, name: &str) -> Option<String> {
    let word = match day {
        d if !is_new_year(d) => return None,
        FIRST_DAY => return Some("Goodbye, 2026.".into()),
        _ => "Happy New Year",
    };
    Some(match name.trim() {
        "" => format!("{word}."),
        n => format!("{word}, {n}"),
    })
}

/// The same numbers for the same seed on every computer, and the phone's.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> f32 {
        self.0 = self.0 * 16807 % 2_147_483_647;
        self.0 as f32 / 2_147_483_647.0
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Burst {
    Round,
    /// A small ball inside the big one.
    Double,
    /// Hangs longer and falls in long tails.
    Willow,
}

impl Burst {
    /// Sparks, seconds they live, how fast air slows them, how fast they fall, seconds their tail covers.
    fn numbers(self) -> (usize, f32, f32, f32, f32) {
        match self {
            Burst::Round => (60, 1.25, 3.4, 46.0, 0.17),
            Burst::Double => (72, 1.25, 3.4, 46.0, 0.17),
            Burst::Willow => (46, 1.9, 2.3, 62.0, 0.34),
        }
    }
}

struct Spark {
    dir: (f32, f32),
    life: f32,
    width: f32,
    phase: f32,
    color: Color,
}

/// One rocket: launched at `at` ms, bursting at `x`, `y` with sparks that reach `r`.
struct Shell {
    x: f32,
    y: f32,
    r: f32,
    at: f32,
    kind: Burst,
    color: Color,
    sway: f32,
    sparks: Vec<Spark>,
}

const RISE: f32 = 0.62;

fn dot(s: &mut Scene, x: f32, y: f32, r: f32, c: Color) {
    s.fill(Rect::new(x - r, y - r, r * 2.0, r * 2.0), r, c);
}

/// A pool of light fading from its middle; the engine's soft shapes stand in for a radial gradient.
fn pool(s: &mut Scene, x: f32, y: f32, r: f32, c: Color, a: f32) {
    for (k, part) in [(1.0, 0.2), (0.7, 0.3), (0.42, 0.5)] {
        let r = r * k;
        let core = r * 0.1;
        s.soft(
            Rect::new(x - core, y - core, core * 2.0, core * 2.0),
            core,
            r - core,
            c.with_alpha(a * part),
        );
    }
}

impl Shell {
    fn new(x: f32, y: f32, r: f32, at: f32, kind: Burst, color: Color, seed: u64) -> Self {
        let mut d = Dice(seed);
        let (count, life, ..) = kind.numbers();
        let sparks = (0..count)
            .map(|i| {
                let inner = kind == Burst::Double && i % 3 == 0;
                let a = d.next() * std::f32::consts::TAU;
                // a ball seen from the side, so its middle fills too
                let z = d.next() * 2.0 - 1.0;
                let v = if inner { 0.45 } else { 1.0 } * (0.86 + 0.2 * d.next()) * (0.35 + 0.65 * (1.0 - z * z).sqrt());
                Spark {
                    dir: (a.cos() * v, a.sin() * v),
                    life: life * (0.75 + 0.4 * d.next()),
                    width: 0.8 + d.next() * 0.9,
                    phase: d.next() * 6.3,
                    color: if inner || d.next() < 0.18 { HOT } else { color },
                }
            })
            .collect();
        let sway = (d.next() - 0.5) * 26.0;
        Self {
            x,
            y,
            r,
            at,
            kind,
            color,
            sway,
            sparks,
        }
    }

    /// Seconds since the burst; below 0 while the rocket climbs.
    fn age(&self, ms: f32) -> f32 {
        (ms - self.at) / 1000.0 - RISE
    }

    /// How strongly the burst lights what is around it.
    fn glow(&self, ms: f32) -> f32 {
        match self.age(ms) {
            t if t < 0.0 => 0.0,
            t if t < 0.06 => t / 0.06,
            t => (-(t - 0.06) * 2.6).exp(),
        }
    }

    fn draw(&self, s: &mut Scene, ms: f32, floor: f32) {
        let t = self.age(ms);
        if t < -RISE {
            return;
        }
        if t < 0.0 {
            return self.rocket(s, t + RISE, floor);
        }
        if t < 0.28 {
            let f = 1.0 - t / 0.28;
            pool(s, self.x, self.y, self.r * 0.8, Color::hex(0xFFF0CD), 0.75 * f * f);
        }
        let (_, _, drag, fall, tail) = self.kind.numbers();
        // air slows a spark quickly, then it falls
        let place = |p: &Spark, t: f32| {
            let e = 1.0 - (-drag * t).exp();
            (
                self.x + p.dir.0 * self.r * e,
                self.y + p.dir.1 * self.r * e + fall * (t - e / drag),
            )
        };
        for p in &self.sparks {
            let u = t / p.life;
            if u >= 1.0 {
                continue;
            }
            let mut a = (1.0 - u).powf(1.25);
            if u > 0.5 {
                a *= 0.55 + 0.45 * (t * 42.0 + p.phase).sin(); // flickers as it dies
            }
            if a <= 0.02 {
                continue;
            }
            let head = place(p, t);
            let end = place(p, (t - tail).max(0.0));
            // dots close enough to read as one line: the engine draws no slanted lines
            let steps = ((head.0 - end.0).hypot(head.1 - end.1) / 1.3).ceil().clamp(1.0, 40.0) as usize;
            for j in (0..=steps).rev() {
                let k = j as f32 / steps as f32;
                let (x, y) = place(p, (t - tail * k).max(0.0));
                dot(
                    s,
                    x,
                    y,
                    p.width * (0.75 - 0.45 * k),
                    p.color.with_alpha(a * (1.0 - k) * 0.8),
                );
            }
            dot(s, head.0, head.1, p.width * 0.75, HOT.with_alpha(a * (1.0 - u * 0.6)));
        }
    }

    fn rocket(&self, s: &mut Scene, t: f32, floor: f32) {
        for j in (0..90).rev() {
            let (j, q) = (j as f32 / 3.0, t - j as f32 * 0.0027);
            if q < 0.0 {
                continue;
            }
            let k = 1.0 - (1.0 - q / RISE).powf(2.2);
            let x = self.x + self.sway * (1.0 - k) + (q * 60.0 + j).sin() * 0.7;
            let c = if j < 2.0 { HOT } else { GOLD };
            let a = (1.0 - j / 30.0) * (1.0 - 0.5 * t / RISE) * 0.6;
            dot(
                s,
                x,
                floor + (self.y - floor) * k,
                1.7 * (1.0 - j / 34.0),
                c.with_alpha(a),
            );
        }
    }
}

/// Blurs the brightest parts back over the picture, so sparks shine.
fn shine(el: El<'_>) -> El<'_> {
    el.glow(Glow::bloom(7.0, 0.45).strength(1.4))
}

const HOME_H: f32 = 520.0;
const HOME_MS: f32 = 6600.0;
/// Home's fireworks go off once each time the app starts, however often Home is opened.
static HOME_PLAYED: AtomicBool = AtomicBool::new(false);

/// Home's part: the thank-you once after the update, then fireworks behind the top of the page.
#[derive(Default)]
pub struct HomeParty {
    shells: Vec<Shell>,
    since: Option<f32>,
}

impl HomeParty {
    /// The fireworks while they play, to go under everything else on the page.
    pub fn view<'a>(&'a mut self, ui: &mut Ui, cx: &mut AppCx, day: Date) -> Option<El<'a>> {
        if let Some(since) = self.since {
            let ms = (ui.time() - since) * 1000.0;
            if ms >= HOME_MS {
                self.since = None;
                return None;
            }
            ui.keep_moving();
            let shells = &self.shells;
            let el = paint(move |p: &mut Painter<'_>, r: Rect| home_show(p.scene, r, shells, ms));
            // out to the page area's edges, past its padding
            return Some(shine(el.absolute().top(-96.0).left(-56.0).right(-72.0).h(HOME_H)));
        }
        if !is_new_year(day) || cx.overlays.is_open() {
            return None;
        }
        if !cx.settings.new_year_shown() {
            cx.settings.set_new_year_shown(true);
            cx.overlays.open(Box::new(NewYearDialog::default()));
        } else if !cx.reduce_motion() && !HOME_PLAYED.swap(true, Ordering::Relaxed) {
            self.shells = home_shells(ui.theme().accent);
            self.since = Some(ui.time());
            ui.keep_moving();
        }
        None
    }
}

/// `x` is a share of the page's width, so a wide window spreads them out.
fn home_shells(accent: Color) -> Vec<Shell> {
    vec![
        Shell::new(0.80, 150.0, 130.0, 150.0, Burst::Round, accent, 11),
        Shell::new(0.38, 130.0, 96.0, 800.0, Burst::Round, GOLD, 23),
        Shell::new(0.60, 120.0, 112.0, 1450.0, Burst::Double, ROSE, 37),
        Shell::new(0.88, 180.0, 160.0, 2300.0, Burst::Willow, GOLD, 51),
        Shell::new(0.48, 150.0, 120.0, 3000.0, Burst::Round, accent, 53),
        Shell::new(0.70, 130.0, 140.0, 3700.0, Burst::Double, GOLD, 67),
    ]
}

fn home_show(s: &mut Scene, r: Rect, shells: &[Shell], ms: f32) {
    s.push_clip(r, 0.0);
    for shell in shells {
        s.push_transform(1.0, (0.0, 0.0), (r.x + shell.x * r.w, r.y));
        shell.draw(s, ms, HOME_H);
        s.pop_transform();
    }
    s.pop_clip();
}

const W: f32 = 340.0;
const H: f32 = 230.0;
const CARD_W: f32 = 440.0;
const POPUP_MS: f32 = 7200.0;
/// The moment shown under reduced motion: the willow hangs open.
const POPUP_STILL: f32 = 3100.0;

struct Building {
    x: f32,
    w: f32,
    h: f32,
}

/// Five buildings shaped like the logo's five bars, tallest first unless `flip`.
fn block(x: f32, w: f32, gap: f32, tall: f32, flip: bool) -> impl Iterator<Item = Building> {
    let bars = [1.0, 0.77, 0.54, 0.31, 0.15];
    (0..5).map(move |i| Building {
        x: x + i as f32 * (w + gap),
        w,
        h: tall * (0.3 + 0.7 * bars[if flip { 4 - i } else { i }]),
    })
}

/// Fireworks over a city at night, in a 340 by 230 picture.
struct Night {
    shells: Vec<Shell>,
    /// x, y, size, alpha.
    stars: Vec<[f32; 4]>,
    far: Vec<Building>,
    near: Vec<Building>,
    /// x, y, alpha.
    windows: Vec<[f32; 3]>,
}

impl Night {
    fn new() -> Self {
        let mut d = Dice(97);
        let stars = (0..34)
            .map(|_| {
                [
                    d.next() * W,
                    d.next() * 150.0,
                    0.4 + d.next() * 0.7,
                    0.18 + d.next() * 0.4,
                ]
            })
            .collect();
        let near: Vec<Building> = block(-6.0, 15.0, 4.0, 58.0, false)
            .chain(block(92.0, 15.0, 4.0, 48.0, true))
            .chain(block(189.0, 15.0, 4.0, 62.0, false))
            .chain(block(286.0, 15.0, 4.0, 46.0, true))
            .collect();
        let mut d = Dice(211);
        let mut windows = vec![];
        for b in &near {
            let mut y = H - b.h + 12.0;
            while y < H - 6.0 {
                for x in [b.x + 4.0, b.x + b.w - 6.5] {
                    if d.next() < 0.26 {
                        windows.push([x, y, 0.35 + d.next() * 0.5]);
                    }
                }
                y += 9.0;
            }
        }
        Self {
            shells: vec![
                Shell::new(92.0, 92.0, 72.0, 200.0, Burst::Round, EMBER, 5),
                Shell::new(246.0, 76.0, 82.0, 900.0, Burst::Double, ROSE, 17),
                Shell::new(168.0, 76.0, 92.0, 1800.0, Burst::Willow, GOLD, 29),
                Shell::new(70.0, 70.0, 56.0, 2900.0, Burst::Round, HOT, 41),
                Shell::new(270.0, 96.0, 66.0, 3300.0, Burst::Round, EMBER, 53),
                Shell::new(170.0, 78.0, 88.0, 4100.0, Burst::Double, GOLD, 67),
            ],
            stars,
            far: block(-14.0, 19.0, 5.0, 72.0, true)
                .chain(block(108.0, 19.0, 5.0, 84.0, false))
                .chain(block(228.0, 19.0, 5.0, 78.0, true))
                .collect(),
            near,
            windows,
        }
    }

    fn draw(&self, s: &mut Scene, ms: f32) {
        let sky = [
            (0.0, Color::hex(0x090A14)),
            (0.6, Color::hex(0x17152C)),
            (1.0, Color::hex(0x3A2338)),
        ];
        s.gradient(Rect::new(0.0, 0.0, W, H), [0.0; 4], 180.0, &sky);
        for &[x, y, r, a] in &self.stars {
            dot(s, x, y, r, Color::WHITE.with_alpha(a));
        }
        for b in &self.shells {
            let (t, k) = (b.age(ms), b.glow(ms));
            if k > 0.01 {
                pool(s, b.x, b.y, b.r * 2.3, b.color, 0.42 * k);
            }
            // smoke, drifting off after the burst
            if t > 0.3 && t < 4.5 {
                let a = ((t - 0.3) / 0.8).min(1.0) * (1.0 - (t - 0.3) / 4.2);
                for i in 0..4 {
                    let up = if i % 2 == 0 { -7.0 } else { 9.0 };
                    let x = b.x + (i as f32 - 1.5) * b.r * 0.42 + t * 7.0;
                    pool(s, x, b.y + up - t * 2.0, b.r * 0.55, Color::hex(0x8C86A8), 0.12 * a);
                }
            }
        }
        for b in &self.shells {
            b.draw(s, ms, H - 20.0);
        }
        self.city(s, &self.far, Color::hex(0x1C182F), 0.5, ms);
        self.city(s, &self.near, Color::hex(0x0C0B17), 0.32, ms);
        for &[x, y, a] in &self.windows {
            s.fill(Rect::new(x, y, 2.5, 3.5), 0.0, Color::hex(0xFFC879).with_alpha(a));
        }
    }

    /// Each burst lights the buildings near it.
    fn city(&self, s: &mut Scene, city: &[Building], base: Color, catches: f32, ms: f32) {
        for b in city {
            let (x, y) = (b.x + b.w / 2.0, H - b.h / 2.0);
            let color = self.shells.iter().fold(base, |c, f| {
                let near = 1.0 - ((x - f.x).hypot(y - f.y) / (f.r * 2.4)).min(1.0);
                c.lerp(f.color, catches * near * f.glow(ms))
            });
            let r = b.w / 2.0;
            s.fill_corners(Rect::new(b.x, H - b.h, b.w, b.h), [r, r, 0.0, 0.0], color);
        }
    }
}

/// Thanks for listening, once after the update.
#[derive(Default)]
pub struct NewYearDialog {
    since: Option<f32>,
}

impl Overlay for NewYearDialog {
    fn view(&mut self, ui: &mut Ui, cx: &mut AppCx) -> Option<engine::Overlay> {
        let (card, ok) = (id("app.new_year"), id("app.new_year.ok"));
        if ui.clicked(ok) || ui.dismissed(card) || ui.key_pressed(Key::Enter) {
            return None;
        }
        let now = ui.time();
        let ms = if cx.reduce_motion() {
            POPUP_STILL
        } else {
            (now - *self.since.get_or_insert(now)) * 1000.0
        };
        if !cx.reduce_motion() && ms < POPUP_MS {
            ui.keep_moving();
        }
        let th = *ui.theme();
        let words = col()
            .pad(24.0, 28.0, 22.0, 28.0)
            .child(text(
                "Happy New Year",
                TextStyle::manrope(24.0, 700).tracking(-0.02).color(th.ink),
            ))
            .child(
                text(
                    "Thank you for listening with Spotifry. We hope 2027 is full of songs you love.",
                    TextStyle::albert(15.0, 400).color(th.ink(0.6)).line_height(1.5),
                )
                .margin(8.0, 0.0, 0.0, 0.0),
            )
            .child(row().justify_end().margin(22.0, 0.0, 0.0, 0.0).child(button(
                ui,
                ok,
                "Start listening",
                None,
                Tone::Accent,
            )));
        let el = col()
            .w(CARD_W)
            .no_shrink()
            .radius(16.0)
            .bg(Color::rgba(22.0 / 255.0, 23.0 / 255.0, 27.0 / 255.0, 0.98))
            .border(1.0, th.ink(0.1))
            .shadow(Shadow::css(0.0, 30.0, 80.0, Color::rgba(0.0, 0.0, 0.0, 0.6)))
            .role(Role::Dialog)
            .label("Happy New Year")
            .child(night(ms))
            .child(words);
        Some(engine::Overlay {
            id: card,
            anchor: Anchor::Center,
            modal: true,
            veil: true,
            el,
        })
    }

    /// A song that starts while it is up must not close it.
    fn belongs_to_page(&self) -> bool {
        true
    }
}

thread_local!(static NIGHT: Night = Night::new());

fn night(ms: f32) -> El<'static> {
    let el = paint(move |p: &mut Painter<'_>, r: Rect| {
        p.scene.push_clip(r, 0.0);
        p.scene.push_transform(r.w / W, (0.0, 0.0), (r.x, r.y));
        NIGHT.with(|n| n.draw(p.scene, ms));
        p.scene.pop_transform();
        p.scene.pop_clip();
    });
    shine(
        el.radii([15.0, 15.0, 0.0, 0.0])
            .clip()
            .w_full()
            .h(CARD_W * H / W)
            .no_shrink(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greeting_changes_on_these_days_only() {
        assert_eq!(greeting(date(2026, 12, 30), "Ali"), None);
        assert_eq!(greeting(date(2026, 12, 31), "Ali").as_deref(), Some("Goodbye, 2026."));
        assert_eq!(
            greeting(date(2027, 1, 1), " Ali ").as_deref(),
            Some("Happy New Year, Ali")
        );
        assert_eq!(greeting(date(2027, 1, 7), "").as_deref(), Some("Happy New Year."));
        assert_eq!(greeting(date(2027, 1, 8), ""), None);
        assert_eq!(greeting(date(2027, 12, 31), ""), None);
    }

    #[test]
    fn thanks_once_and_only_after_an_update() {
        crate::testkit::with_fake_cx(|cx| {
            let mut ui = engine::testing::ui_only();
            let day = date(2027, 1, 2);
            let mut party = HomeParty::default();
            cx.settings.set_new_year_shown(false);
            assert!(party.view(&mut ui, cx, date(2027, 1, 8)).is_none());
            assert!(!cx.overlays.is_open());
            party.view(&mut ui, cx, day);
            assert!(cx.overlays.is_open());
            cx.overlays.close_all();
            party.view(&mut ui, cx, day);
            assert!(!cx.overlays.is_open());

            // a new install has the welcome screens instead
            cx.settings.set_new_year_shown(false);
            cx.settings.mark_first_launch_seen();
            HomeParty::default().view(&mut ui, cx, day);
            assert!(!cx.overlays.is_open());
        });
    }

    /// Writes pictures to look at: `cargo test -p app --lib new_year::tests::pictures -- --ignored`.
    #[test]
    #[ignore = "makes pictures, checks nothing"]
    fn pictures() {
        let Some(mut gpu) = engine::testing::headless() else {
            return;
        };
        let dir = std::env::var("NEW_YEAR_OUT").expect("NEW_YEAR_OUT");
        for ms in [950.0, 1850.0, 3100.0, 9999.0] {
            let img = gpu.frame(440, 298, 1.0, |_| night(ms));
            img.save(format!("{dir}/night-{ms}.png")).unwrap();
        }
        let shells = home_shells(EMBER);
        for ms in [1000.0, 2400.0, 3600.0] {
            let img = gpu.frame(1200, 520, 1.0, |_| {
                shine(
                    paint(|p: &mut Painter<'_>, r: Rect| home_show(p.scene, r, &shells, ms))
                        .w_full()
                        .h(HOME_H),
                )
            });
            img.save(format!("{dir}/home-{ms}.png")).unwrap();
        }
        let mut h = crate::testkit::Harness::start(1280, 800);
        h.settings().set_new_year_shown(false);
        HOME_PLAYED.store(false, Ordering::Relaxed);
        h.frame();
        for name in ["window", "window-home"] {
            let img = (0..120).filter_map(|_| h.picture()).last().expect("a graphics card");
            img.save(format!("{dir}/{name}.png")).unwrap();
            if name == "window" {
                h.click(id("app.new_year.ok"));
            }
        }
    }
}
