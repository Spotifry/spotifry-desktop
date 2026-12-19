// where a point or a byte sits in laid out text: hit testing, carets and selection boxes, read from the cached layout

use super::{Laid, TextStyle, TextSystem};
use crate::gfx::Rect;
use std::ops::Range;

impl Laid {
    fn line_height(&self, line: usize) -> f32 {
        let top = self.lines[line].top;
        self.lines.get(line + 1).map_or(self.height, |next| next.top) - top
    }

    fn line_glyphs(&self, line: usize) -> impl Iterator<Item = &super::PlacedGlyph> {
        self.glyphs.iter().filter(move |g| g.line == line)
    }

    // the byte nearest the point, which is the edge of the glyph the point is closer to
    pub(crate) fn hit(&self, x: f32, y: f32) -> usize {
        let Some(line) = self
            .lines
            .iter()
            .rposition(|l| l.top <= y)
            .or((!self.lines.is_empty()).then_some(0))
        else {
            return 0;
        };
        let mut last = None;
        for g in self.line_glyphs(line) {
            if x < g.left + g.advance / 2.0 {
                return if g.rtl { g.end } else { g.start };
            }
            last = Some(g);
        }
        last.map_or(self.lines[line].start, |g| if g.rtl { g.start } else { g.end })
    }

    pub(crate) fn caret(&self, byte: usize) -> Rect {
        let inside = self.glyphs.iter().find(|g| g.start <= byte && byte < g.end);
        let (line, x) = match inside {
            Some(g) => (g.line, if g.rtl { g.left + g.advance } else { g.left }),
            // past the last glyph of its line: at that line's end
            None => {
                let Some(line) = self.lines.iter().rposition(|l| l.start <= byte && byte <= l.end) else {
                    return Rect::new(0.0, 0.0, 1.0, self.height);
                };
                let x = self
                    .line_glyphs(line)
                    .last()
                    .map_or(0.0, |g| if g.rtl { g.left } else { g.left + g.advance });
                (line, x)
            }
        };
        Rect::new(x, self.lines[line].top, 1.0, self.line_height(line))
    }

    pub(crate) fn selection(&self, range: Range<usize>) -> Vec<Rect> {
        (0..self.lines.len())
            .filter_map(|line| {
                let (mut x0, mut x1, mut any) = (f32::MAX, f32::MIN, false);
                for g in self
                    .line_glyphs(line)
                    .filter(|g| g.start < range.end && g.end > range.start)
                {
                    (x0, x1, any) = (x0.min(g.left), x1.max(g.left + g.advance), true);
                }
                any.then(|| Rect::new(x0, self.lines[line].top, x1 - x0, self.line_height(line)))
            })
            .collect()
    }
}

impl TextSystem {
    // the byte index nearest a point measured from the text's top-left
    pub fn hit(&mut self, s: &str, style: &TextStyle, x: f32, y: f32) -> usize {
        self.layout(s, style, 1.0).hit(x, y)
    }

    pub fn caret(&mut self, s: &str, style: &TextStyle, byte: usize) -> Rect {
        self.layout(s, style, 1.0).caret(byte)
    }

    // one box per line the range touches
    pub fn selection(&mut self, s: &str, style: &TextStyle, range: Range<usize>) -> Vec<Rect> {
        self.layout(s, style, 1.0).selection(range)
    }
}
