// Adapted from Mochy Desktop (https://github.com/ryukeicii/Mochy-Desktop), GPL-3.0.
// scroll views: wheel glide, touchpad deltas and linux inertia, scrollbar dragging and painting, virtual lists

use super::input::{Button, Wheel};
use super::layout::{El, Painter, div, row};
use super::{Hit, Id, Ui, sub};
use crate::gfx::Rect;
use winit::event::TouchPhase;

// how fast a wheel notch glides to its target: the gap shrinks by e^(-dt * GLIDE)
const GLIDE: f32 = 18.0;
// inertia after a touchpad fling (linux only): v(t) = v0 e^(-DECAY t), stopping under STOP px/s
const DECAY: f32 = 2.4;
const STOP: f32 = 24.0;
const MIN_FLING: f32 = 300.0;
// fingers still this long before lifting means no fling; also how long x11 goes quiet before it counts as a lift
const PAUSE: f32 = 0.07;
// the stretch of the swipe its speed is measured over
const SPEED_WINDOW: f32 = 0.1;
// the scrollbar stays lit this long after the view scrolls by hand
const LIT_AFTER: f32 = 0.9;
// css scrollbar-width: thin
const BAR_W: f32 = 6.0;
const BAR_EDGE: f32 = 3.0;
const BAR_HIT: f32 = 12.0;
const THUMB_MIN: f32 = 32.0;
// how far scroll_into_view keeps an item from the view's edge
const INTO_VIEW_MARGIN: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Axis {
    X,
    Y,
}

#[derive(Clone, Copy, Debug)]
struct Coast {
    t0: f32,
    v0: f32,
    from: f32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Scroll {
    pub axis: Axis,
    pub offset: f32,
    pub target: f32,
    pub max: f32,
    // the part of the view on screen last frame, the offset it was painted at, and the bands its scrollbar keeps clear
    pub view: Rect,
    pub painted: f32,
    pub clear: (f32, f32),
    // the track's top and length and the thumb's length, when the bar shows
    pub bar: Option<(f32, f32, f32)>,
    pub glow: f32,
    hand_at: Option<f32>,
    // when the glide last stepped
    last: f32,
    coast: Option<Coast>,
}

impl Scroll {
    pub(crate) fn new(axis: Axis) -> Self {
        Self {
            axis,
            offset: 0.0,
            target: 0.0,
            // unknown until painted, so scroll_to before the first frame isn't cut to nothing
            max: f32::INFINITY,
            view: Rect::default(),
            painted: 0.0,
            clear: (0.0, 0.0),
            bar: None,
            glow: 0.0,
            hand_at: None,
            last: 0.0,
            coast: None,
        }
    }

    // after the content was measured again
    pub(crate) fn set_max(&mut self, max: f32) {
        self.max = max;
        self.target = self.target.clamp(0.0, max);
        self.offset = self.offset.clamp(0.0, max);
    }

    fn settled(&self) -> bool {
        (self.target - self.offset).abs() < 0.05 && self.coast.is_none()
    }

    // a new target the offset glides to, or jumps to under reduced motion
    fn aim(&mut self, target: f32, now: f32, reduce: bool) {
        if self.settled() {
            self.last = now;
        }
        self.coast = None;
        self.target = target.clamp(0.0, self.max);
        if reduce {
            self.offset = self.target;
        }
    }

    // a touchpad or scrollbar move lands at once
    fn put(&mut self, offset: f32) {
        self.coast = None;
        self.offset = offset.clamp(0.0, self.max);
        self.target = self.offset;
    }
}

// the touchpad swipe going on: the view it moves, its deltas per frame, and when it last moved
#[derive(Debug)]
pub(crate) struct Swipe {
    target: Option<Id>,
    // the system says when fingers go down and up (wayland, macos, windows); x11 only goes quiet
    phased: bool,
    samples: Vec<(f32, f32)>,
    last: f32,
}

// how far the fingers travel sideways to turn the page on release, and the quiet that ends one swipe (momentum counts as the same)
const PAN_TURN: f32 = 120.0;
const PAN_QUIET: f32 = 0.25;

// the sideways swipe being watched for back and forward
#[derive(Debug)]
pub(crate) struct Pan {
    x: f32,
    y: f32,
    last: f32,
    // the system says when the fingers lift
    phased: bool,
    // it already turned a page, or it began over a shelf that scrolls sideways
    spent: bool,
}

// the scrollbar of a scroll view takes the pointer under an id of its own
pub fn scrollbar_id(scroll: Id) -> Id {
    sub(scroll, 0x5c_0b_a7)
}

// a virtual list's content box, so the next frame knows where the list sits in its scroll view
fn list_id(list: Id) -> Id {
    sub(list, 0x11_57)
}

// the thumb's length on a track, css-style (track * view / content, at least 32); None when the content fits
pub fn thumb_len(track: f32, view: f32, content: f32) -> Option<f32> {
    (content - view >= 0.5 && track > 0.0).then(|| (track * view / content).max(THUMB_MIN).min(track))
}

pub struct VirtualList {
    // the scroll_y box the list sits in
    pub id: Id,
    pub count: usize,
    pub columns: usize,
    pub row_height: f32,
    pub gap: f32,
    pub overscan: usize,
}

impl Ui {
    // the topmost scroll view along axis under the pointer, from last frame's boxes
    fn scroll_under(&self, axis: Axis) -> Option<Id> {
        let (x, y) = self.input.pointer?;
        self.hits
            .iter()
            .enumerate()
            .rev()
            .find(|(i, h)| *i >= self.ov.modal_at && h.scroll == Some(axis) && h.rect.contains(x, y))
            .and_then(|(_, h)| h.id)
    }

    // how far shift + wheel turned this frame over the box with this id (down is positive), in wheel pixels; the box
    // takes those events from scrolling from the next frame on, so call it every frame the box is shown
    pub fn zoom_wheel(&mut self, id: Id) -> f32 {
        self.zoom_zones.push(id);
        let Some((x, y)) = self.input.pointer else { return 0.0 };
        if !self.rect(id).is_some_and(|r| r.contains(x, y)) {
            return 0.0;
        }
        self.input.wheel.iter().filter(|w| w.shift).map(|w| w.dx + w.dy).sum()
    }

    // this frame's wheel travel, positive scrolling down, for a box that reads it itself
    pub fn wheel_y(&self) -> f32 {
        self.input.wheel.iter().map(|w| w.dy).sum()
    }

    // wheel, touchpad and scrollbar input, then each view's glide, inertia and scrollbar light; runs in begin
    pub(crate) fn scroll_input(&mut self) {
        let now = self.time;
        let reduce = self.reduce;
        let wheel = std::mem::take(&mut self.input.wheel);
        let mut touched = false;
        let zones = std::mem::take(&mut self.zoom_zones);
        let at = self.input.pointer;
        for w in &wheel {
            // shift + wheel over a zoom zone zooms instead of scrolling
            if w.shift && at.is_some_and(|(x, y)| zones.iter().any(|z| self.rect(*z).is_some_and(|r| r.contains(x, y))))
            {
                continue;
            }
            // any new wheel or touch stops a coasting view
            for s in self.scrolls.values_mut() {
                s.coast = None;
            }
            self.pan_input(w, now);
            if !w.direct {
                self.swipe = None;
                for (axis, d) in [(Axis::Y, w.dy), (Axis::X, w.dx)] {
                    if let Some(s) = self.hand_scroll(axis, d) {
                        let target = s.target + d;
                        s.aim(target, now, reduce);
                    }
                }
                continue;
            }
            match w.phase {
                TouchPhase::Started => {
                    self.swipe = Some(Swipe {
                        target: None,
                        phased: true,
                        samples: Vec::new(),
                        last: now,
                    })
                }
                TouchPhase::Ended => self.lift(now, now),
                TouchPhase::Cancelled => self.swipe = None,
                TouchPhase::Moved => {
                    touched = true;
                    self.touch(w, now);
                }
            }
        }
        self.input.wheel = wheel;
        // x11 never says the fingers lifted, so a quiet spell stands in for it
        if let Some(sw) = &self.swipe
            && !sw.phased
            && !touched
        {
            if now - sw.last > PAUSE {
                let last = sw.last;
                self.lift(last, now);
            } else {
                self.wake = Some(self.wake.map_or(PAUSE, |w| w.min(PAUSE)));
            }
        }
        if let Some(p) = &self.pan
            && !p.phased
            && !p.spent
        {
            let left = PAN_QUIET - (now - p.last);
            if left <= 0.0 {
                self.pan_release();
            } else {
                self.wake = Some(self.wake.map_or(left, |w| w.min(left)));
            }
        }
        self.drag_bar(now);
        self.glide(now);
    }

    fn pan_input(&mut self, w: &Wheel, now: f32) {
        let started = w.phase == TouchPhase::Started;
        match w.phase {
            TouchPhase::Ended => return self.pan_release(),
            TouchPhase::Cancelled => return self.pan = None,
            _ if w.shift || (!started && w.dx == 0.0 && w.dy == 0.0) => return,
            _ => {}
        }
        // fingers resting on the touchpad keep the swipe; a lifted or unphased one ends with the quiet
        let new = self
            .pan
            .as_ref()
            .is_none_or(|p| now - p.last > PAN_QUIET && (p.spent || !p.phased || started));
        if new {
            let shelf = self.scroll_under(Axis::X).and_then(|id| self.scrolls.get(&id));
            self.pan = Some(Pan {
                x: 0.0,
                y: 0.0,
                last: now,
                phased: started,
                spent: self.ov.modal_at > 0 || shelf.is_some_and(|s| s.max > 0.0),
            });
        }
        let Some(p) = &mut self.pan else { return };
        // linux touchpad steps arrive scaled up, as glides
        let scale = if w.direct {
            1.0
        } else {
            crate::window::LINUX_PIXEL_SCROLL_SCALE
        };
        p.x += w.dx / scale;
        p.y += w.dy / scale;
        p.last = now;
    }

    // the fingers lifted: turn the page if they went far enough; what follows is momentum and turns nothing
    fn pan_release(&mut self) {
        let turn = self.pan_progress().is_some_and(|(_, p)| p >= 1.0);
        let Some(p) = &mut self.pan else { return };
        p.spent = true;
        // dx is how far the view would scroll: negative is towards what came before
        match (turn, p.x < 0.0) {
            (true, true) => self.back = true,
            (true, false) => self.forward = true,
            _ => {}
        }
    }

    // the back or forward swipe under way: whether it is forward, and how near it is to turning (1 = lift to turn)
    pub fn pan_progress(&self) -> Option<(bool, f32)> {
        let p = self.pan.as_ref()?;
        (!p.spent && p.x.abs() > 8.0 && p.x.abs() > 2.0 * p.y.abs())
            .then(|| (p.x > 0.0, (p.x.abs() / PAN_TURN).min(1.0)))
    }

    // the view a hand move along axis lands on, marked as moved by hand
    fn hand_scroll(&mut self, axis: Axis, d: f32) -> Option<&mut Scroll> {
        if d == 0.0 {
            return None;
        }
        let id = self.scroll_under(axis)?;
        let now = self.time;
        let s = self.scrolls.get_mut(&id)?;
        s.hand_at = Some(now);
        Some(s)
    }

    fn touch(&mut self, w: &Wheel, now: f32) {
        for (axis, d) in [(Axis::Y, w.dy), (Axis::X, w.dx)] {
            if let Some(s) = self.hand_scroll(axis, d) {
                let to = s.offset + d;
                s.put(to);
            }
        }
        // the swipe's speed follows its main direction
        let (axis, d) = if w.dy.abs() >= w.dx.abs() {
            (Axis::Y, w.dy)
        } else {
            (Axis::X, w.dx)
        };
        let under = self.scroll_under(axis);
        let sw = self.swipe.get_or_insert(Swipe {
            target: None,
            phased: false,
            samples: Vec::new(),
            last: now,
        });
        if sw.target.is_none() {
            sw.target = under;
        }
        if d != 0.0 && sw.target.is_some() && sw.target == under {
            match sw.samples.last_mut() {
                Some((t, sum)) if *t == now => *sum += d,
                _ => sw.samples.push((now, d)),
            }
            sw.samples.retain(|(t, _)| now - t <= SPEED_WINDOW);
            sw.last = now;
        }
    }

    // the fingers left the touchpad at `at`: a quick swipe keeps the view coasting from `now` (linux only;
    // the other systems send their own momentum)
    fn lift(&mut self, at: f32, now: f32) {
        let Some(sw) = self.swipe.take() else { return };
        let Some(id) = sw.target else { return };
        if !cfg!(target_os = "linux") || at - sw.last > PAUSE {
            return;
        }
        let recent: Vec<_> = sw.samples.iter().filter(|(t, _)| at - t <= SPEED_WINDOW).collect();
        let (Some(first), Some(last)) = (recent.first(), recent.last()) else {
            return;
        };
        let span = last.0 - first.0;
        if span <= 0.0 {
            return;
        }
        // the first delta moved the view before the window started, so it doesn't count
        let v = recent[1..].iter().map(|(_, d)| d).sum::<f32>() / span;
        if v.abs() < MIN_FLING {
            return;
        }
        if let Some(s) = self.scrolls.get_mut(&id) {
            s.coast = Some(Coast {
                t0: now,
                v0: v,
                from: s.offset,
            });
        }
    }

    // a press on a scrollbar grabs the thumb, or jumps the thumb's middle to it on the track; the thumb follows while held
    fn drag_bar(&mut self, now: f32) {
        let presses: Vec<_> = self
            .input
            .buttons
            .iter()
            .filter(|b| b.button == Button::Left && b.down)
            .map(|b| b.at)
            .collect();
        for at in presses {
            let Some(bar) = self.hot_at(at) else { continue };
            let Some((&id, s)) = self.scrolls.iter_mut().find(|(id, _)| scrollbar_id(**id) == bar) else {
                continue;
            };
            let Some((top, len, thumb)) = s.bar else { continue };
            let thumb_top = top + (len - thumb) * (s.offset / s.max).clamp(0.0, 1.0);
            let grab = if (thumb_top..=thumb_top + thumb).contains(&at.1) {
                at.1 - thumb_top
            } else {
                thumb / 2.0
            };
            self.bar_drag = Some((id, grab));
            self.bar_to(id, at.1, grab, now);
        }
        let Some((id, grab)) = self.bar_drag else { return };
        if self.active != Some(scrollbar_id(id)) {
            self.bar_drag = None;
            return;
        }
        if let Some((_, y)) = self.input.pointer {
            self.bar_to(id, y, grab, now);
        }
    }

    fn bar_to(&mut self, id: Id, y: f32, grab: f32, now: f32) {
        let Some(s) = self.scrolls.get_mut(&id) else { return };
        let Some((top, len, thumb)) = s.bar else { return };
        let to = ((y - grab - top) / (len - thumb).max(1.0)).clamp(0.0, 1.0) * s.max;
        if to != s.offset {
            s.hand_at = Some(now);
        }
        s.put(to);
    }

    fn glide(&mut self, now: f32) {
        let follow_dt = self.dt;
        let dragging = self.bar_drag.map(|(id, _)| id);
        let (mut moving, mut wake) = (false, None::<f32>);
        for (id, s) in self.scrolls.iter_mut() {
            if let Some(c) = s.coast {
                // where v0 e^(-k t) has carried it, worked out exactly so frame timing doesn't matter
                let stop = (c.v0.abs() / STOP).ln() / DECAY;
                let t = (now - c.t0).min(stop);
                let to = c.from + c.v0 / DECAY * (1.0 - (-DECAY * t).exp());
                s.offset = to.clamp(0.0, s.max);
                s.target = s.offset;
                s.hand_at = Some(now);
                if t >= stop || to != s.offset {
                    s.coast = None;
                } else {
                    moving = true;
                }
            } else if (s.target - s.offset).abs() < 0.05 {
                s.offset = s.target;
            } else {
                s.offset = s.target + (s.offset - s.target) * (-GLIDE * (now - s.last)).exp();
                if (s.target - s.offset).abs() < 0.05 {
                    s.offset = s.target;
                } else {
                    moving = true;
                }
            }
            s.last = now;

            // lit under the pointer, while dragged and just after a hand scroll, then it fades back
            let since = s.hand_at.map_or(f32::INFINITY, |at| now - at);
            let lit = self.hot == Some(scrollbar_id(*id)) || dragging == Some(*id) || since < LIT_AFTER;
            if since < LIT_AFTER {
                let left = LIT_AFTER - since;
                wake = Some(wake.map_or(left, |w| w.min(left)));
            }
            let want = if lit { 1.0 } else { 0.0 };
            let next = if self.reduce {
                want
            } else {
                s.glow + (want - s.glow) * (1.0 - (-follow_dt * 10.0).exp())
            };
            s.glow = if (want - next).abs() < 0.01 { want } else { next };
            moving |= s.glow != want;
        }
        self.moving |= moving;
        if let Some(w) = wake {
            self.wake = Some(self.wake.map_or(w, |o| o.min(w)));
        }
    }

    // how far the view has scrolled: (x, 0) for a scroll_x box, (0, y) for scroll_y
    pub fn scroll_offset(&self, id: Id) -> (f32, f32) {
        match self.scrolls.get(&id) {
            Some(s) if s.axis == Axis::X => (s.offset, 0.0),
            Some(s) => (0.0, s.offset),
            None => (0.0, 0.0),
        }
    }

    // moves the view along its axis; not a hand scroll, so scrolled_recently stays as it was
    pub fn scroll_to(&mut self, id: Id, y: f32, animate: bool) {
        let (now, reduce) = (self.time, self.reduce);
        let s = self.scrolls.entry(id).or_insert_with(|| Scroll::new(Axis::Y));
        s.aim(y, now, reduce || !animate);
        if animate && !reduce {
            self.moving = true;
        }
    }

    // scrolls the least amount that brings item (a rect from Ui::rect) 8 px inside the view, clear of its scrollbar bands
    pub fn scroll_into_view(&mut self, scroll: Id, item: Rect) {
        let Some(s) = self.scrolls.get(&scroll).filter(|s| !s.view.is_empty()) else {
            return;
        };
        let (start, len, view_start, view_len) = match s.axis {
            Axis::Y => (item.y, item.h, s.view.y + s.clear.0, s.view.h - s.clear.0 - s.clear.1),
            Axis::X => (item.x, item.w, s.view.x, s.view.w),
        };
        // the item was drawn at the painted offset; where it is now
        let start = start + s.painted - s.offset;
        let lo = view_start + INTO_VIEW_MARGIN;
        let hi = view_start + view_len - INTO_VIEW_MARGIN;
        let delta = if start < lo {
            start - lo
        } else if start + len > hi {
            (start + len - hi).min(start - lo)
        } else {
            return;
        };
        let target = s.offset + delta;
        self.scroll_to(scroll, target, true);
    }

    // the person moved this view with the wheel, touchpad or scrollbar within `secs` (scroll_to doesn't count)
    pub fn scrolled_recently(&self, id: Id, secs: f32) -> bool {
        self.scrolls
            .get(&id)
            .and_then(|s| s.hand_at)
            .is_some_and(|at| self.time - at < secs)
    }

    // rows of `columns` items `row_height + gap` apart, only those in view (plus overscan) built, each placed absolutely;
    // goes inside the scroll_y box list.id, reading where that box showed last frame (the window's height on the first)
    pub fn virtual_list<'a>(&mut self, list: &VirtualList, mut item: impl FnMut(&mut Ui, usize) -> El<'a>) -> El<'a> {
        let columns = list.columns.max(1);
        let rows = list.count.div_ceil(columns);
        let pitch = (list.row_height + list.gap).max(1.0);
        let height = if rows == 0 { 0.0 } else { rows as f32 * pitch - list.gap };
        let s = self.scrolls.get(&list.id);
        let view = s.map_or(0.0, |s| s.view.h);
        let view = if view > 0.0 { view } else { self.size.1 };
        let from = match (s, self.rect(list_id(list.id))) {
            // the list's top on screen now, from where it was drawn and how far the view moved since
            (Some(s), Some(r)) => s.view.y - (r.y + s.painted - s.offset),
            (Some(s), None) => s.offset,
            (None, _) => 0.0,
        };
        let first = ((from / pitch).floor().max(0.0) as usize).saturating_sub(list.overscan);
        let last = (((from + view) / pitch).ceil().max(0.0) as usize + list.overscan).min(rows);
        let mut el = div().w_full().h(height).no_shrink().passive(list_id(list.id));
        for r in first..last.max(first) {
            let top = r as f32 * pitch;
            let placed = if columns == 1 {
                item(self, r)
            } else {
                let start = r * columns;
                let mut line = row().align_start().gap(list.gap);
                for i in start..start + columns {
                    let cell = div().w(0.0).min_w(0.0).grow(1.0);
                    line = line.child(if i < list.count {
                        cell.child(item(self, i))
                    } else {
                        cell
                    });
                }
                line
            };
            el = el.child(placed.absolute().left(0.0).right(0.0).top(top).h(list.row_height));
        }
        el
    }
}

// the thumb along a vertical view's right edge, over its content, with a strip that takes the pointer
pub(crate) fn paint_scrollbar(
    p: &mut Painter<'_>,
    hits: Option<&mut Vec<Hit>>,
    id: Id,
    s: &mut Scroll,
    rect: Rect,
    visible: Rect,
) {
    let top = rect.y + s.clear.0;
    let len = rect.h - s.clear.0 - s.clear.1;
    let Some(thumb) = thumb_len(len, rect.h, rect.h + s.max) else {
        s.bar = None;
        return;
    };
    s.bar = Some((top, len, thumb));
    let y = top + (len - thumb) * (s.offset / s.max).clamp(0.0, 1.0);
    let x = rect.right() - BAR_EDGE - BAR_W;
    let color = p.theme.ink(0.15 + 0.15 * s.glow.clamp(0.0, 1.0));
    p.scene.fill(Rect::new(x, y, BAR_W, thumb), BAR_W / 2.0, color);
    let strip = Rect::new(rect.right() - BAR_HIT, top, BAR_HIT, len);
    if let Some(hits) = hits {
        hits.push(Hit {
            id: Some(scrollbar_id(id)),
            rect: strip.intersect(&visible),
            full: strip,
            passive: false,
            cursor: None,
            drag: false,
            scroll: None,
            stop: false,
            in_scroll: None,
        });
    }
}
