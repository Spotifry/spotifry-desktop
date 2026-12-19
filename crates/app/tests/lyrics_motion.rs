use app::pages::lyrics_motion::*;
use sources::{LyricLine, LyricWord};

fn word(a: i64, b: i64) -> LyricWord {
    LyricWord {
        start_ms: a,
        end_ms: b,
        text: "x".into(),
    }
}
fn w(t: &str) -> LyricWord {
    LyricWord {
        start_ms: 0,
        end_ms: 0,
        text: t.into(),
    }
}
fn line(text: &str, words: &[&str]) -> LyricLine {
    LyricLine {
        at_ms: 0,
        text: text.into(),
        words: words.iter().map(|t| w(t)).collect(),
    }
}
fn line_at(at: i64) -> LyricLine {
    LyricLine::line(at, "x")
}

#[test]
fn focus() {
    assert_eq!(focus_position(&[1000, 3000], 0), -1.0);
    assert!((focus_position(&[1000, 3000], 1000) + 0.529984).abs() < 1e-5);
    assert_eq!(focus_position(&[1000, 3000], 2000), 0.0);
    assert_eq!(focus_position(&[1000, 3000], 9000), 1.0);
}
#[test]
fn sweep() {
    let w = word(1000, 2000);
    assert_eq!(sweep_fraction(500, &w), 0.0);
    assert_eq!(sweep_fraction(1500, &w), 0.5);
    assert_eq!(sweep_fraction(2500, &w), 1.0);
    assert_eq!(sweep_fraction(1000, &word(1000, 1000)), 1.0);
}
#[test]
fn rise() {
    let w = word(1000, 2000);
    assert_eq!(rise_fraction(999, &w), 0.0);
    assert_eq!(rise_fraction(1125, &w), 0.5);
    assert_eq!(rise_fraction(2250, &w), 0.5);
}
#[test]
fn whole() {
    assert_eq!(whole_words(&[w("e"), w("sok "), w("x")]), vec![0..=1, 0..=1, 2..=2]);
}
#[test]
fn chain_rules() {
    assert!(!chains(-1, 0));
    assert!(chains(2, 3));
    assert!(chains(5, 2));
    assert!(!chains(2, 6));
    assert!(!chains(5, 5));
    assert_eq!(chain_delay_ms(5, 2, 3), 285);
    assert_eq!(chain_delay_ms(20, 2, 3), 570);
    assert_eq!(chain_delay_ms(0, 5, 4), 475);
}
#[test]
fn depth() {
    assert_eq!(unlit_alpha(0.0), 0.78);
    assert_eq!(unlit_alpha(1.0), 0.42);
    assert_eq!(unlit_alpha(9.0), 0.14);
    assert_eq!(unlit_alpha(-2.0), 0.30);
    assert_eq!(lit_alpha(0.0), 1.0);
    assert_eq!(lit_alpha(-1.0), 0.42);
    assert!((unlit_alpha(0.5) - 0.60).abs() < 1e-6);
    assert_eq!(blur_px(0.0), 0.0);
    assert_eq!(blur_px(1.0), 0.6);
    assert_eq!(blur_px(-3.0), 3.0);
    assert_eq!(blur_px(7.0), 4.5);
    assert!((focus_scale(0.0) - 1.1).abs() < 1e-6);
    assert!((focus_scale(0.5) - 1.05).abs() < 1e-6);
    assert_eq!(focus_scale(2.0), 1.0);
}
#[test]
fn offsets() {
    assert_eq!(
        word_offsets(&line("Hello world", &["Hello ", "world"])),
        Some(vec![0, 6, 11])
    );
    assert_eq!(word_offsets(&line("Hello", &["Help"])), None);
    assert_eq!(word_offsets(&line("Hi", &[" Hi"])), Some(vec![0, 2]));
    assert_eq!(word_offsets(&line("Hi", &[])), None);
}
#[test]
fn line_light_half() {
    assert_eq!(line_light(1150, &line_at(1000)), 0.5);
}
