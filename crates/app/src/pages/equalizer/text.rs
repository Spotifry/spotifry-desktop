//! Equalizer labels and small maths, shared by the page, the compact tab and the sound path.

use audio::autoeq::AUTOEQ_PREFIX;
use audio::eq::EQ_MAX_MB;

pub fn hz_label(hz: f64) -> String {
    let n = hz.round() as i64;
    if n < 1000 {
        n.to_string()
    } else {
        format!("{}k", trim_zero(n as f64 / 1000.0))
    }
}

pub fn hz_text(hz: i32) -> String {
    if hz < 1000 {
        format!("{hz} Hz")
    } else {
        format!("{} kHz", trim_zero(hz as f64 / 1000.0))
    }
}

fn trim_zero(v: f64) -> String {
    format!("{v:.1}").trim_end_matches(".0").to_string()
}

pub fn db_text(mb: i32) -> String {
    let sign = match mb.signum() {
        1 => "+",
        -1 => "−",
        _ => "",
    };
    format!("{sign}{}", trim_zero(mb.abs() as f64 / 100.0))
}

/// The level in millibels for a y on the plot, snapped to 50 and clamped.
pub fn mb_at(y: f64, top: f64, bottom: f64) -> i32 {
    let mb = EQ_MAX_MB as f64 - (y - top) / (bottom - top) * (2 * EQ_MAX_MB) as f64;
    (((mb / 50.0).round() as i32) * 50).clamp(-EQ_MAX_MB, EQ_MAX_MB)
}

/// Every band after `from_b` up to and including `to_b`, with levels laid on the line between the two ends.
pub fn sweep(from_b: usize, from_mb: i32, to_b: usize, to_mb: i32) -> Vec<(usize, i32)> {
    if from_b == to_b {
        return vec![(to_b, to_mb)];
    }
    let span = to_b as f64 - from_b as f64;
    let bands: Vec<usize> = if to_b > from_b {
        (from_b + 1..=to_b).collect()
    } else {
        (to_b..from_b).rev().collect()
    };
    bands
        .into_iter()
        .map(|b| {
            let t = (b as f64 - from_b as f64) / span;
            let mb = from_mb as f64 + (to_mb - from_mb) as f64 * t;
            (b, ((mb / 50.0).round() as i32) * 50)
        })
        .collect()
}

pub fn header_status(on: bool, preset: Option<&str>, tuning_neutral: bool) -> String {
    if on {
        format!(
            "On · {}",
            preset.map_or("Custom", |p| p.strip_prefix(AUTOEQ_PREFIX).unwrap_or(p))
        )
    } else if !tuning_neutral {
        "Off · Tuning still works".into()
    } else {
        "Off".into()
    }
}

pub fn extra_chip(preset: Option<&str>) -> Option<&'static str> {
    match preset {
        None => Some("Custom"),
        Some(p) if p.starts_with(AUTOEQ_PREFIX) => Some("Headphone"),
        _ => None,
    }
}

pub fn back_label(preset: Option<&str>) -> String {
    preset.map_or("Reset bands".into(), |p| format!("Back to {p}"))
}

pub fn balance_text(b: i32) -> String {
    match b.signum() {
        0 => "Centre".into(),
        -1 => format!("Left {}%", -b),
        _ => format!("Right {b}%"),
    }
}

pub fn width_text(w: i32) -> String {
    if w == 0 { "Mono".into() } else { format!("{w}%") }
}

pub fn tune_db(v: i32) -> String {
    match v.signum() {
        1 => format!("+{v} dB"),
        -1 => format!("−{} dB", -v),
        _ => "0 dB".into(),
    }
}

pub fn high_pass_from(v: f64) -> i32 {
    if v < 20.0 { 0 } else { v.round() as i32 }
}

pub fn low_pass_from(v: f64) -> i32 {
    if v >= 19_900.0 {
        0
    } else {
        ((v / 50.0).round() as i32) * 50
    }
}

pub fn filter_text(hz: i32) -> String {
    if hz == 0 { "Off".into() } else { format!("{hz} Hz") }
}

/// Where the low-pass handle sits on its slider; off is the far end.
pub fn low_pass_pos(hz: i32) -> f64 {
    if hz == 0 { 20_000.0 } else { hz as f64 }
}

pub fn q_word(q: f64) -> &'static str {
    if q < 0.8 {
        "Wide"
    } else if q > 2.5 {
        "Narrow"
    } else {
        "Medium"
    }
}

pub fn correction_label(before_saved: bool, eq_on: bool) -> &'static str {
    if before_saved {
        "Back to my curve"
    } else if eq_on {
        "Turn off correction"
    } else {
        "Remove correction"
    }
}

/// The plot's x for a frequency: 20 Hz to 20 kHz on a log scale.
pub fn plot_x(hz: f64, left: f64, right: f64) -> f64 {
    left + (hz / 20.0).log10() / 1000f64.log10() * (right - left)
}

/// The plot's y for a level in millibels.
pub fn plot_y(mb: f64, top: f64, bottom: f64) -> f64 {
    top + (EQ_MAX_MB as f64 - mb) / (2 * EQ_MAX_MB) as f64 * (bottom - top)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hz() {
        assert_eq!(hz_label(31.25), "31");
        assert_eq!(hz_label(1000.0), "1k");
        assert_eq!(hz_label(1500.0), "1.5k");
        assert_eq!(hz_label(16000.0), "16k");
        assert_eq!(hz_text(250), "250 Hz");
        assert_eq!(hz_text(1000), "1 kHz");
        assert_eq!(hz_text(1500), "1.5 kHz");
        assert_eq!(hz_text(12000), "12 kHz");
    }
    #[test]
    fn db() {
        assert_eq!(db_text(400), "+4");
        assert_eq!(db_text(-200), "−2");
        assert_eq!(db_text(150), "+1.5");
        assert_eq!(db_text(0), "0");
    }
    #[test]
    fn snap() {
        assert_eq!(mb_at(0.0, 0.0, 240.0), 1200);
        assert_eq!(mb_at(240.0, 0.0, 240.0), -1200);
        assert_eq!(mb_at(120.0, 0.0, 240.0), 0);
        assert_eq!(mb_at(119.0, 0.0, 240.0), 0);
        assert_eq!(mb_at(-50.0, 0.0, 240.0), 1200);
        assert_eq!(mb_at(114.0, 0.0, 240.0), 50);
    }
    #[test]
    fn sweeps() {
        assert_eq!(sweep(0, 0, 3, 300), vec![(1, 100), (2, 200), (3, 300)]);
        assert_eq!(sweep(3, 300, 0, 0), vec![(2, 200), (1, 100), (0, 0)]);
        assert_eq!(sweep(4, 0, 4, 250), vec![(4, 250)]);
    }
    #[test]
    fn status() {
        assert_eq!(header_status(true, Some("Normal"), true), "On · Normal");
        assert_eq!(header_status(true, Some("AutoEq: HD 600"), true), "On · HD 600");
        assert_eq!(header_status(false, None, false), "Off · Tuning still works");
        assert_eq!(header_status(false, None, true), "Off");
    }
    #[test]
    fn extra_chip_cases() {
        assert_eq!(extra_chip(Some("Rock")), None);
        assert_eq!(extra_chip(None), Some("Custom"));
        assert_eq!(extra_chip(Some("AutoEq: HD 600")), Some("Headphone"));
    }
    #[test]
    fn back_to() {
        assert_eq!(back_label(Some("Rock")), "Back to Rock");
        assert_eq!(back_label(None), "Reset bands");
    }
    #[test]
    fn tuning_words() {
        assert_eq!(balance_text(0), "Centre");
        assert_eq!(balance_text(-20), "Left 20%");
        assert_eq!(balance_text(35), "Right 35%");
        assert_eq!(width_text(0), "Mono");
        assert_eq!(width_text(125), "125%");
        assert_eq!(tune_db(3), "+3 dB");
        assert_eq!(tune_db(-2), "−2 dB");
        assert_eq!(tune_db(0), "0 dB");
    }
    #[test]
    fn filters() {
        assert_eq!(high_pass_from(19.0), 0);
        assert_eq!(high_pass_from(80.4), 80);
        assert_eq!(low_pass_from(19_950.0), 0);
        assert_eq!(low_pass_from(8_030.0), 8_050);
        assert_eq!(filter_text(0), "Off");
        assert_eq!(filter_text(80), "80 Hz");
        assert_eq!(low_pass_pos(0), 20_000.0);
    }
    #[test]
    fn widths() {
        assert_eq!(q_word(0.7), "Wide");
        assert_eq!(q_word(1.0), "Medium");
        assert_eq!(q_word(3.0), "Narrow");
    }
    #[test]
    fn correction_action() {
        assert_eq!(correction_label(true, true), "Back to my curve");
        assert_eq!(correction_label(false, true), "Turn off correction");
        assert_eq!(correction_label(false, false), "Remove correction");
    }
    #[test]
    fn plot_maps() {
        assert!((plot_x(20.0, 10.0, 110.0) - 10.0).abs() < 1e-9);
        assert!((plot_x(20_000.0, 10.0, 110.0) - 110.0).abs() < 1e-9);
        assert_eq!(plot_y(1200.0, 0.0, 240.0), 0.0);
        assert_eq!(plot_y(-1200.0, 0.0, 240.0), 240.0);
    }
}
