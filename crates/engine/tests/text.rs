// text shaping, ellipsis, tabular digits and hit testing, no gpu needed

use engine::text::{Align, Family, TextStyle, TextSystem};
use std::sync::Arc;

fn ts() -> TextSystem {
    TextSystem::new_fast(Arc::new(|| {}))
}

#[test]
fn tracking_adds_per_glyph() {
    let mut t = ts();
    let base = TextStyle::albert(15.0, 600);
    let a = t.measure("Spotifry", &base).0;
    let b = t.measure("Spotifry", &base.clone().tracking(0.1)).0;
    assert!((10.5..=12.5).contains(&(b - a)), "{}", b - a);
}

#[test]
fn bold_is_wider_than_regular() {
    let mut t = ts();
    let regular = t.measure("Albert Sans", &TextStyle::albert(20.0, 400)).0;
    let bold = t.measure("Albert Sans", &TextStyle::albert(20.0, 700)).0;
    assert!(bold > regular, "{bold} {regular}");
}

#[test]
fn ellipsis_fits_box() {
    let mut t = ts();
    let style = TextStyle::albert(14.0, 400).lines(1).wrap(50.0);
    let (w, _) = t.measure("A very long song title indeed", &style);
    assert!(w <= 50.0, "{w}");
    let laid = t.layout("A very long song title indeed", &style, 1.0);
    let dots = t.layout("…", &TextStyle::albert(14.0, 400), 1.0);
    assert_eq!(laid.glyphs.last().unwrap().key.glyph_id, dots.glyphs[0].key.glyph_id);
}

#[test]
fn wraps_to_lines() {
    let mut t = ts();
    let style = TextStyle::albert(14.0, 400).wrap(60.0);
    let (_, h) = t.measure("one two three four", &style);
    assert!(h > 2.0 * 14.0 * 1.25, "{h}");
}

#[test]
fn tabular_times_line_up() {
    let mut t = ts();
    let style = TextStyle::albert(13.0, 400).tabular();
    let a = t.measure("1:11", &style).0;
    let b = t.measure("4:44", &style).0;
    assert!((a - b).abs() < 0.01, "{a} {b}");
    let plain = TextStyle::albert(13.0, 400);
    assert!((t.measure("1:11", &plain).0 - t.measure("4:44", &plain).0).abs() > 0.01);
}

#[test]
fn caret_and_hit_round_trip() {
    let mut t = ts();
    let style = TextStyle::albert(17.0, 500);
    let s = "hello world";
    let c = t.caret(s, &style, 3);
    assert_eq!(t.hit(s, &style, c.x + 0.1, c.y + c.h / 2.0), 3);
    assert_eq!(t.hit(s, &style, 9999.0, 5.0), 11);
}

#[test]
fn selection_rects_cover_range() {
    let mut t = ts();
    let style = TextStyle::albert(17.0, 500);
    let rects = t.selection("hello world", &style, 0..5);
    assert_eq!(rects.len(), 1);
    assert_eq!(rects[0].x, 0.0);
    assert_eq!(rects[0].w, t.caret("hello world", &style, 5).x);
}

#[test]
fn glyph_origins_are_whole_device_pixels_at_150() {
    let mut t = ts();
    let style = TextStyle::albert(14.0, 500);
    let laid = t.layout("Whole pixels, please", &style, 1.5);
    assert!(!laid.glyphs.is_empty());
    for g in &laid.glyphs {
        // the key carries no sub-pixel offset, so the glyph lands exactly on the integer position
        assert_eq!(format!("{:?}", g.key.x_bin), "Zero");
        assert_eq!(format!("{:?}", g.key.y_bin), "Zero");
    }
}

#[test]
fn manrope_800_is_its_own_file() {
    let mut t = ts();
    let mut style = TextStyle::albert(20.0, 800);
    style.family = Family::Manrope;
    let laid = t.layout("Spotifry", &style, 1.0);
    let (name, weight) = t.face_of(&laid.glyphs[0]).unwrap();
    assert!(name.contains("Manrope"), "{name}");
    assert_eq!(weight, 800);
}

#[test]
fn rtl_follows_the_first_strong_character() {
    let t = ts();
    assert!(t.is_rtl("مرحبا"));
    assert!(!t.is_rtl("hello"));
    assert!(!t.is_rtl("123"));
}

#[test]
fn centred_text_is_still_one_line_per_paragraph() {
    let mut t = ts();
    let style = TextStyle::albert(14.0, 400).align(Align::Center).wrap(200.0);
    assert_eq!(t.layout("a\nb", &style, 1.0).lines.len(), 2);
    assert_eq!(t.hit("a\nb", &style, 0.0, 20.0), 2);
}

#[test]
fn normal_line_height_matches_the_browser() {
    // heights a browser gives these fonts at `line-height: normal` (home-d7 at 1280 x 800)
    let mut t = ts();
    for (style, h) in [
        (TextStyle::albert(12.0, 400), 14.0),
        (TextStyle::albert(13.0, 400), 15.0),
        (TextStyle::albert(14.0, 600), 17.0),
        (TextStyle::albert(17.0, 400), 20.0),
        (TextStyle::manrope(20.0, 700), 27.0),
    ] {
        assert_eq!(style.line_px(), h);
        assert_eq!(t.measure("Kerala", &style).1, h);
    }
    assert!((TextStyle::manrope(76.0, 700).line_height(0.95).line_px() - 72.2).abs() < 1e-4);
}
