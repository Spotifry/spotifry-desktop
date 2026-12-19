//! The theme for a frame: the dark base with the chosen accent.

use crate::pages::accent::{accent_color, cover_accent, playing_cover_colors};

/// With the Cover accent the colour follows the song, easing over like the page wash; grey covers keep Ember.
pub fn theme(settings: &store::Settings, ui: &mut engine::Ui, state: &crate::AppState) -> engine::Theme {
    let mut accent = accent_color(settings);
    if settings.accent().0 == store::Accent::Cover {
        // while the next cover's colours load, the last cover's accent stays instead of dipping to Ember
        let known = playing_cover_colors(ui, state);
        let held = ui.memory::<Option<engine::Color>>(engine::id("theme.cover"));
        if known.is_some() || state.shown_song().is_none() {
            *held = known.and_then(cover_accent);
        }
        let target = held.unwrap_or(accent);
        let ms = if settings.reduce_motion() { 0 } else { 600 };
        accent = ui.anim_color(
            engine::id("theme.accent"),
            target,
            engine::Tween::new(ms, engine::Curve::Ease),
        );
    }
    engine::Theme {
        accent,
        ..Default::default()
    }
}
