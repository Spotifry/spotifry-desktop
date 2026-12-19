//! Cleaning of names, bios and notes the way a person sees them.

use unicode_segmentation::UnicodeSegmentation;

pub const NAME_MAX: usize = 20;
pub const BIO_MAX: usize = 100;
pub const NOTE_MAX: usize = 140;

/// Zero-width and direction marks nobody can see (U+200C and U+200D stay: emoji and scripts need them).
fn invisible(c: char) -> bool {
    matches!(c, '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
}

/// One line of text: whitespace runs become one space, invisible and control characters go,
/// then cut to `max` visible characters.
pub fn clean_name(raw: &str, max: usize) -> String {
    let mut out = String::new();
    for c in raw.chars() {
        let c = if matches!(c, '\r' | '\n' | '\t') { ' ' } else { c };
        if c.is_control() || invisible(c) || (c == ' ' && out.ends_with(' ')) {
            continue;
        }
        out.push(c);
    }
    cut_name(out.trim(), max).trim().to_string()
}

pub fn clean_note(raw: &str) -> String {
    clean_name(raw, NOTE_MAX)
}

/// `s` cut to `max` grapheme clusters, never in the middle of one.
pub fn cut_name(s: &str, max: usize) -> &str {
    s.grapheme_indices(true).nth(max).map_or(s, |(i, _)| &s[..i])
}
