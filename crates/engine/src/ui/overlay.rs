// popups, menus, dialogs, the veil, tooltips and the toast: drawn after the page, in window coordinates, topmost first for the pointer

use super::layout::TipReq;
use super::{Cursor, El, Id, Key, Side, Ui, div, key_caps, row, text};
use crate::gfx::{Backdrop, Color, Rect, Scene, Shadow};
use crate::text::TextStyle;
use crate::ui::anim::{Curve, Motion, Tween};
use crate::ui::input::Button;
use std::time::Duration;

// the boxes the tooltip and the toast are drawn in, "ui.tip" and "ui.toast"
pub(crate) fn tip_id() -> Id {
    super::id("ui.tip")
}

pub(crate) fn toast_id() -> Id {
    super::id("ui.toast")
}

const TIP_DELAY: f32 = 0.45;
const TOAST_LIFE: f32 = 5.0;
const TOAST_LIFE_WITH_ACTION: f32 = 8.0;
const TOAST_BOTTOM: f32 = 34.0;
// the window edge no overlay crosses
const EDGE: f32 = 8.0;
const MENU_GAP: f32 = 6.0;
const TIP_GAP: f32 = 8.0;
const RISE: f32 = 8.0;

// where an overlay opens: beside a box (flipped to the other side when it would leave the window), at the pointer,
// in the middle (dialogs) or this far above the bottom edge (toasts)
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    Below(Rect),
    Above(Rect),
    Right(Rect),
    Left(Rect),
    Point(f32, f32),
    Center,
    BottomCenter(f32),
}

// built every frame it is open; stop asking and it fades out
pub struct Overlay {
    pub id: Id,
    pub anchor: Anchor,
    // nothing under it takes the pointer or Tab
    pub modal: bool,
    // dims and blurs the window behind it; a press on the veil dismisses
    pub veil: bool,
    // 'static: the box outlives the frame call that built it, so it cannot borrow frame-local data
    pub el: El<'static>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    App,
    Toast,
    Tip,
}

struct Pending {
    id: Id,
    kind: Kind,
    anchor: Anchor,
    gap: f32,
    centered: bool,
    modal: bool,
    veil: bool,
    // a new toast replaces the one showing
    fresh: bool,
    el: El<'static>,
}

struct Slot {
    id: Id,
    kind: Kind,
    opened: f32,
    closed: Option<f32>,
    modal: bool,
    veil: bool,
    // what was asked this frame
    live: Option<Pending>,
    // the last thing built, drawn while it fades out
    snap: Option<El<'static>>,
    rect: Rect,
}

struct Toast {
    text: String,
    action: Option<(String, Id)>,
    born: f32,
    life: f32,
    fresh: bool,
}

struct Tipping {
    id: Id,
    since: f32,
    hidden: bool,
}

pub(crate) struct OverRect {
    id: Id,
    rect: Rect,
}

#[derive(Default)]
pub(crate) struct Overlays {
    pending: Vec<Pending>,
    slots: Vec<Slot>,
    // the open ones from the last frame and this one, topmost last
    rects: Vec<OverRect>,
    next_rects: Vec<OverRect>,
    dismissed: Option<Id>,
    toast: Option<Toast>,
    toast_bottom: Option<f32>,
    tips: Vec<TipReq>,
    tipping: Option<Tipping>,
    // where the topmost modal's boxes start in the hit list, last frame and this one
    pub modal_at: usize,
    next_modal: usize,
}

impl Overlays {
    pub(crate) fn end_frame(&mut self) {
        std::mem::swap(&mut self.rects, &mut self.next_rects);
        self.next_rects.clear();
        self.modal_at = std::mem::take(&mut self.next_modal);
        self.pending.clear();
        self.tips.clear();
    }

    pub(crate) fn take_tips(&mut self, tips: Vec<TipReq>) {
        self.tips.extend(tips);
    }
}

// the rect an overlay of this size takes: 8 px of gap from its anchor box (tooltips and menus differ), flipped when
// the other side has more room, then kept 8 px inside the window; `centered` centres it along the anchor box
pub(crate) fn place(anchor: Anchor, size: (f32, f32), win: (f32, f32), gap: f32, centered: bool) -> Rect {
    let (w, h) = size;
    let across = |start: f32, len: f32, extent: f32| if centered { start + (len - extent) / 2.0 } else { start };
    // after a box on one axis, or before it when that side has more room
    let beside = |from: f32, to: f32, extent: f32, room: f32| {
        let after = to + gap;
        if after + extent > room && from > room - to {
            from - gap - extent
        } else {
            after
        }
    };
    let (x, y) = match anchor {
        Anchor::Below(r) => (across(r.x, r.w, w), beside(r.y, r.bottom(), h, win.1)),
        Anchor::Above(r) => (across(r.x, r.w, w), r.y - gap - h),
        Anchor::Right(r) => (beside(r.x, r.right(), w, win.0), across(r.y, r.h, h)),
        Anchor::Left(r) => (r.x - gap - w, across(r.y, r.h, h)),
        Anchor::Point(x, y) => (
            if x + w > win.0 && x >= w { x - w } else { x },
            if y + h > win.1 && y >= h { y - h } else { y },
        ),
        Anchor::Center => ((win.0 - w) / 2.0, (win.1 - h) / 2.0),
        Anchor::BottomCenter(b) => ((win.0 - w) / 2.0, win.1 - b - h),
    };
    // Above and Left flip to the near side when the box has no room that way
    let (x, y) = match anchor {
        Anchor::Above(r) if y < 0.0 && win.1 - r.bottom() > r.y => (x, r.bottom() + gap),
        Anchor::Left(r) if x < 0.0 && win.0 - r.right() > r.x => (r.right() + gap, y),
        _ => (x, y),
    };
    Rect::new(
        x.min(win.0 - EDGE - w).max(EDGE),
        y.min(win.1 - EDGE - h).max(EDGE),
        w,
        h,
    )
}

fn tweens(kind: Kind, reduce: bool) -> (Tween, Tween) {
    match (kind, reduce) {
        (Kind::App, _) | (_, true) => (Motion::enter(reduce), Motion::exit(reduce)),
        (Kind::Toast, false) => (Tween::new(200, Curve::Decelerate), Tween::new(300, Curve::Accelerate)),
        (Kind::Tip, false) => (Tween::new(150, Curve::Standard), Tween::new(150, Curve::Standard)),
    }
}

// how far in (0 to 1) and how far out an overlay is at `now`
fn progress(s: &Slot, now: f32, reduce: bool) -> (f32, f32) {
    let (enter, exit) = tweens(s.kind, reduce);
    let run = |since: f32, t: Tween| {
        let secs = t.ms as f32 / 1000.0;
        if secs <= 0.0 {
            1.0
        } else {
            ((now - since) / secs).clamp(0.0, 1.0)
        }
    };
    (run(s.opened, enter), s.closed.map_or(0.0, |c| run(c, exit)))
}

impl Ui {
    // an overlay for this frame: laid out after the page and painted over it; hits go to the topmost first
    pub fn overlay(&mut self, o: Overlay) {
        self.ov.pending.push(Pending {
            id: o.id,
            kind: Kind::App,
            anchor: o.anchor,
            gap: MENU_GAP,
            centered: false,
            modal: o.modal,
            veil: o.veil,
            fresh: false,
            el: o.el,
        });
    }

    // true for one frame after a press outside the topmost overlay, a press on its veil, or Esc while it is topmost
    pub fn dismissed(&self, id: Id) -> bool {
        self.ov.dismissed == Some(id)
    }

    // a line at the bottom for 5 s (8 s with an action, whose box has the given id and closes it when clicked)
    pub fn toast(&mut self, text: &str, action: Option<(&str, Id)>) {
        self.ov.toast = Some(Toast {
            text: text.to_string(),
            life: if action.is_some() {
                TOAST_LIFE_WITH_ACTION
            } else {
                TOAST_LIFE
            },
            action: action.map(|(label, id)| (label.to_string(), id)),
            born: self.time,
            fresh: true,
        });
    }

    // the toast's text while one is up
    pub(crate) fn toast_text(&self) -> Option<&str> {
        self.ov.toast.as_ref().map(|t| t.text.as_str())
    }

    // how far above the window's bottom the toast sits; the app raises it above its player
    pub fn set_toast_bottom(&mut self, px: f32) {
        self.ov.toast_bottom = Some(px);
    }

    // reads this frame's presses and keys against last frame's overlays; runs in begin
    pub(crate) fn overlay_input(&mut self) {
        self.ov.dismissed = None;
        self.ov.pending.clear();
        let Some(top) = self.ov.rects.last() else { return };
        let (id, rect) = (top.id, top.rect);
        if self.consume_key(Key::Escape)
            || self
                .input
                .buttons
                .iter()
                .any(|b| b.down && matches!(b.button, Button::Left | Button::Right) && !rect.contains(b.at.0, b.at.1))
        {
            self.ov.dismissed = Some(id);
        }
    }

    // after the page: this frame's overlays, then the toast, then the tooltip
    pub(crate) fn paint_overlays(&mut self, scene: &mut Scene, win: Rect) {
        self.queue_toast();
        let pend = std::mem::take(&mut self.ov.pending);
        self.show(scene, win, pend, false);
        let tip: Vec<Pending> = self.resolve_tip().into_iter().collect();
        self.show(scene, win, tip, true);
    }

    fn queue_toast(&mut self) {
        let Some(t) = &mut self.ov.toast else { return };
        let age = self.time - t.born;
        if age >= t.life || t.action.as_ref().is_some_and(|(_, a)| self.clicked == Some(*a)) {
            self.ov.toast = None;
            return;
        }
        let fresh = std::mem::take(&mut t.fresh);
        let (body, action, left) = (t.text.clone(), t.action.clone(), t.life - age);
        self.wake_in(Duration::from_secs_f32(left));
        let th = *self.theme();
        let words = TextStyle::albert(14.0, 400).color(th.ink);
        let el = row()
            .id(toast_id())
            .gap(18.0)
            .pad(11.0, 16.0, 11.0, 16.0)
            .bg(Color::rgba(30.0 / 255.0, 31.0 / 255.0, 36.0 / 255.0, 0.97))
            .border(1.0, th.ink(0.1))
            .radius(12.0)
            .shadow(Shadow::css(0.0, 16.0, 40.0, Color::rgba(0.0, 0.0, 0.0, 0.5)))
            .child(text(body, words))
            .child_opt(action.map(|(label, id)| text(label, TextStyle::albert(14.0, 600).color(th.accent)).id(id)));
        self.ov.pending.push(Pending {
            id: toast_id(),
            kind: Kind::Toast,
            anchor: Anchor::BottomCenter(self.ov.toast_bottom.unwrap_or(TOAST_BOTTOM)),
            gap: 0.0,
            centered: true,
            modal: false,
            veil: false,
            fresh,
            el,
        });
    }

    // the hint to show now: a box under the pointer for 450 ms, or the one keys moved focus to
    fn resolve_tip(&mut self) -> Option<Pending> {
        let reqs = std::mem::take(&mut self.ov.tips);
        let pointed = reqs.iter().rev().find(|r| self.hovered(r.id));
        let keyed = || reqs.iter().rev().find(|r| self.kbd && self.focus == Some(r.id));
        let (req, by_keys) = match pointed.map(|r| (r, false)).or_else(|| keyed().map(|r| (r, true))) {
            Some(found) => found,
            None => {
                self.ov.tipping = None;
                return None;
            }
        };
        // a press hides it until the pointer leaves
        let pressed = self.input.buttons.iter().any(|b| b.down) || self.active == Some(req.id);
        let now = self.time;
        let tipping = match self.ov.tipping.take() {
            Some(t) if t.id == req.id => Tipping {
                hidden: t.hidden || pressed,
                ..t
            },
            _ => Tipping {
                id: req.id,
                since: now,
                hidden: pressed,
            },
        };
        let wait = TIP_DELAY - (now - tipping.since);
        let shown = !tipping.hidden && wait <= 0.0;
        if !tipping.hidden && wait > 0.0 {
            self.wake_in(Duration::from_secs_f32(wait));
        }
        self.ov.tipping = Some(tipping);
        if !shown {
            return None;
        }
        let th = *self.theme();
        let caps = req
            .tip
            .keys
            .as_deref()
            .map(|k| key_caps(k, self.mac))
            .unwrap_or_default();
        let el = row()
            .passive(tip_id())
            .gap(8.0)
            .pad(5.0, 9.0, 5.0, 9.0)
            .bg(th.ink)
            .radius(6.0)
            .child(text(
                req.tip.text.clone(),
                TextStyle::albert(12.0, 600).color(th.bg).lines(1),
            ))
            .children(caps.into_iter().map(|cap| {
                // padding on a box around the words: a text box ignores its own
                div()
                    .border(1.0, th.bg.with_alpha(0.3))
                    .radius(4.0)
                    .pad(1.0, 5.0, 1.0, 5.0)
                    .child(text(
                        cap,
                        TextStyle::albert(10.0, 600).color(th.bg.with_alpha(0.7)).lines(1),
                    ))
            }));
        let anchor = match (by_keys, req.tip.side) {
            (true, _) | (_, Side::Top) => Anchor::Above(req.rect),
            (_, Side::Bottom) => Anchor::Below(req.rect),
            (_, Side::Right) => Anchor::Right(req.rect),
            (_, Side::Left) => Anchor::Left(req.rect),
        };
        Some(Pending {
            id: tip_id(),
            kind: Kind::Tip,
            anchor,
            gap: TIP_GAP,
            centered: true,
            modal: false,
            veil: false,
            fresh: false,
            el,
        })
    }

    // draws the overlays of one group (the tooltip, or all the others) that were asked for this frame or are still fading out
    fn show(&mut self, scene: &mut Scene, win: Rect, pend: Vec<Pending>, tips: bool) {
        let (now, reduce) = (self.time, self.reduce);
        let in_group = |s: &Slot| (s.kind == Kind::Tip) == tips;
        for p in pend {
            let i = match self.ov.slots.iter().position(|s| s.id == p.id) {
                Some(i) => i,
                None => {
                    self.ov.slots.push(Slot {
                        id: p.id,
                        kind: p.kind,
                        opened: now,
                        closed: None,
                        modal: false,
                        veil: false,
                        live: None,
                        snap: None,
                        rect: Rect::default(),
                    });
                    self.ov.slots.len() - 1
                }
            };
            let s = &mut self.ov.slots[i];
            if s.closed.take().is_some() || p.fresh {
                s.opened = now;
            }
            (s.modal, s.veil) = (p.modal, p.veil);
            s.live = Some(p);
        }
        // the toast goes over the others
        self.ov.slots.sort_by_key(|s| s.kind == Kind::Toast);
        let mut slots = std::mem::take(&mut self.ov.slots);
        slots.retain_mut(|s| {
            if !in_group(s) {
                return true;
            }
            if s.live.is_none() && s.closed.is_none() {
                s.closed = Some(now);
            }
            !(s.live.is_none() && progress(s, now, reduce).1 >= 1.0)
        });
        let mut hits = std::mem::take(&mut self.next_hits);
        let mut scrolls = std::mem::take(&mut self.scrolls);
        let window = (win.w, win.h);
        for s in slots.iter_mut().filter(|s| in_group(s)) {
            let live = s.live.is_some();
            let el = match s.live.take() {
                Some(p) => {
                    s.snap = Some(p.el.snapshot());
                    let mut el = p.el;
                    let room = (win.w - EDGE * 2.0, win.h - EDGE * 2.0);
                    let size = self.engine.fit(&mut el, room, &mut self.text);
                    s.rect = place(p.anchor, size, window, p.gap, p.centered);
                    el
                }
                None => match &s.snap {
                    Some(snap) => snap.snapshot(),
                    None => continue,
                },
            };
            let (grown, gone) = progress(s, now, reduce);
            let (enter, exit) = tweens(s.kind, reduce);
            let alpha = (enter.curve.at(grown) * (1.0 - exit.curve.at(gone))).max(0.002);
            if grown < 1.0 || !live {
                self.moving = true;
            }
            let rise = if reduce || s.kind == Kind::Tip {
                0.0
            } else {
                (1.0 - enter.curve.at(grown)) * RISE
            };
            let start = hits.len();
            if s.modal || s.veil {
                if live {
                    self.ov.next_modal = start;
                }
                let mut veil = div()
                    .id(super::sub(s.id, 0xB10C))
                    .cursor(Cursor::Default)
                    .opacity(alpha);
                if s.veil {
                    veil = veil
                        .bg(Color::rgba(5.0 / 255.0, 6.0 / 255.0, 8.0 / 255.0, 0.55))
                        .backdrop(Backdrop::blur(Rect::default(), 3.0));
                }
                self.paint_into(veil, scene, win, Some(&mut hits), &mut scrolls);
            }
            if live && s.kind == Kind::App {
                self.ov.next_rects.push(OverRect { id: s.id, rect: s.rect });
            }
            self.paint_into(
                el.opacity(alpha).translate(0.0, rise),
                scene,
                s.rect,
                Some(&mut hits),
                &mut scrolls,
            );
            if !live {
                // fading out: still drawn, no longer touched
                for h in &mut hits[start..] {
                    (h.passive, h.drag, h.stop, h.cursor) = (true, false, false, None);
                }
            }
        }
        self.next_hits = hits;
        self.scrolls = scrolls;
        self.ov.slots = slots;
    }
}
