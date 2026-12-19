use engine::{Color, El, TextStyle, div, row, text};

/// "3:07", or "1:02:05" from an hour up (the rule of `Song::display_duration`).
pub fn clock(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// A time with every digit in a slot of the same width, so times line up in a column.
pub fn time_text<'a>(ms: u64, size: f32, color: Color) -> El<'a> {
    let style = TextStyle::albert(size, 500).color(color).lines(1);
    let slot = size * 0.66;
    row().no_shrink().children(clock(ms).chars().map(|c| {
        let glyph = text(c.to_string(), style.clone());
        if c.is_ascii_digit() {
            div().w(slot).no_shrink().justify_center().child(glyph)
        } else {
            glyph
        }
    }))
}
