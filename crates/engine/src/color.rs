use crate::Color;

const DARK_INK: Color = Color::hex(0x0C0D10);

/// Hue 0..360, saturation and value 0..1.
pub fn hsv(c: Color) -> (f32, f32, f32) {
    let (r, g, b) = (c.r, c.g, c.b);
    let max = r.max(g).max(b);
    let d = max - r.min(g).min(b);
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * (((g - b) / d) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    ((h + 360.0) % 360.0, if max == 0.0 { 0.0 } else { d / max }, max)
}

pub fn from_hsv(h: f32, s: f32, v: f32) -> Color {
    let h = h.rem_euclid(360.0) / 60.0;
    let f = h - h.floor();
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    let (r, g, b) = match h as u32 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    Color::rgba(r, g, b, 1.0)
}

/// WCAG relative luminance.
pub fn luminance(c: Color) -> f32 {
    let lin = |x: f32| {
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
}

pub fn contrast(a: Color, b: Color) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// The picked colour, brightened (then desaturated) until it reads at 4.5:1 on the dark ink.
pub fn readable_accent(picked: Color) -> Color {
    let (h, mut s, mut v) = hsv(picked);
    let mut c = picked;
    for _ in 0..60 {
        if contrast(c, DARK_INK) >= 4.5 {
            break;
        }
        if v < 1.0 {
            v = (v + 0.03).min(1.0);
        } else {
            s = (s - 0.03).max(0.0);
        }
        c = from_hsv(h, s, v);
    }
    c
}

/// 32 x 32 nearest samples of an RGBA image.
pub fn sample_grid(width: u32, height: u32, rgba: &[u8]) -> Vec<[u8; 3]> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return Vec::new();
    }
    (0..1024)
        .map(|i| {
            let at = ((i / 32 * h / 32) * w + (i % 32) * w / 32) * 4;
            [rgba[at], rgba[at + 1], rgba[at + 2]]
        })
        .collect()
}

/// The biggest hue group among the colourful pixels; None when nothing colourful is left.
pub fn dominant_color(pixels: &[[u8; 3]]) -> Option<Color> {
    let mut groups = [[0u64; 4]; 12]; // r, g, b, count per 30 degree bucket
    for p in pixels {
        let [r, g, b] = p.map(|c| c as f32 / 255.0);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        if max < 0.15 || min > 0.9 || (max - min) / max < 0.25 {
            continue;
        }
        let h = hsv(Color::rgba(r, g, b, 1.0)).0;
        let slot = &mut groups[((h / 30.0) as usize).min(11)];
        for k in 0..3 {
            slot[k] += p[k] as u64;
        }
        slot[3] += 1;
    }
    let best = groups.iter().max_by_key(|g| g[3]).filter(|g| g[3] > 0)?;
    let [r, g, b] = [0, 1, 2].map(|k| (best[k] / best[3]) as u8);
    Some(Color::rgba8(r, g, b, 1.0))
}

/// The cover's average, a little more colourful, dark enough that white over it reads at 7:1.
pub fn average_tint(pixels: &[[u8; 3]]) -> Color {
    let n = pixels.len().max(1) as u64;
    let avg = [0, 1, 2].map(|k| (pixels.iter().map(|p| p[k] as u64).sum::<u64>() / n) as u8);
    let (h, mut s, _) = hsv(Color::rgba8(avg[0], avg[1], avg[2], 1.0));
    if s > 0.12 {
        s = (s * 1.3).clamp(0.3, 0.75);
    }
    let c = from_hsv(h, s, 0.45);
    // quantise like an 8-bit conversion with rounding
    let q = |x: f32| ((x * 255.0 + 0.5) as u8) as f32 / 255.0;
    let mut c = Color::rgba(q(c.r), q(c.g), q(c.b), 1.0);
    while 1.05 / (luminance(c) + 0.05) < 7.0 {
        c = c.lerp(Color::BLACK, 0.12);
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readable_accent_keeps_ember() {
        let ember = Color::hex(0xFF8A3D);
        assert_eq!(readable_accent(ember), ember);
    }

    #[test]
    fn readable_accent_lifts_dark_blue() {
        let blue = Color::hex(0x102060);
        let out = readable_accent(blue);
        assert!(contrast(out, DARK_INK) >= 4.5);
        assert!((hsv(out).0 - hsv(blue).0).abs() <= 1.0);
    }

    #[test]
    fn dominant_ignores_greys() {
        assert!(dominant_color(&[[128, 128, 128]; 100]).is_none());
    }

    #[test]
    fn dominant_picks_biggest_hue() {
        let mut px = vec![[220, 30, 30]; 600];
        px.extend(vec![[30, 30, 220]; 400]);
        assert_eq!(dominant_color(&px).unwrap().to_rgb8(), [220, 30, 30]);
    }

    #[test]
    fn average_tint_of_red() {
        let [r, g, b] = average_tint(&[[255, 0, 0]; 4]).to_rgb8();
        for (got, want) in [(r, 115), (g, 29), (b, 29)] {
            assert!((got as i32 - want).abs() <= 1, "{r} {g} {b}");
        }
    }

    #[test]
    fn average_tint_reads_at_7_to_1() {
        for px in [[255, 255, 255], [255, 255, 0], [0, 255, 0], [10, 10, 10], [0, 128, 255]] {
            assert!(contrast(average_tint(&[px; 4]), Color::WHITE) >= 7.0);
        }
    }

    #[test]
    fn average_tint_keeps_grey() {
        let [r, g, b] = average_tint(&[[200, 200, 200]; 4]).to_rgb8();
        assert!(r == g && g == b);
    }

    #[test]
    fn grid_is_1024_samples() {
        let (w, h) = (64usize, 32usize);
        let mut rgba = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let at = (y * w + x) * 4;
                rgba[at] = x as u8;
                rgba[at + 1] = y as u8;
            }
        }
        let grid = sample_grid(64, 32, &rgba);
        assert_eq!(grid.len(), 1024);
        // sample 33 is row (33/32)*32/32 = 1, column (33%32)*64/32 = 2
        assert_eq!(grid[33][..2], [2, 1]);
    }
}
