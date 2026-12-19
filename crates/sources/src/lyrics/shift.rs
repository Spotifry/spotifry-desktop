//! The listener's lyrics timing nudge.

pub const SHIFT_STEP_MS: i32 = 100;
pub const LYRICS_SHIFT_MAX: i32 = 5_000;

/// `ms` moved by `by`, kept within `LYRICS_SHIFT_MAX` either way.
pub fn nudge_shift(ms: i32, by: i32) -> i32 {
    (ms + by).clamp(-LYRICS_SHIFT_MAX, LYRICS_SHIFT_MAX)
}

/// "Lyrics on time", "Lyrics 0.3 s earlier", "Lyrics 1.2 s later".
pub fn shift_label(ms: i32) -> String {
    if ms == 0 {
        return "Lyrics on time".into();
    }
    let way = if ms > 0 { "earlier" } else { "later" };
    format!("Lyrics {:.1} s {way}", f64::from(ms.abs()) / 1000.0)
}
