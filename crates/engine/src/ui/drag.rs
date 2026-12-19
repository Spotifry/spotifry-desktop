// Adapted from Mochy Desktop (https://github.com/ryukeicii/Mochy-Desktop), GPL-3.0.
// dragging a row up or down a list to put it somewhere else: the row follows the pointer, the rows it passes slide out of its way,
// and the scroll view under it scrolls while the pointer is held near its top or bottom edge

use super::input::Button;
use super::{Cursor, Curve, Id, Key, Tween, Ui, sub};

// how far the pointer travels before a press on a grip counts as a drag
const DRAG_SLOP: f32 = 4.0;

// how long a row takes to slide out of the dragged one's way, and to settle after a drop or a cancel
const MAKE_ROOM_MS: u32 = 180;

// within this far of the scroll view's top or bottom the view scrolls, up to EDGE_SPEED at the edge
const EDGE_ZONE: f32 = 48.0;
const EDGE_SPEED: f32 = 900.0;

// the grip held down: its row, where the pointer and the scroll view were when it went down, and the view it scrolls
#[derive(Clone, Copy)]
struct Held {
    from: usize,
    start_y: f32,
    start_scroll: f32,
    scroll: Id,
    moved: bool,
    // Esc was pressed; the press is ignored until the button comes up
    cancelled: bool,
}

// one list's drag this frame
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reorder {
    // the row being dragged (once past the slop) and the row it would land on now
    pub dragging: Option<usize>,
    pub over: Option<usize>,
    // a drag that just ended somewhere new: from, to
    pub dropped: Option<(usize, usize)>,
    // what reorder_shift needs: the list, how far the dragged row has moved, and the same at the drop
    list: Id,
    dy: f32,
}

// px per second the view scrolls at with the pointer at y: negative up, positive down, linear with closeness to the edge
fn edge_speed(y: f32, top: f32, bottom: f32) -> f32 {
    let up = ((EDGE_ZONE - (y - top)) / EDGE_ZONE).clamp(0.0, 1.0);
    let down = ((EDGE_ZONE - (bottom - y)) / EDGE_ZONE).clamp(0.0, 1.0);
    (down - up) * EDGE_SPEED
}

impl Ui {
    // reads the drag for one list, where row i is pulled by its grip and every row sits pitch below the last
    pub fn reorder(&mut self, list: Id, count: usize, pitch: f32, grip: impl Fn(usize) -> Id) -> Reorder {
        let memory = sub(list, 0xd7a9);
        let mut held = *self.memory::<Option<Held>>(memory);
        let pointer_y = self.input.pointer.map(|p| p.1);
        let down = self.active.is_some();
        if held.is_none() && down {
            let from = (0..count).find(|&i| self.active == Some(grip(i)));
            let pressed_at = self
                .input
                .buttons
                .iter()
                .rev()
                .find(|b| b.button == Button::Left && b.down)
                .map(|b| b.at.1);
            if let (Some(from), Some(y)) = (from, pressed_at.or(pointer_y)) {
                let scroll = self
                    .hits
                    .iter()
                    .rev()
                    .find(|h| h.id == self.active)
                    .and_then(|h| h.in_scroll)
                    .unwrap_or(list);
                let start_scroll = self.scroll_offset(scroll).1;
                held = Some(Held {
                    from,
                    start_y: y,
                    start_scroll,
                    scroll,
                    moved: false,
                    cancelled: false,
                });
            }
        }
        let mut out = Reorder {
            list,
            ..Reorder::default()
        };
        if let Some(h) = held.as_mut() {
            // scrolling the list while dragging carries the row along with the content
            let dy = pointer_y.unwrap_or(h.start_y) - h.start_y + self.scroll_offset(h.scroll).1 - h.start_scroll;
            let to = (h.from as f32 + dy / pitch)
                .round()
                .clamp(0.0, count.saturating_sub(1) as f32) as usize;
            if !down {
                if h.moved && !h.cancelled && to != h.from && h.from < count {
                    out.dropped = Some((h.from, to));
                    out.dy = dy;
                }
                held = None;
            } else {
                if !h.cancelled && h.moved && self.key_pressed(Key::Escape) {
                    h.cancelled = true;
                }
                if !h.cancelled {
                    h.moved |= dy.abs() > DRAG_SLOP;
                    if h.moved && h.from < count {
                        out.dragging = Some(h.from);
                        out.over = Some(to);
                        out.dy = dy;
                        self.set_cursor(Cursor::Grabbing);
                        self.edge_scroll(h.scroll);
                    }
                }
                self.moving = true;
            }
        } else if self.hot.is_some_and(|hot| (0..count).any(|i| grip(i) == hot)) {
            self.set_cursor(Cursor::Grab);
        }
        *self.memory::<Option<Held>>(memory) = held;
        out
    }

    // scrolls the view while the pointer is held near its top or bottom edge
    fn edge_scroll(&mut self, scroll: Id) {
        let (Some(s), Some((_, y))) = (self.scrolls.get(&scroll), self.input.pointer) else {
            return;
        };
        if s.view.is_empty() {
            return;
        }
        let speed = edge_speed(y, s.view.y, s.view.bottom());
        if speed != 0.0 {
            let to = s.offset + speed * self.dt;
            self.scroll_to(scroll, to, false);
        }
    }

    // how far row i should sit from its place this frame, keyed by the list and row so the slide carries on across frames
    pub fn reorder_shift(&mut self, drag: &Reorder, i: usize, pitch: f32) -> f32 {
        let anim = sub(sub(drag.list, 0x5_41f7), i as u64);
        let slide = Tween::new(if self.reduce { 0 } else { MAKE_ROOM_MS }, Curve::Ease);
        let snap = Tween::new(0, Curve::Linear);
        if let (Some(from), Some(to)) = (drag.dragging, drag.over) {
            if i == from {
                return self.anim(anim, drag.dy, snap);
            }
            let room = match () {
                _ if from < to && i > from && i <= to => -pitch,
                _ if from > to && i >= to && i < from => pitch,
                _ => 0.0,
            };
            return self.anim(anim, room, slide);
        }
        if let Some((from, to)) = drag.dropped {
            // the list has already moved, so the others are where they were drawn and the dropped row eases the last bit into its spot
            let left = if i == to {
                drag.dy - (to as f32 - from as f32) * pitch
            } else {
                0.0
            };
            return self.anim(anim, left, snap);
        }
        self.anim(anim, 0.0, slide)
    }
}

impl Reorder {
    // whether row i is the one being dragged right now, to lift it above the others
    pub fn lifts(&self, i: usize) -> bool {
        self.dragging == Some(i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{advance, key, layout, pointer, press, release, ui_only};
    use crate::ui::{Mods, div, id_at};

    const LIST: &str = "queue";
    const PITCH: f32 = 56.0;

    fn grip(i: usize) -> Id {
        id_at("grip", i)
    }

    // ten 56 px rows in a 400 px scroll view; the whole row is its grip
    fn frame(ui: &mut Ui) -> (Reorder, Vec<f32>) {
        let list = crate::ui::id(LIST);
        let mut out = None;
        layout(ui, 300.0, 400.0, |ui| {
            let drag = ui.reorder(list, 10, PITCH, grip);
            let shifts: Vec<f32> = (0..10).map(|i| ui.reorder_shift(&drag, i, PITCH)).collect();
            out = Some((drag, shifts));
            let rows = (0..10).map(|i| div().id(grip(i)).w(300.0).h(PITCH).no_shrink());
            crate::ui::col().w(300.0).h(400.0).scroll_y(list).children(rows)
        });
        advance(ui, 20);
        out.unwrap()
    }

    // a ui that has seen the rows once and has the pointer pressed on row 2
    fn held() -> Ui {
        let mut ui = ui_only();
        frame(&mut ui);
        pointer(&mut ui, 100.0, 140.0);
        frame(&mut ui);
        press(&mut ui, Mods::default());
        frame(&mut ui);
        ui
    }

    #[test]
    fn slop_of_4px() {
        let mut ui = held();
        pointer(&mut ui, 100.0, 143.0);
        assert_eq!(frame(&mut ui).0.dragging, None);
        pointer(&mut ui, 100.0, 145.0);
        let (d, _) = frame(&mut ui);
        assert_eq!((d.dragging, d.over), (Some(2), Some(2)));
        assert_eq!(ui.cursor(), Cursor::Grabbing);
    }

    #[test]
    fn drop_moves_index() {
        let mut ui = held();
        pointer(&mut ui, 100.0, 260.0);
        assert_eq!(frame(&mut ui).0.over, Some(4));
        release(&mut ui);
        let (d, _) = frame(&mut ui);
        assert_eq!(d.dropped, Some((2, 4)));
        assert_eq!(frame(&mut ui).0.dropped, None);
    }

    #[test]
    fn others_shift_out_of_the_way() {
        let mut ui = held();
        pointer(&mut ui, 100.0, 260.0);
        frame(&mut ui);
        advance(&mut ui, 300);
        let (_, shifts) = frame(&mut ui);
        assert_eq!(shifts[3], -PITCH);
        assert_eq!(shifts[4], -PITCH);
        assert_eq!(shifts[5], 0.0);
        assert_eq!(shifts[1], 0.0);
        assert_eq!(shifts[2], 120.0);
    }

    #[test]
    fn esc_cancels() {
        let mut ui = held();
        pointer(&mut ui, 100.0, 260.0);
        frame(&mut ui);
        key(&mut ui, Key::Escape, Mods::default());
        let (d, _) = frame(&mut ui);
        assert_eq!(d.dragging, None);
        release(&mut ui);
        assert_eq!(frame(&mut ui).0.dropped, None);
        advance(&mut ui, 300);
        assert_eq!(frame(&mut ui).1[2], 0.0);
    }

    #[test]
    fn autoscroll_near_bottom_edge() {
        assert_eq!(edge_speed(388.0, 0.0, 400.0), 675.0);
        assert_eq!(edge_speed(12.0, 0.0, 400.0), -675.0);
        assert_eq!(edge_speed(200.0, 0.0, 400.0), 0.0);
        assert_eq!(edge_speed(450.0, 0.0, 400.0), 900.0);
        let mut ui = held();
        pointer(&mut ui, 100.0, 388.0);
        advance(&mut ui, 80);
        frame(&mut ui);
        let before = ui.scroll_offset(crate::ui::id(LIST)).1;
        frame(&mut ui);
        let after = ui.scroll_offset(crate::ui::id(LIST)).1;
        // one 20 ms frame at 675 px/s
        assert!((after - before - 13.5).abs() < 0.5, "{before} -> {after}");
    }

    #[test]
    fn same_place_drop_is_none() {
        let mut ui = held();
        pointer(&mut ui, 100.0, 200.0);
        frame(&mut ui);
        pointer(&mut ui, 100.0, 141.0);
        release(&mut ui);
        assert_eq!(frame(&mut ui).0.dropped, None);
    }
}
