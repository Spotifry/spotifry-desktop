// Adapted from Mochy Desktop (https://github.com/ryukeicii/Mochy-Desktop), GPL-3.0.
// tweens that pick up from wherever they are when their target changes, the window's motion tokens, springs and the title marquee

use super::Id;
use crate::Color;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    Standard,
    Decelerate,
    Accelerate,
    Linear,
    // css `transition` default
    Ease,
    // the Now playing cover growing
    Grow,
    Bezier(f32, f32, f32, f32),
}

impl Curve {
    pub fn at(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        let (x1, y1, x2, y2) = match self {
            Curve::Linear => return t,
            Curve::Standard => (0.2, 0.0, 0.0, 1.0),
            Curve::Decelerate => (0.05, 0.7, 0.1, 1.0),
            Curve::Accelerate => (0.3, 0.0, 0.8, 0.15),
            Curve::Ease => (0.25, 0.1, 0.25, 1.0),
            Curve::Grow => (0.2, 0.8, 0.2, 1.0),
            Curve::Bezier(a, b, c, d) => (a, b, c, d),
        };
        cubic_bezier(x1, y1, x2, y2, t)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tween {
    pub ms: u32,
    pub delay_ms: u32,
    pub curve: Curve,
}

impl Tween {
    pub const fn new(ms: u32, curve: Curve) -> Self {
        Self { ms, delay_ms: 0, curve }
    }

    pub const fn delay(mut self, ms: u32) -> Self {
        self.delay_ms = ms;
        self
    }
}

// every duration in the window: small things 150 ms, coming in 250, going out 180, moving 300;
// under reduce motion moving snaps and coming and going is a short plain fade
pub struct Motion;

impl Motion {
    pub fn small(reduce: bool) -> Tween {
        Tween::new(if reduce { 0 } else { 150 }, Curve::Standard)
    }

    pub fn enter(reduce: bool) -> Tween {
        if reduce {
            Tween::new(120, Curve::Linear)
        } else {
            Tween::new(250, Curve::Decelerate)
        }
    }

    pub fn exit(reduce: bool) -> Tween {
        if reduce {
            Tween::new(120, Curve::Linear)
        } else {
            Tween::new(180, Curve::Accelerate)
        }
    }

    pub fn moving(reduce: bool) -> Tween {
        Tween::new(if reduce { 0 } else { 300 }, Curve::Standard)
    }

    // the accent mark under the top bar's tabs
    pub fn mark(reduce: bool) -> Tween {
        Tween::new(if reduce { 0 } else { 250 }, Curve::Standard)
    }

    // how far a new page slides in from: the right going deeper, the left going back; a tab only fades
    pub fn page_shift(m: Move, reduce: bool) -> f32 {
        match (reduce, m) {
            (true, _) | (_, Move::Tab) => 0.0,
            (_, Move::Deeper) => 24.0,
            (_, Move::Back) => -24.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Deeper,
    Back,
    Tab,
}

// a damped spring with mass one
#[derive(Clone, Copy, Debug, Default)]
pub struct Spring {
    pub x: f32,
    pub v: f32,
}

impl Spring {
    pub const fn at(x: f32) -> Self {
        Self { x, v: 0.0 }
    }

    // stepped in small slices so a slow frame can't throw it off; ratio is the damping ratio
    pub fn step(&mut self, target: f32, stiffness: f32, ratio: f32, dt: f32) {
        let damping = 2.0 * ratio * stiffness.sqrt();
        let mut left = dt.min(0.05);
        while left > 0.0 {
            let h = left.min(1.0 / 240.0);
            self.v += (-stiffness * (self.x - target) - damping * self.v) * h;
            self.x += self.v * h;
            left -= h;
        }
        if self.settled(target) {
            *self = Spring::at(target);
        }
    }

    pub fn settled(&self, target: f32) -> bool {
        (self.x - target).abs() < 0.0008 && self.v.abs() < 0.01
    }
}

// the title marquee: wider text scrolls at 40 px/s with 40 px between copies, waiting 2.5 s first and between runs
const MARQUEE_SPEED: f32 = 40.0;
pub(crate) const MARQUEE_GAP: f32 = 40.0;
const MARQUEE_WAIT: f32 = 2.5;

// how far a marquee has scrolled `elapsed` seconds after it first showed; under reduced motion it stays put
pub fn marquee_offset(elapsed: f32, text_w: f32, box_w: f32, reduce: bool) -> f32 {
    marquee_state(elapsed, text_w, box_w, reduce).0
}

// the offset, and how long until it starts moving again (None while it moves or when it never will)
pub(crate) fn marquee_state(elapsed: f32, text_w: f32, box_w: f32, reduce: bool) -> (f32, Option<f32>) {
    if reduce || text_w <= box_w || elapsed < 0.0 {
        return (0.0, None);
    }
    if elapsed < MARQUEE_WAIT {
        return (0.0, Some(MARQUEE_WAIT - elapsed));
    }
    let run = (text_w + MARQUEE_GAP) / MARQUEE_SPEED;
    let u = (elapsed - MARQUEE_WAIT) % (run + MARQUEE_WAIT);
    if u < run {
        (u * MARQUEE_SPEED, None)
    } else {
        (0.0, Some(run + MARQUEE_WAIT - u))
    }
}

struct Run {
    from: [f32; 4],
    to: [f32; 4],
    start: f32,
    delay: f32,
    duration: f32,
    curve: Curve,
    seen: bool,
}

impl Run {
    fn value(&self, now: f32) -> [f32; 4] {
        let from = self.start + self.delay;
        // lands exactly on the target once its time is up
        if now >= from + self.duration {
            return self.to;
        }
        let t = if now < from {
            0.0
        } else {
            self.curve.at((now - from) / self.duration)
        };
        std::array::from_fn(|i| self.from[i] + (self.to[i] - self.from[i]) * t)
    }
}

// what a tween still needs: frames while it moves, or one wake when its delay ends
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Pending {
    Done,
    Moving,
    WakeIn(f32),
}

#[derive(Default)]
pub(crate) struct Anims {
    runs: HashMap<Id, Run>,
    springs: HashMap<Id, (Spring, bool)>,
}

impl Anims {
    // the value for id now; a new target starts from wherever it is, the first ask lands at once
    pub fn get(&mut self, id: Id, target: [f32; 4], tween: Tween, now: f32) -> ([f32; 4], Pending) {
        let duration = tween.ms as f32 / 1000.0;
        let delay = tween.delay_ms as f32 / 1000.0;
        let run = self.runs.entry(id).or_insert(Run {
            from: target,
            to: target,
            start: now,
            delay: 0.0,
            duration: 0.0,
            curve: tween.curve,
            seen: true,
        });
        if run.to != target {
            *run = Run {
                from: run.value(now),
                to: target,
                start: now,
                delay,
                duration,
                curve: tween.curve,
                seen: true,
            };
        }
        run.seen = true;
        let moving_from = run.start + run.delay;
        let pending = if now < moving_from {
            Pending::WakeIn(moving_from - now)
        } else if now < moving_from + run.duration {
            Pending::Moving
        } else {
            Pending::Done
        };
        (run.value(now), pending)
    }

    pub fn spring(&mut self, id: Id, target: f32, stiffness: f32, ratio: f32, dt: f32) -> (f32, bool) {
        let (s, seen) = self.springs.entry(id).or_insert((Spring::at(target), true));
        *seen = true;
        s.step(target, stiffness, ratio, dt);
        (s.x, !s.settled(target))
    }

    pub fn has_spring(&self, id: Id) -> bool {
        self.springs.contains_key(&id)
    }

    // like spring, but a spring that doesn't exist yet starts at `from`
    pub fn spring_from(&mut self, id: Id, from: f32, target: f32, stiffness: f32, ratio: f32, dt: f32) -> (f32, bool) {
        self.springs.entry(id).or_insert((Spring::at(from), true));
        self.spring(id, target, stiffness, ratio, dt)
    }

    pub fn set_spring(&mut self, id: Id, x: f32) {
        self.springs.insert(id, (Spring::at(x), true));
    }

    pub fn shift_spring(&mut self, id: Id, by: f32) {
        if let Some((s, _)) = self.springs.get_mut(&id) {
            s.x += by;
        }
    }

    // anything nobody asked about this frame is gone from screen, so it starts fresh if it comes back
    pub fn end_frame(&mut self) {
        self.runs.retain(|_, r| std::mem::take(&mut r.seen));
        self.springs.retain(|_, (_, seen)| std::mem::take(seen));
    }
}

pub(crate) fn color4(c: Color) -> [f32; 4] {
    [c.r, c.g, c.b, c.a]
}

// css cubic-bezier(x1, y1, x2, y2) at progress x, with newton steps on x(t) then y(t)
fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    let bez = |a: f32, b: f32, t: f32| {
        let u = 1.0 - t;
        3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
    };
    let slope = |a: f32, b: f32, t: f32| {
        let u = 1.0 - t;
        3.0 * u * u * a + 6.0 * u * t * (b - a) + 3.0 * t * t * (1.0 - b)
    };
    let mut t = x;
    for _ in 0..8 {
        let err = bez(x1, x2, t) - x;
        let d = slope(x1, x2, t);
        if err.abs() < 1e-5 || d.abs() < 1e-6 {
            break;
        }
        t = (t - err / d).clamp(0.0, 1.0);
    }
    bez(y1, y2, t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_target_starts_from_where_it_is() {
        let mut a = Anims::default();
        let lin = Tween::new(1000, Curve::Linear);
        assert_eq!(a.get(1, [0.0; 4], lin, 0.0).0[0], 0.0);
        assert_eq!(a.get(1, [1.0; 4], lin, 0.0).0[0], 0.0);
        let (mid, p) = a.get(1, [1.0; 4], lin, 0.5);
        assert!((mid[0] - 0.5).abs() < 1e-4 && p == Pending::Moving);
        let (back, _) = a.get(1, [0.0; 4], lin, 0.5);
        assert!((back[0] - 0.5).abs() < 1e-4);
    }

    #[test]
    fn a_delay_waits_with_a_wake_not_frames() {
        let mut a = Anims::default();
        let t = Tween::new(200, Curve::Linear).delay(300);
        a.get(1, [0.0; 4], t, 0.0);
        let (v, p) = a.get(1, [1.0; 4], t, 0.0);
        assert_eq!((v[0], p), (0.0, Pending::WakeIn(0.3)));
        assert_eq!(a.get(1, [1.0; 4], t, 0.4).1, Pending::Moving);
        assert_eq!(a.get(1, [1.0; 4], t, 0.5), ([1.0; 4], Pending::Done));
    }

    #[test]
    fn spring_settles_on_target() {
        let mut s = Spring::at(0.0);
        for _ in 0..240 {
            s.step(1.0, 300.0, 0.8, 1.0 / 60.0);
        }
        assert!(s.settled(1.0) && s.x == 1.0);
    }
}
