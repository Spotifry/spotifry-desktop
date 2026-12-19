//! The custom accent picker, around the engine's colour picker.

use crate::{AppCx, Overlay};
use engine::color::{from_hsv, hsv, readable_accent};
use engine::widgets::{DialogButton, Tone, colour_picker, dialog};
use engine::{Color, TextStyle, col, div, id, row, text};

pub struct ColourDialog {
    hsv: (f32, f32, f32),
}

impl ColourDialog {
    pub fn new(start: Color) -> Self {
        Self { hsv: hsv(start) }
    }

    fn pick(&self) -> Color {
        let (h, s, v) = self.hsv;
        from_hsv(h, s, v)
    }
}

/// The raw pick as the opaque ARGB number the Kotlin app stores.
pub fn argb_of(c: Color) -> u32 {
    let [r, g, b] = c.to_rgb8();
    0xFF00_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32
}

impl Overlay for ColourDialog {
    fn view(&mut self, ui: &mut engine::Ui, cx: &mut AppCx) -> Option<engine::Overlay> {
        let th = *ui.theme();
        let (picker, _) = colour_picker(ui, id("app.colour.picker"), &mut self.hsv);
        let shown = readable_accent(self.pick());
        let body = col().margin(18.0, 0.0, 0.0, 0.0).gap(16.0).child(picker).child(
            row()
                .align_center()
                .gap(12.0)
                .child(div().size(30.0, 30.0).circle().bg(shown))
                .child(text(
                    "As the app shows it, easy to read on this theme.",
                    TextStyle::albert(13.0, 400).color(th.ink(0.52)).lines(2),
                )),
        );
        let buttons = vec![
            DialogButton {
                id: id("app.colour.cancel"),
                label: "Cancel",
                tone: Tone::Plain,
                primary: false,
                cancel: true,
            },
            DialogButton {
                id: id("app.colour.ok"),
                label: "Use this colour",
                tone: Tone::Accent,
                primary: true,
                cancel: false,
            },
        ];
        let o = dialog(ui, id("app.colour"), "Accent colour", None, 320.0, body, buttons);
        if ui.clicked(id("app.colour.cancel")) {
            return None;
        }
        if ui.clicked(id("app.colour.ok")) {
            cx.settings.set_accent(store::Accent::Custom, argb_of(self.pick()));
            return None;
        }
        Some(o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_pick_is_stored_opaque() {
        assert_eq!(argb_of(Color::hex(0x000080)), 0xFF00_0080);
        assert_eq!(argb_of(Color::hex(0x5B95FF)), 0xFF5B_95FF);
    }
}
