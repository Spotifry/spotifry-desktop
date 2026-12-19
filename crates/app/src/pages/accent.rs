//! Accent choices and the colour in use.

use crate::AppState;
use engine::color::{from_hsv, hsv, readable_accent};
use engine::{Color, ImageColors, Ui};

/// One per `store::Accent`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccentChoice {
    Ember,
    Blue,
    Golden,
    Chili,
    Custom,
    Cover,
}

impl AccentChoice {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ember => "Ember orange",
            Self::Blue => "Blue",
            Self::Golden => "Golden",
            Self::Chili => "Chili red",
            Self::Custom => "Custom",
            Self::Cover => "Cover",
        }
    }

    /// The preset's colour; Custom and Cover have no fixed one, so they show the default.
    pub fn color(self) -> Color {
        Color::hex(match self {
            Self::Ember | Self::Custom | Self::Cover => 0xFF8A3D,
            Self::Blue => 0x5B95FF,
            Self::Golden => 0xF5B03D,
            Self::Chili => 0xFF6A55,
        })
    }

    pub fn of(a: store::Accent) -> Self {
        match a {
            store::Accent::Ember => Self::Ember,
            store::Accent::Blue => Self::Blue,
            store::Accent::Golden => Self::Golden,
            store::Accent::Chili => Self::Chili,
            store::Accent::Custom => Self::Custom,
            store::Accent::Cover => Self::Cover,
        }
    }

    pub fn accent(self) -> store::Accent {
        match self {
            Self::Ember => store::Accent::Ember,
            Self::Blue => store::Accent::Blue,
            Self::Golden => store::Accent::Golden,
            Self::Chili => store::Accent::Chili,
            Self::Custom => store::Accent::Custom,
            Self::Cover => store::Accent::Cover,
        }
    }
}

/// The accent a cover gives, as on the phone: its average hue made strong and bright; `None` for a near-grey cover.
pub fn cover_accent(c: ImageColors) -> Option<Color> {
    // `average` already had its saturation raised by 1.3 (to at least 0.3) when it had any colour
    let (h, s, _) = hsv(c.average);
    (s >= 0.12).then(|| readable_accent(from_hsv(h, (s * 1.4 / 1.3).clamp(0.5, 0.85), 0.95)))
}

/// The playing (or last played) song's cover colours, `None` while they load or with no song; asks for the small
/// cover so they get worked out.
pub fn playing_cover_colors(ui: &mut Ui, state: &AppState) -> Option<ImageColors> {
    let url = crate::art_at(&state.shown_song()?.0.thumbnail_url?, false);
    ui.images.get(&url, 48.0, 48.0, 2.0);
    ui.images.colors(&url)
}

pub fn playing_cover_accent(ui: &mut Ui, state: &AppState) -> Option<Color> {
    playing_cover_colors(ui, state).and_then(cover_accent)
}

/// The picked accent; Cover reads as Ember here, the theme puts the cover's colour in.
pub fn accent_color(settings: &store::Settings) -> Color {
    let (a, argb) = settings.accent();
    match AccentChoice::of(a) {
        AccentChoice::Custom => readable_accent(Color::hex(argb & 0xFF_FFFF)),
        c => c.color(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> store::Settings {
        store::Settings::new(store::PrefsFile::in_memory())
    }

    #[test]
    fn choices() {
        assert_eq!(AccentChoice::of(store::Accent::Blue), AccentChoice::Blue);
        assert_eq!(AccentChoice::Blue.accent(), store::Accent::Blue);
        assert_eq!(AccentChoice::Ember.label(), "Ember orange");
        assert_eq!(AccentChoice::Chili.color(), Color::hex(0xFF6A55));
    }

    #[test]
    fn preset_is_its_own_colour() {
        let s = settings();
        s.set_accent(store::Accent::Golden, 0xFFF5B03D);
        assert_eq!(accent_color(&s), Color::hex(0xF5B03D));
    }

    #[test]
    fn custom_uses_readable_shade() {
        let s = settings();
        s.set_accent(store::Accent::Custom, 0xFF000080);
        assert!(engine::color::contrast(accent_color(&s), Color::hex(0x0C0D10)) >= 4.5);
    }

    #[test]
    fn cover_accent_is_bright_and_grey_covers_give_none() {
        let colors = |c| ImageColors {
            dominant: None,
            average: c,
        };
        let blue = cover_accent(colors(from_hsv(220.0, 0.6, 0.45))).unwrap();
        assert!((hsv(blue).0 - 220.0).abs() < 6.0);
        assert!(engine::color::contrast(blue, Color::hex(0x0C0D10)) >= 4.5);
        assert_eq!(cover_accent(colors(Color::hex(0x404040))), None);
    }

    #[test]
    fn default_is_ember() {
        assert_eq!(accent_color(&settings()), Color::hex(0xFF8A3D));
    }
}
