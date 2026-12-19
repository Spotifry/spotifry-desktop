//! All the timing of the full lyrics page as plain maths, so it can be tested and drawn from one clock.

use std::ops::RangeInclusive;

use sources::{LyricLine, LyricWord};

/// A line starts growing and sharpening this long before it is sung...
pub const FOCUS_LEAD_MS: i64 = 240;
/// ...and takes this long to get there.
pub const FOCUS_MS: i64 = 500;
/// The scroll waits this long after the line starts, so the first letter is lit before the page moves.
pub const SCROLL_DELAY_MS: i64 = 100;
/// Scroll travel time; the ease is cubic-bezier(.42, 0, .58, 1).
pub const TRAVEL_MS: i64 = 860;
/// Each lower line starts moving this long after the one above it.
pub const STAGGER_MS: i64 = 95;
/// Lines further than this from the one that moves first don't wait any longer.
pub const CHAIN_LINES: i64 = 6;
/// A change of more than this many lines (a seek, a skip) jumps instead of chaining.
pub const CHAIN_MAX_JUMP: i32 = 3;
/// A lit word stays raised this long after it ends, then settles.
pub const SETTLE_MS: i64 = 500;
pub const RISE_IN_MS: i64 = 250;
/// A line without word times lights over this long.
pub const LINE_LIGHT_MS: i64 = 300;

pub fn smooth01(x: f32) -> f32 {
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Where the page's focus is, in lines: -1 before the first line, then 0, 1, 2... as each line's turn comes up.
pub fn focus_position(starts: &[i64], pos: i64) -> f32 {
    let tail = FOCUS_MS - FOCUS_LEAD_MS;
    let lo = starts.partition_point(|s| s + tail <= pos);
    let mut c = lo as f32 - 1.0;
    for s in &starts[lo..] {
        if s - FOCUS_LEAD_MS >= pos {
            break;
        }
        c += smooth01((pos - (s - FOCUS_LEAD_MS)) as f32 / FOCUS_MS as f32);
    }
    c
}

/// How far the light has swept through a word; a word with no end time just switches on.
pub fn sweep_fraction(pos: i64, w: &LyricWord) -> f32 {
    if pos < w.start_ms {
        0.0
    } else if w.end_ms <= w.start_ms {
        1.0
    } else {
        ((pos - w.start_ms) as f32 / (w.end_ms - w.start_ms) as f32).clamp(0.0, 1.0)
    }
}

/// 0..1: the lit word lifts as it starts, stays up while sung and settles `SETTLE_MS` after it ends.
pub fn rise_fraction(pos: i64, w: &LyricWord) -> f32 {
    if pos < w.start_ms {
        return 0.0;
    }
    let up = smooth01((pos - w.start_ms) as f32 / RISE_IN_MS as f32);
    let down = smooth01((pos - w.end_ms.max(w.start_ms)) as f32 / SETTLE_MS as f32);
    up * (1.0 - down)
}

/// For each word, the range of words that make up the whole word it belongs to (syllables lift together).
pub fn whole_words(words: &[LyricWord]) -> Vec<RangeInclusive<usize>> {
    let mut out = Vec::with_capacity(words.len());
    let mut from = 0;
    for (k, w) in words.iter().enumerate() {
        if w.text.ends_with(' ') || k + 1 == words.len() {
            out.extend((from..=k).map(|_| from..=k));
            from = k + 1;
        }
    }
    out
}

/// A line with no word times lights as a whole, softly.
pub fn line_light(pos: i64, line: &LyricLine) -> f32 {
    smooth01((pos - line.at_ms) as f32 / LINE_LIGHT_MS as f32)
}

/// Whether a change from line `prev` to `now` scrolls as a chain; anything bigger (or the first) just jumps.
pub fn chains(prev: i32, now: i32) -> bool {
    prev >= 0 && (1..=CHAIN_MAX_JUMP).contains(&(now - prev).abs())
}

/// How long line `i` waits before it moves when the page goes from `prev` to `now`: the leading lines go first.
pub fn chain_delay_ms(i: i32, prev: i32, now: i32) -> i64 {
    let behind = if now >= prev { i - prev } else { prev - i };
    (behind as i64).clamp(0, CHAIN_LINES) * STAGGER_MS
}

/// Piecewise-linear lookup at x = 0, 1, 2, 3, 4, held past the ends; exact at the knots.
fn table(d: f32, ys: [f32; 5]) -> f32 {
    let d = d.abs().min(4.0);
    let k = (d.ceil() as usize).max(1);
    ys[k] - (ys[k] - ys[k - 1]) * (k as f32 - d)
}

/// Brightness of text not yet sung, `d` lines from the focus (either side).
pub fn unlit_alpha(d: f32) -> f32 {
    table(d, [0.78, 0.42, 0.30, 0.20, 0.14])
}

/// Brightness of sung text: full on the focus line, dimming away from it.
pub fn lit_alpha(d: f32) -> f32 {
    table(d, [1.0, 0.42, 0.30, 0.20, 0.14])
}

/// Blur in logical px: none on the focus line, more the further away.
pub fn blur_px(d: f32) -> f32 {
    table(d, [0.0, 0.6, 1.6, 3.0, 4.5])
}

/// The focus line is 10% bigger; it eases back as the focus moves on.
pub fn focus_scale(d: f32) -> f32 {
    1.0 + 0.1 * (1.0 - d.abs().min(1.0))
}

/// Where each word starts in the line's text (one extra entry at the end), or None when the words don't spell the line.
pub fn word_offsets(line: &LyricLine) -> Option<Vec<usize>> {
    if line.words.is_empty() {
        return None;
    }
    let full: String = line.words.iter().map(|w| w.text.as_str()).collect();
    let lead = full.len() - full.trim_start().len();
    if full.trim() != line.text {
        return None;
    }
    let mut at = 0usize;
    let mut out: Vec<usize> = line
        .words
        .iter()
        .map(|w| {
            let o = at.saturating_sub(lead).min(line.text.len());
            at += w.text.len();
            o
        })
        .collect();
    out.push(line.text.len());
    Some(out)
}
