//! The playlist grid's "focus pull" zoom: tiles spring from where they were to their new place and size, starting
//! from the pointer outwards, blurred and dimmed while they travel.

use engine::{El, Id, Ui, id, sub};

const STIFFNESS: f32 = 230.0;
const RATIO: f32 = 0.8;
const POP_STIFFNESS: f32 = 300.0;
const POP_RATIO: f32 = 0.85;
const POP_FROM: f32 = 0.82;
/// Seconds of stagger per pixel between a tile and the pointer.
const STAGGER: f32 = 0.00012;
const MAX_BLUR: f32 = 5.0;
const MAX_DIM: f32 = 0.25;
/// Past this the springs have landed, so the zoom is over.
const SETTLE: f32 = 2.0;

/// Where the tiles sit: columns of `w` wide tiles with a text line under each cover, in list coordinates.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Geo {
    pub cols: usize,
    pub w: f32,
    pub gap: f32,
    pub text: f32,
}

impl Geo {
    fn cell_h(&self) -> f32 {
        self.w + self.text
    }

    /// Left, top and width of tile n.
    fn slot(&self, n: usize) -> (f32, f32, f32) {
        let (col, row) = ((n % self.cols) as f32, (n / self.cols) as f32);
        (col * (self.w + self.gap), row * (self.cell_h() + self.gap), self.w)
    }
}

/// The scroll that keeps the content point under (mx, my) under the pointer after the tiles change from `old` to `new`.
fn anchor_scroll(old: Geo, new: Geo, count: usize, (mx, my): (f32, f32), scroll: f32) -> f32 {
    let rows = count.div_ceil(old.cols).max(1);
    let col = ((mx / (old.w + old.gap)).floor().max(0.0) as usize).min(old.cols - 1);
    let row = ((my / (old.cell_h() + old.gap)).floor().max(0.0) as usize).min(rows - 1);
    let n = (row * old.cols + col).min(count.saturating_sub(1));
    let (_, top, _) = old.slot(n);
    let fy = ((my - top) / old.cell_h()).clamp(0.0, 1.0);
    let (_, new_top, _) = new.slot(n);
    (new_top + fy * new.cell_h() - (my - scroll)).max(0.0)
}

/// Seconds before tile n starts to move: farther from the pointer starts later.
fn delay(old: Geo, n: usize, (mx, my): (f32, f32)) -> f32 {
    let (x, y, w) = old.slot(n);
    (x + w / 2.0 - mx).hypot(y + w / 2.0 - my) * STAGGER
}

struct Pass {
    old: Geo,
    /// How far the scroll moved, which the tiles' old places move with.
    shift: f32,
    mouse: (f32, f32),
}

#[derive(Default)]
pub struct GridZoom {
    tile: f32,
    geo: Geo,
    pass: Option<Pass>,
    t: f32,
    mouse: Option<(f32, f32)>,
}

fn spring_id(n: usize, k: u64) -> Id {
    sub(sub(id("playlist.grid.fx"), n as u64), k)
}

impl GridZoom {
    /// Once a frame before the tiles are built; true when they should animate.
    pub fn step(&mut self, ui: &mut Ui, tile: f32, geo: Geo, count: usize, scroll: Id, grid: Id) -> bool {
        let origin = ui.rect(grid).map(|r| (r.x, r.y));
        self.mouse = ui.pointer().zip(origin).map(|((px, py), (ox, oy))| (px - ox, py - oy));
        let old = std::mem::replace(&mut self.geo, geo);
        let changed = self.tile != tile && old.cols > 0 && old != geo;
        self.tile = tile;
        if changed && let (Some(o), Some(view)) = (origin, ui.rect(scroll)) {
            let mouse = self
                .mouse
                .unwrap_or((view.x + view.w / 2.0 - o.0, view.y + view.h / 2.0 - o.1));
            let was = ui.scroll_offset(scroll).1;
            ui.scroll_to(scroll, anchor_scroll(old, geo, count, mouse, was), false);
            let shift = ui.scroll_offset(scroll).1 - was;
            // the tiles keep their place on screen while the list under them moves
            for n in 0..count {
                ui.shift_spring(spring_id(n, 1), shift);
            }
            self.pass = Some(Pass { old, shift, mouse });
            self.t = 0.0;
        }
        if ui.reduce_motion() {
            self.pass = None;
            return false;
        }
        self.t += ui.dt();
        if self.t > SETTLE {
            self.pass = None;
        }
        // the stagger wait moves nothing yet, but frames must keep coming
        if self.pass.is_some() {
            ui.keep_moving();
        }
        true
    }

    /// Tile n as laid out at its new place, moved and scaled to where its spring has it.
    pub fn tile<'a>(&self, ui: &mut Ui, n: usize, geo: Geo, el: El<'a>) -> El<'a> {
        let slot = geo.slot(n);
        // outside a zoom (a resize, a scroll) tiles sit still, but their springs stay alive for the next zoom
        if self.pass.is_none() {
            for (k, v) in [slot.0, slot.1, slot.2, 1.0].into_iter().enumerate() {
                ui.set_spring(spring_id(n, k as u64), v);
            }
            return el;
        }
        let entering = !ui.has_spring(spring_id(n, 1));
        let aim = match &self.pass {
            Some(p) if !entering && self.t < delay(p.old, n, p.mouse) => {
                let (x, y, w) = p.old.slot(n);
                (x, y + p.shift, w)
            }
            _ => slot,
        };
        let x = ui.spring(spring_id(n, 0), aim.0, STIFFNESS, RATIO);
        let y = ui.spring(spring_id(n, 1), aim.1, STIFFNESS, RATIO);
        let w = ui.spring(spring_id(n, 2), aim.2, STIFFNESS, RATIO).max(1.0);
        let pop = if entering {
            ui.spring_from(spring_id(n, 3), 0.0, 1.0, POP_STIFFNESS, POP_RATIO)
        } else {
            ui.spring(spring_id(n, 3), 1.0, POP_STIFFNESS, POP_RATIO)
        };
        // how far from where it is heading stands in for how fast it moves
        let far = (x - aim.0).hypot(y - aim.1) + 2.0 * (w - aim.2).abs();
        let near = self.mouse.map_or(0.5, |(mx, my)| {
            ((x + w / 2.0 - mx).hypot(y + w / 2.0 - my) / 520.0).min(1.0)
        });
        let blur = (far / 180.0).min(1.0) * (0.2 + 0.8 * near);
        let grow = POP_FROM + (1.0 - POP_FROM) * pop;
        let el = el
            .pivot(0.0, 0.0)
            .scale(w / slot.2 * grow)
            .translate(x - slot.0 + w * (1.0 - grow) / 2.0, y - slot.1 + w * (1.0 - grow) / 2.0)
            .opacity(pop.clamp(0.0, 1.0) * (1.0 - MAX_DIM * blur));
        if blur * MAX_BLUR > 0.15 {
            el.blur(blur * MAX_BLUR)
        } else {
            el
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geo(cols: usize, w: f32) -> Geo {
        Geo {
            cols,
            w,
            gap: 10.0,
            text: 40.0,
        }
    }

    #[test]
    fn farther_tiles_start_later() {
        let g = geo(4, 100.0);
        assert!(delay(g, 0, (50.0, 50.0)) < 1e-6);
        assert!(delay(g, 3, (50.0, 50.0)) > delay(g, 1, (50.0, 50.0)));
    }

    #[test]
    fn the_point_under_the_pointer_stays_under_it() {
        let (old, new) = (geo(4, 100.0), geo(2, 200.0));
        // pointer at the top of tile 5 (row 1, col 1), 30 px below the top of the view that is scrolled 300
        let (_, top, _) = old.slot(5);
        let at = (120.0, top + 20.0);
        let scroll = anchor_scroll(old, new, 40, at, top + 20.0 - 30.0);
        let (_, new_top, _) = new.slot(5);
        // 20 px into a 140 px cell is a seventh of the way down; the new cell is 240 px
        assert!((scroll - (new_top + 20.0 / 140.0 * 240.0 - 30.0)).abs() < 0.01);
    }
}
