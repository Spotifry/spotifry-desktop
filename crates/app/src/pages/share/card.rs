//! The picture itself: its colours and the card drawn from them, 360 wide at 18 px to the em.

use super::ShareTarget;
use crate::art_at;
use engine::color::contrast;
use engine::{Color, El, Fit, Shadow, TextStyle, Ui, col, div, image, paint, row, text};

const WHITE: Color = Color::WHITE;
const DARK_INK: Color = Color::rgba(0x15 as f32 / 255.0, 0x18 as f32 / 255.0, 0x1C as f32 / 255.0, 1.0);
pub const WIDTH: f32 = 360.0;
/// The size of one step: a twentieth of the width.
const EM: f32 = 18.0;
/// The picture is saved at three times, 1080 px wide.
pub const SCALE: f32 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardBackground {
    Cover,
    Accent,
    Black,
}

impl CardBackground {
    pub const ALL: [CardBackground; 3] = [Self::Cover, Self::Accent, Self::Black];

    pub fn label(self) -> &'static str {
        match self {
            Self::Cover => "From cover",
            Self::Accent => "Your colour",
            Self::Black => "Black",
        }
    }
}

/// The colours of one picture: background from `top` to `bottom`, `text`, the artist line in `soft`, the mark's `bars`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardInk {
    pub top: Color,
    pub bottom: Color,
    pub text: Color,
    pub soft: Color,
    pub bars: Color,
}

fn on_accent(c: Color) -> Color {
    if contrast(c, WHITE) >= contrast(c, DARK_INK) {
        WHITE
    } else {
        DARK_INK
    }
}

/// `tint` is the cover's colour, `accent` the accent in use.
pub fn card_ink(bg: CardBackground, tint: Option<Color>, accent: Color) -> CardInk {
    let black = Color::BLACK;
    match bg {
        CardBackground::Cover => {
            // deep enough for white text to read on
            let mut c = tint.map_or(Color::hex(0x22262E), |t| t.lerp(black, 0.3));
            while contrast(WHITE, c) < 4.5 {
                c = c.lerp(black, 0.08);
            }
            CardInk {
                top: c,
                bottom: c.lerp(black, 0.45),
                text: WHITE,
                soft: WHITE.with_alpha(0.8),
                bars: WHITE,
            }
        }
        CardBackground::Accent => {
            let mut a = accent;
            while contrast(on_accent(a), a) < 4.5 {
                a = a.lerp(black, 0.08);
            }
            let t = on_accent(a);
            CardInk {
                top: a,
                bottom: a,
                text: t,
                soft: t.with_alpha(0.78),
                bars: t,
            }
        }
        CardBackground::Black => CardInk {
            top: Color::hex(0x0C0D10),
            bottom: Color::hex(0x0C0D10),
            text: WHITE,
            soft: Color::hex(0xA6ADB6),
            bars: accent,
        },
    }
}

pub fn height(story: bool) -> f32 {
    if story { 640.0 } else { WIDTH }
}

/// The lyric's size step: starts big and shrinks 8 % at a time until `height(k)` fits what `room` leaves
/// after the gap above it, or it is small enough that the end is cut instead.
fn fit_k(story: bool, room: f32, mut height: impl FnMut(f32) -> f32) -> f32 {
    let mut k = if story { 1.62 } else { 1.36 };
    while k >= 0.8 && height(k) > room - gap(story, k) {
        k *= 0.92;
    }
    k
}

fn gap(story: bool, k: f32) -> f32 {
    EM * if story { 1.5 } else { 1.1 } * k
}

/// The line in the room the art and names leave, as big as fits.
fn lyric<'a>(line: String, story: bool, color: Color) -> El<'a> {
    paint(move |p, rect| {
        let style = |k: f32| {
            TextStyle::albert(EM * k, 700)
                .color(color)
                .line_height(1.14)
                .tracking(-0.025)
                .wrap(rect.w)
        };
        let room = rect.h - EM * 0.8;
        let k = fit_k(story, room, |k| p.text.measure(&line, &style(k)).1);
        let s = style(k);
        let lines = (((room - gap(story, k)) / s.line_px()).floor() as usize).max(1);
        p.scene
            .text(p.text, &line, rect.x, rect.y + gap(story, k), &s.lines(lines));
    })
}

/// "▂█▅ Spotifry": the mark of the app, in the card's colours.
fn mark<'a>(ink: &CardInk) -> El<'a> {
    let em = EM * 0.78;
    let bars = [0.55, 1.0, 0.7].iter().enumerate().fold(
        div().size((3.0 * 0.2 + 2.0 * 0.14) * em, em).no_shrink(),
        |m, (i, k)| {
            let h = 0.9 * em * k;
            m.child(
                div()
                    .absolute()
                    .left(i as f32 * 0.34 * em)
                    .top(em * 0.95 - h)
                    .size(0.2 * em, h)
                    .radius(0.1 * em)
                    .bg(ink.bars.mul_alpha(0.88)),
            )
        },
    );
    row().align_center().gap(0.4 * em).child(bars).child(text(
        "Spotifry",
        TextStyle::albert(em, 700)
            .color(ink.text.mul_alpha(0.88))
            .tracking(-0.01),
    ))
}

/// What a song's cover is read from, at the picture's size.
fn cover_source(s: &model::Song) -> Option<String> {
    match (&s.thumbnail_url, &s.thumb_path) {
        (Some(u), _) => Some(art_at(u, true)),
        (None, Some(p)) => Some(p.to_string_lossy().into_owned()),
        _ => None,
    }
}

/// The sources the picture shows, so the saver can wait for them.
pub fn cover_sources(t: &ShareTarget) -> Vec<String> {
    t.songs.iter().take(4).filter_map(cover_source).collect()
}

fn tile<'a>(ui: &mut Ui, src: Option<&String>, size: f32) -> El<'a> {
    let img = src.and_then(|s| ui.images.get(s, size, size, SCALE));
    image(img, Fit::Cover).size(size, size).no_shrink()
}

/// One cover, or four in a 2 by 2 grid, rounded, with a soft shadow.
fn art<'a>(ui: &mut Ui, t: &ShareTarget, size: f32, ink: &CardInk) -> El<'a> {
    let urls: Vec<_> = t.songs.iter().take(4).map(cover_source).collect();
    let r = EM * 0.7;
    let inner = if urls.len() >= 4 {
        let (g, half) = (EM * 0.25, (size - EM * 0.25) / 2.0);
        let mut grid = col().gap(g);
        for pair in urls.chunks(2) {
            grid = grid.child(row().gap(g).child(tile(ui, pair[0].as_ref(), half)).child(tile(
                ui,
                pair[1].as_ref(),
                half,
            )));
        }
        grid
    } else {
        div().child(tile(ui, urls.first().and_then(Option::as_ref), size))
    };
    // the shadow sits on a solid base, so a see-through tile does not show it
    div()
        .size(size, size)
        .no_shrink()
        .radius(r)
        .bg(ink.top)
        .shadow(Shadow {
            dx: 0.0,
            dy: EM * 0.4,
            blur: EM * 0.8,
            spread: 0.0,
            color: Color::BLACK.with_alpha(0.35),
        })
        .child(
            div()
                .size(size, size)
                .radius(r)
                .clip()
                .bg(ink.text.with_alpha(0.14))
                .child(inner),
        )
}

/// The phone's share picture: 360 by 640 for a story, 360 square otherwise. The mark at the top, the lyric line in the
/// room left (songs only), the cover and names at the bottom.
pub fn card<'a>(ui: &mut Ui, t: &ShareTarget, line: Option<&str>, story: bool, ink: CardInk) -> El<'a> {
    let (side, top) = if story {
        (EM * 1.6, EM * 1.7)
    } else {
        (EM * 1.5, EM * 1.5)
    };
    let words = |size: f32, w: u16| TextStyle::albert(size, w).tracking(-0.02);
    let bottom = if story {
        col()
            .child(art(ui, t, EM * 14.5, &ink).self_center())
            .child(
                text(
                    t.title.clone(),
                    words(EM * 1.25, 700).color(ink.text).line_height(1.2).lines(2),
                )
                .margin(EM * 1.1, 0.0, 0.0, 0.0),
            )
            .child(text(
                t.subtitle.clone(),
                TextStyle::albert(EM * 0.92, 400).color(ink.soft).lines(1),
            ))
    } else {
        let (size, big, line_h, n) = if t.playlist {
            (EM * 9.0, 1.5, 1.1, 3)
        } else {
            (EM * 7.6, 1.08, 1.2, 2)
        };
        row().align_end().child(art(ui, t, size, &ink)).child(
            col()
                .min_w(0.0)
                .shrink(1.0)
                .margin(0.0, 0.0, 0.0, EM * 1.1)
                .child(text(
                    t.title.clone(),
                    words(EM * big, 700).color(ink.text).line_height(line_h).lines(n),
                ))
                .child(text(
                    t.subtitle.clone(),
                    TextStyle::albert(EM * 0.84, 400).color(ink.soft).lines(1),
                )),
        )
    };
    let room = match line {
        Some(l) if !t.playlist => div()
            .grow(1.0)
            .min_h(0.0)
            .child(lyric(l.to_owned(), story, ink.text).inset(0.0)),
        _ => div().grow(1.0),
    };
    col()
        .size(WIDTH, height(story))
        .no_shrink()
        .gradient(180.0, &[(0.0, ink.top), (1.0, ink.bottom)])
        .pad(top, side, EM * 1.5, side)
        .child(mark(&ink))
        .child(room.w_full())
        .child(bottom)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(c: u32) -> Color {
        Color::hex(c)
    }

    #[test]
    fn black() {
        let i = card_ink(CardBackground::Black, None, hex(0xFF8A3D));
        assert_eq!(
            (i.top, i.bottom, i.text, i.soft, i.bars),
            (hex(0x0C0D10), hex(0x0C0D10), WHITE, hex(0xA6ADB6), hex(0xFF8A3D))
        );
    }

    #[test]
    fn accent_takes_dark_text() {
        let i = card_ink(CardBackground::Accent, None, hex(0xFF8A3D));
        assert_eq!(i.top, hex(0xFF8A3D));
        assert_eq!(i.text, hex(0x15181C));
        assert!((i.soft.a - 0.78).abs() < 0.01);
    }

    #[test]
    fn cover_without_tint() {
        let i = card_ink(CardBackground::Cover, None, hex(0xFF8A3D));
        assert_eq!(i.top, hex(0x22262E));
        assert_eq!(i.text, WHITE);
    }

    #[test]
    fn cover_is_dark_enough() {
        let i = card_ink(CardBackground::Cover, Some(hex(0xF5F5DC)), hex(0xFF8A3D));
        assert!(contrast(WHITE, i.top) >= 4.5);
    }

    #[test]
    fn long_lines_shrink_until_they_fit() {
        // a line that is 120 px tall at k = 1 and grows with k
        let h = |k: f32| 120.0 * k;
        let k = fit_k(true, 200.0, h);
        assert!(k < 1.62 && h(k) <= 200.0 - gap(true, k));
        // a room too small for anything stops at the floor instead of looping
        assert!(fit_k(false, 10.0, h) < 0.8);
        // a short line keeps the starting size
        assert_eq!(fit_k(true, 400.0, |_| 20.0), 1.62);
    }
}
