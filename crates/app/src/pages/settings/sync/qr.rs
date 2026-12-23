//! A QR code: bytes, error correction L, in the smallest size that fits.

use engine::{Color, El, Rect, Role, paint};

/// Light squares around the code, which cameras need to find it.
const MARGIN: usize = 4;

const CHECK_BYTES: [usize; 40] = [
    7, 10, 15, 20, 26, 18, 20, 24, 30, 18, 20, 24, 26, 30, 22, 24, 28, 30, 28, 28, 28, 28, 30, 30, 26, 28, 30, 30, 30,
    30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30,
];
const BLOCKS: [usize; 40] = [
    1, 1, 1, 1, 1, 2, 2, 2, 2, 4, 4, 4, 4, 4, 6, 6, 6, 6, 7, 8, 8, 9, 9, 10, 12, 12, 12, 13, 14, 15, 16, 17, 18, 19,
    19, 20, 21, 22, 24, 25,
];

struct Qr {
    size: usize,
    dark: Vec<bool>,
    /// Finders, timing, alignment, format and version: not for data.
    fixed: Vec<bool>,
}

/// Data and check bytes of a version together.
fn capacity(version: usize) -> usize {
    let mut squares = (16 * version + 128) * version + 64;
    if version >= 2 {
        let marks = version / 7 + 2;
        squares -= (25 * marks - 10) * marks - 55;
    }
    if version >= 7 {
        squares -= 36;
    }
    squares / 8
}

/// A product in the field of 256 elements the check bytes are worked out in.
fn times(a: u8, b: u8) -> u8 {
    (0..8).rev().fold(0u8, |z, i| {
        let doubled = (z << 1) ^ if z & 0x80 != 0 { 0x1D } else { 0 };
        doubled ^ if b >> i & 1 == 1 { a } else { 0 }
    })
}

fn divisor(len: usize) -> Vec<u8> {
    let mut out = vec![0; len];
    out[len - 1] = 1;
    let mut root = 1;
    for _ in 0..len {
        for i in 0..len {
            out[i] = times(out[i], root) ^ out.get(i + 1).copied().unwrap_or(0);
        }
        root = times(root, 2);
    }
    out
}

fn check_bytes(data: &[u8], divisor: &[u8]) -> Vec<u8> {
    let mut rest = vec![0; divisor.len()];
    for b in data {
        let factor = b ^ rest.remove(0);
        rest.push(0);
        for (r, d) in rest.iter_mut().zip(divisor) {
            *r ^= times(*d, factor);
        }
    }
    rest
}

/// The version and its data bytes, filled up; `None` when the text is too long for any.
fn data(text: &str) -> Option<(usize, Vec<u8>)> {
    let version = (1..=40).find(|v| {
        let count = if *v < 10 { 1 } else { 2 };
        // half a byte says "bytes", another half ends them
        text.len() + count < capacity(*v) - CHECK_BYTES[v - 1] * BLOCKS[v - 1]
    })?;
    let mut nibbles = vec![4];
    let count = if version < 10 { 2 } else { 4 };
    nibbles.extend((0..count).rev().map(|i| (text.len() >> (4 * i)) as u8 & 15));
    nibbles.extend(text.bytes().flat_map(|b| [b >> 4, b & 15]));
    nibbles.push(0);
    let mut out: Vec<u8> = nibbles.chunks(2).map(|n| n[0] << 4 | n[1]).collect();
    let room = capacity(version) - CHECK_BYTES[version - 1] * BLOCKS[version - 1];
    out.extend([0xEC, 0x11].into_iter().cycle().take(room - out.len()));
    Some((version, out))
}

/// The bytes in the order they are drawn: a first byte of every block, a second one, and the check bytes the same way.
fn in_blocks(version: usize, data: &[u8]) -> Vec<u8> {
    let (blocks, check) = (BLOCKS[version - 1], CHECK_BYTES[version - 1]);
    let (all, divisor) = (capacity(version), divisor(check));
    let (short, long) = (all / blocks - check, all % blocks);
    let mut left = data;
    let parts: Vec<(&[u8], Vec<u8>)> = (0..blocks)
        .map(|i| {
            let (part, rest) = left.split_at(short + usize::from(i >= blocks - long));
            left = rest;
            (part, check_bytes(part, &divisor))
        })
        .collect();
    let mut out = Vec::with_capacity(all);
    for i in 0..=short {
        out.extend(parts.iter().filter_map(|(d, _)| d.get(i)));
    }
    for i in 0..check {
        out.extend(parts.iter().map(|(_, c)| c[i]));
    }
    out
}

impl Qr {
    fn new(text: &str) -> Option<Qr> {
        let (version, data) = data(text)?;
        let size = version * 4 + 17;
        let mut qr = Qr {
            size,
            dark: vec![false; size * size],
            fixed: vec![false; size * size],
        };
        qr.draw_fixed(version);
        qr.draw_data(&in_blocks(version, &data));
        Some(qr)
    }

    fn is_dark(&self, x: usize, y: usize) -> bool {
        self.dark[y * self.size + x]
    }

    fn fix(&mut self, x: usize, y: usize, dark: bool) {
        self.dark[y * self.size + x] = dark;
        self.fixed[y * self.size + x] = true;
    }

    /// Rings around a point, light at the distances in `light`.
    fn rings(&mut self, (cx, cy): (usize, usize), reach: usize, light: &[usize]) {
        for y in cy.saturating_sub(reach)..=(cy + reach).min(self.size - 1) {
            for x in cx.saturating_sub(reach)..=(cx + reach).min(self.size - 1) {
                let away = x.abs_diff(cx).max(y.abs_diff(cy));
                self.fix(x, y, !light.contains(&away));
            }
        }
    }

    fn draw_fixed(&mut self, version: usize) {
        let size = self.size;
        for i in 0..size {
            self.fix(6, i, i % 2 == 0);
            self.fix(i, 6, i % 2 == 0);
        }
        for at in [(3, 3), (size - 4, 3), (3, size - 4)] {
            self.rings(at, 4, &[2, 4]);
        }
        if version >= 2 {
            let marks = version / 7 + 2;
            let step = (version * 8 + marks * 3 + 5) / (marks * 4 - 4) * 2;
            let places: Vec<usize> = std::iter::once(6)
                .chain((0..marks - 1).rev().map(|i| size - 7 - i * step))
                .collect();
            for (i, x) in places.iter().enumerate() {
                for (j, y) in places.iter().enumerate() {
                    let on_finder = [(0, 0), (0, marks - 1), (marks - 1, 0)].contains(&(i, j));
                    if !on_finder {
                        self.rings((*x, *y), 2, &[1]);
                    }
                }
            }
        }
        // shortcut: always mask 2, because the text is mostly random letters; weigh all 8 if other text comes here
        const LEVEL_AND_MASK: u32 = 0b01_010;
        let rest = (0..10).fold(LEVEL_AND_MASK, |r, _| (r << 1) ^ ((r >> 9) * 0x537));
        let format = (LEVEL_AND_MASK << 10 | rest) ^ 0x5412;
        for i in 0..15 {
            let on = format >> i & 1 == 1;
            let (x, y) = match i {
                0..=5 => (8, i),
                6 | 7 => (8, i + 1),
                8 => (7, 8),
                _ => (14 - i, 8),
            };
            self.fix(x, y, on);
            let (x, y) = if i < 8 { (size - 1 - i, 8) } else { (8, size - 15 + i) };
            self.fix(x, y, on);
        }
        self.fix(8, size - 8, true);
        if version >= 7 {
            let v = version as u32;
            let rest = (0..12).fold(v, |r, _| (r << 1) ^ ((r >> 11) * 0x1F25));
            let bits = v << 12 | rest;
            for i in 0..18 {
                let (a, b, on) = (size - 11 + i % 3, i / 3, bits >> i & 1 == 1);
                self.fix(a, b, on);
                self.fix(b, a, on);
            }
        }
    }

    /// Two columns at a time from the right, up and down in turn.
    fn draw_data(&mut self, bytes: &[u8]) {
        let mut bits = bytes.iter().flat_map(|b| (0..8).rev().map(move |i| b >> i & 1 == 1));
        let size = self.size;
        let rights = (1..size).rev().step_by(2).map(|r| if r <= 6 { r - 1 } else { r });
        for (n, right) in rights.enumerate() {
            for down in 0..size {
                let y = if n % 2 == 0 { size - 1 - down } else { down };
                for x in [right, right - 1] {
                    if !self.fixed[y * size + x] {
                        self.dark[y * size + x] = bits.next().unwrap_or(false) ^ (x % 3 == 0);
                    }
                }
            }
        }
    }
}

/// The code of `text`, black on white in every theme, at most `room` wide.
pub fn picture(text: &str, room: f32) -> El<'static> {
    let Some(qr) = Qr::new(text) else {
        log::warn!("sync: the text is too long for a QR code");
        return engine::div();
    };
    let across = qr.size + 2 * MARGIN;
    let side = (room / across as f32).floor().max(2.0) * across as f32;
    paint(move |p, r| {
        p.scene.fill(r, 10.0, Color::WHITE);
        // on whole screen pixels, or light lines show between the squares
        let scale = p.scene.scale();
        let edge = |from: f32, i: usize| ((from + r.w * (i + MARGIN) as f32 / across as f32) * scale).round() / scale;
        for y in 0..qr.size {
            let (top, bottom) = (edge(r.y, y), edge(r.y, y + 1));
            let mut x = 0;
            while x < qr.size {
                let from = x;
                while x < qr.size && qr.is_dark(x, y) {
                    x += 1;
                }
                if x > from {
                    let (left, right) = (edge(r.x, from), edge(r.x, x));
                    let run = Rect::new(left, top, right - left, bottom - top);
                    p.scene.fill(run, 0.0, Color::BLACK);
                }
                x += 1;
            }
        }
    })
    .size(side, side)
    .no_shrink()
    .role(Role::Image)
    .label("QR code for pairing")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Made with `qrencode -8 -l L -m 0`, which picked mask 2 for these texts.
    #[test]
    fn the_same_as_another_encoder() {
        for file in [
            include_str!("../../../../tests/fixtures/qr_v6.txt"),
            include_str!("../../../../tests/fixtures/qr_v8.txt"),
            include_str!("../../../../tests/fixtures/qr_v14.txt"),
        ] {
            let (text, squares) = file.split_once('\n').unwrap();
            let qr = Qr::new(text).unwrap();
            let drawn: String = (0..qr.size)
                .map(|y| {
                    let row: String = (0..qr.size).map(|x| if qr.is_dark(x, y) { '#' } else { '.' }).collect();
                    row + "\n"
                })
                .collect();
            assert_eq!(drawn, squares, "{text}");
        }
    }

    #[test]
    fn a_text_that_is_too_long_has_no_code() {
        assert_eq!(Qr::new(&"a".repeat(2953)).unwrap().size, 177);
        assert!(Qr::new(&"a".repeat(2954)).is_none());
    }

    #[test]
    fn black_on_white_with_its_margin_in_every_accent() {
        use crate::pages::accent::AccentChoice::*;
        let Some(mut h) = engine::testing::headless() else {
            eprintln!("skipped: no GPU adapter");
            return;
        };
        let text = include_str!("../../../../tests/fixtures/qr_v6.txt")
            .lines()
            .next()
            .unwrap();
        let qr = Qr::new(text).unwrap();
        let across = qr.size + 2 * MARGIN;
        for accent in [Ember, Blue, Golden, Chili] {
            let accent = accent.color();
            h.ui.set_theme(engine::Theme {
                accent,
                ..Default::default()
            });
            let side = 264 / across * across;
            let img = h.frame(side as u32, side as u32, 1.0, |_| picture(text, 264.0));
            for (y, x) in (0..across).flat_map(|y| (0..across).map(move |x| (y, x))) {
                // the rounded corners
                if [x, y].iter().all(|i| *i < 2 || *i >= across - 2) {
                    continue;
                }
                let inside = |i: usize| (MARGIN..MARGIN + qr.size).contains(&i);
                let dark = inside(x) && inside(y) && qr.is_dark(x - MARGIN, y - MARGIN);
                let at = |i: usize| ((2 * i + 1) * side / across / 2) as u32;
                let want = if dark { 0 } else { 255 };
                assert_eq!(img.get_pixel(at(x), at(y)).0[..3], [want; 3], "square {x}, {y}");
            }
        }
    }
}
