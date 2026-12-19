// vector paths, rasterised with tiny-skia into the mask atlas so they tint and batch like text

use crate::gfx::{Color, Rect, Scene};
use crate::text::TextSystem;
use resvg::tiny_skia;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Cmd {
    Move(f32, f32),
    Line(f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathStyle {
    Fill,
    // dash is (on, off) in logical units
    Stroke {
        width: f32,
        dash: Option<(f32, f32)>,
        round: bool,
    },
}

// points in logical units
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    cmds: Vec<Cmd>,
}

impl Path {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn move_to(&mut self, x: f32, y: f32) {
        self.cmds.push(Cmd::Move(x, y));
    }

    pub fn line_to(&mut self, x: f32, y: f32) {
        self.cmds.push(Cmd::Line(x, y));
    }

    pub fn cubic_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.cmds.push(Cmd::Cubic(x1, y1, x2, y2, x, y));
    }

    pub fn close(&mut self) {
        self.cmds.push(Cmd::Close);
    }

    pub fn rounded_rect(rect: Rect, radius: f32) -> Self {
        // a cubic quarter circle's handle length
        const K: f32 = 0.552_284_8;
        let r = radius.min(rect.w * 0.5).min(rect.h * 0.5).max(0.0);
        let (l, t, rt, b) = (rect.x, rect.y, rect.x + rect.w, rect.y + rect.h);
        let h = r * K;
        let mut p = Self::new();
        p.move_to(l + r, t);
        p.line_to(rt - r, t);
        p.cubic_to(rt - r + h, t, rt, t + r - h, rt, t + r);
        p.line_to(rt, b - r);
        p.cubic_to(rt, b - r + h, rt - r + h, b, rt - r, b);
        p.line_to(l + r, b);
        p.cubic_to(l + r - h, b, l, b - r + h, l, b - r);
        p.line_to(l, t + r);
        p.cubic_to(l, t + r - h, l + r - h, t, l + r, t);
        p.close();
        p
    }

    pub fn circle(cx: f32, cy: f32, r: f32) -> Self {
        Self::rounded_rect(Rect::new(cx - r, cy - r, r * 2.0, r * 2.0), r)
    }

    fn points(&self) -> impl Iterator<Item = (f32, f32)> + '_ {
        self.cmds
            .iter()
            .flat_map(|c| match *c {
                Cmd::Move(x, y) | Cmd::Line(x, y) => [Some((x, y)), None, None],
                Cmd::Cubic(a, b, c, d, e, f) => [Some((a, b)), Some((c, d)), Some((e, f))],
                Cmd::Close => [None; 3],
            })
            .flatten()
    }

    // what the picture is keyed by: the points in device pixels from the frame's corner at (ox, oy), to a quarter
    // pixel, plus the style and the scale; so an unchanged path costs nothing, and neither does one that only
    // moved, like a card's wave while the page scrolls (keyed by place, every scrolled frame filled the atlas)
    fn key(&self, style: PathStyle, scale: f32, (ox, oy): (f32, f32)) -> u64 {
        let x = |v: f32| ((v * scale - ox) * 4.0).round();
        let y = |v: f32| ((v * scale - oy) * 4.0).round();
        let mut nums: Vec<f32> = Vec::with_capacity(self.cmds.len() * 4 + 8);
        for c in &self.cmds {
            match *c {
                Cmd::Move(a, b) => nums.extend([0.0, x(a), y(b)]),
                Cmd::Line(a, b) => nums.extend([1.0, x(a), y(b)]),
                Cmd::Cubic(a, b, c, d, e, f) => nums.extend([2.0, x(a), y(b), x(c), y(d), x(e), y(f)]),
                Cmd::Close => nums.push(3.0),
            }
        }
        match style {
            PathStyle::Fill => nums.push(4.0),
            PathStyle::Stroke { width, dash, round } => {
                nums.extend([5.0, width, round as u8 as f32]);
                if let Some((on, off)) = dash {
                    nums.extend([6.0, on, off]);
                }
            }
        }
        nums.push(scale);
        nums.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, v| {
            (h ^ v.to_bits() as u64).wrapping_mul(0x100_0000_01b3)
        })
    }

    fn skia(&self, scale: f32, dx: f32, dy: f32) -> Option<tiny_skia::Path> {
        let mut b = tiny_skia::PathBuilder::new();
        let m = |x: f32, y: f32| (x * scale - dx, y * scale - dy);
        for c in &self.cmds {
            match *c {
                Cmd::Move(x, y) => {
                    let (x, y) = m(x, y);
                    b.move_to(x, y)
                }
                Cmd::Line(x, y) => {
                    let (x, y) = m(x, y);
                    b.line_to(x, y)
                }
                Cmd::Cubic(a, bb, c, d, e, f) => {
                    let ((a, bb), (c, d), (e, f)) = (m(a, bb), m(c, d), m(e, f));
                    b.cubic_to(a, bb, c, d, e, f)
                }
                Cmd::Close => b.close(),
            }
        }
        b.finish()
    }
}

// the box of whole physical pixels a path's picture covers: left, top, w, h
fn frame(path: &Path, style: PathStyle, scale: f32) -> Option<(f32, f32, u32, u32)> {
    let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
    for (x, y) in path.points() {
        lo = (lo.0.min(x * scale), lo.1.min(y * scale));
        hi = (hi.0.max(x * scale), hi.1.max(y * scale));
    }
    if lo.0 > hi.0 {
        return None;
    }
    // room for the stroke (and a miter) plus a pixel of feathering
    let pad = match style {
        PathStyle::Fill => 1.0,
        PathStyle::Stroke { width, .. } => width * scale * 1.5 + 1.0,
    };
    let (x0, y0) = ((lo.0 - pad).floor(), (lo.1 - pad).floor());
    Some((
        x0,
        y0,
        ((hi.0 + pad).ceil() - x0) as u32,
        ((hi.1 + pad).ceil() - y0) as u32,
    ))
}

// the coverage inside frame, one byte a pixel
fn rasterize(path: &Path, style: PathStyle, scale: f32, (x0, y0, w, h): (f32, f32, u32, u32)) -> Vec<u8> {
    let blank = || vec![0; (w * h) as usize];
    let (Some(skia), Some(mut pixmap)) = (path.skia(scale, x0, y0), tiny_skia::Pixmap::new(w.max(1), h.max(1))) else {
        return blank();
    };
    let mut paint = tiny_skia::Paint::default();
    paint.set_color_rgba8(255, 255, 255, 255);
    paint.anti_alias = true;
    let id = tiny_skia::Transform::identity();
    match style {
        PathStyle::Fill => pixmap.fill_path(&skia, &paint, tiny_skia::FillRule::Winding, id, None),
        PathStyle::Stroke { width, dash, round } => {
            let stroke = tiny_skia::Stroke {
                width: width * scale,
                line_cap: if round {
                    tiny_skia::LineCap::Round
                } else {
                    tiny_skia::LineCap::Butt
                },
                line_join: if round {
                    tiny_skia::LineJoin::Round
                } else {
                    tiny_skia::LineJoin::Miter
                },
                dash: dash.and_then(|(on, off)| tiny_skia::StrokeDash::new(vec![on * scale, off * scale], 0.0)),
                ..tiny_skia::Stroke::default()
            };
            pixmap.stroke_path(&skia, &paint, &stroke, id, None)
        }
    }
    pixmap.data().chunks(4).map(|p| p[3]).collect()
}

impl Scene {
    // draws path in color; the picture is made once per path, style and scale and then reused from the atlas
    pub fn path(&mut self, text: &mut TextSystem, path: &Path, style: PathStyle, color: Color) {
        let scale = self.scale();
        let Some(frame) = frame(path, style, scale) else { return };
        let slot = text.custom_mask(path.key(style, scale, (frame.0, frame.1)), frame.2, frame.3, || {
            rasterize(path, style, scale, frame)
        });
        if let Some(slot) = slot {
            self.mask(text, slot, frame.0, frame.1, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn dashed_box(scale: f32) -> Vec<u8> {
        let path = Path::rounded_rect(Rect::new(10.0, 10.0, 100.0, 100.0), 8.0);
        let style = PathStyle::Stroke {
            width: 1.5,
            dash: Some((4.0, 4.0)),
            round: false,
        };
        let f = frame(&path, style, scale).unwrap();
        // the row at y = 10.75, the middle of the top edge's stroke
        let row = ((10.75 * scale - f.1) as usize) * f.2 as usize;
        rasterize(&path, style, scale, f)[row..row + f.2 as usize].to_vec()
    }

    #[test]
    fn dashed_stroke_has_gaps() {
        let row = dashed_box(1.0);
        let flips = row.windows(2).filter(|w| (w[0] > 127) != (w[1] > 127)).count();
        assert!(flips >= 10, "{flips} flips in {row:?}");
    }

    #[test]
    fn path_key_changes_with_scale() {
        let p = Path::circle(5.0, 5.0, 4.0);
        assert_ne!(
            p.key(PathStyle::Fill, 1.0, (0.0, 0.0)),
            p.key(PathStyle::Fill, 2.0, (0.0, 0.0))
        );
        assert_ne!(
            p.key(PathStyle::Fill, 1.0, (0.0, 0.0)),
            Path::circle(5.0, 5.0, 4.5).key(PathStyle::Fill, 1.0, (0.0, 0.0))
        );
    }

    #[test]
    fn a_moved_path_keeps_its_key() {
        let key = |y: f32| {
            let p = Path::circle(20.0, y, 10.0);
            let f = frame(&p, PathStyle::Fill, 1.25).unwrap();
            p.key(PathStyle::Fill, 1.25, (f.0, f.1))
        };
        // scrolled by whole device pixels: same picture
        assert_eq!(key(20.0), key(20.0 + 8.0 / 1.25));
        assert_eq!(key(20.0), key(20.0 + 400.0 / 1.25));
    }

    #[test]
    fn same_path_reuses_its_slot() {
        let mut text = TextSystem::new_fast(Arc::new(|| {}));
        let mut scene = Scene::new();
        scene.begin(100.0, 100.0, 1.0);
        let p = Path::circle(20.0, 20.0, 10.0);
        scene.path(&mut text, &p, PathStyle::Fill, Color::WHITE);
        let after_first = text.uploads.len();
        assert!(after_first > 0);
        scene.path(&mut text, &p, PathStyle::Fill, Color::WHITE);
        assert_eq!(text.uploads.len(), after_first);
        assert_eq!(scene.quads.len(), 2);
    }
}
