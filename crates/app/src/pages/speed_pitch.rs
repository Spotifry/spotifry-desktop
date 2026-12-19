//! Speed and pitch: the words the menus show, and the dialog that changes them.

use crate::pages::kit::signed;
use crate::{AppCx, Overlay};
use audio::SoundSettings;
use engine::widgets::{DialogButton, SliderLook, Tone, dialog, segmented, slider};
use engine::{Role, TextStyle, col, id, row, text};

const WORDS: [(&str, f32); 4] = [("0.75×", 0.75), ("1×", 1.0), ("1.25×", 1.25), ("1.5×", 1.5)];
const PITCH_MAX: i32 = 6;

/// "1.25× · +2"; `None` while both are normal.
pub fn speed_pitch_label(speed: f32, pitch: i32) -> Option<String> {
    let mut parts = vec![];
    if (speed - 1.0).abs() > 0.001 {
        let n = format!("{speed:.2}");
        parts.push(format!("{}×", n.trim_end_matches('0').trim_end_matches('.')));
    }
    if pitch != 0 {
        parts.push(if pitch > 0 { format!("+{pitch}") } else { signed(pitch) });
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

pub fn pitch_words(p: i32) -> String {
    match p {
        0 => "Normal".into(),
        _ => format!(
            "{} step{} {}",
            p.abs(),
            if p.abs() == 1 { "" } else { "s" },
            if p > 0 { "higher" } else { "lower" }
        ),
    }
}

/// Between half and double speed, in steps of .05.
pub fn snap_speed(v: f32) -> f32 {
    (v.clamp(0.5, 2.0) * 20.0).round() / 20.0
}

pub struct SpeedPitchDialog {
    s: SoundSettings,
}

impl SpeedPitchDialog {
    pub fn new(cx: &AppCx) -> Self {
        Self { s: cx.sound().clone() }
    }

    fn changed(&self) -> bool {
        speed_pitch_label(self.s.speed, self.s.pitch).is_some()
    }
}

impl Overlay for SpeedPitchDialog {
    fn view(&mut self, ui: &mut engine::Ui, cx: &mut AppCx) -> Option<engine::Overlay> {
        let th = *ui.theme();
        let (mut speed, mut pitch, mut save) = (self.s.speed, self.s.pitch, None);
        let look = SliderLook {
            width: None,
            track: 4.0,
            fill: th.accent,
            knob: 14.0,
            knob_on_hover: true,
        };
        let (bar, moved, released) = slider(ui, id("app.sp.slider"), speed, 0.5, 2.0, 0.05, look);
        if let Some(v) = moved {
            speed = snap_speed(v);
            save = Some(released);
        } else if released && ui.clicked(id("app.sp.slider")) {
            save = Some(true);
        }
        let picked = WORDS
            .iter()
            .position(|w| (w.1 - speed).abs() < 0.001)
            .unwrap_or(usize::MAX);
        let (seg, pick) = segmented(ui, id("app.sp.words"), &WORDS.map(|w| w.0), picked);
        if let Some(i) = pick {
            speed = WORDS[i].1;
            save = Some(true);
        }
        let step = if ui.clicked(id("app.sp.down")) {
            -1
        } else if ui.clicked(id("app.sp.up")) {
            1
        } else {
            0
        };
        if step != 0 {
            pitch = (pitch + step).clamp(-PITCH_MAX, PITCH_MAX);
            save = Some(true);
        }
        if ui.clicked(id("app.sp.reset")) {
            (speed, pitch, save) = (1.0, 0, Some(true));
        }
        if let Some(keep) = save {
            self.s.speed = speed;
            self.s.pitch = pitch;
            cx.set_sound(self.s.clone(), keep);
        }

        let head = |label: &'static str, value: String| {
            row()
                .align_baseline()
                .margin(22.0, 0.0, 0.0, 0.0)
                .child(text(label, TextStyle::albert(15.0, 600).color(th.ink)))
                .child(
                    text(value, TextStyle::albert(14.0, 600).color(th.accent))
                        .grow(1.0)
                        .align_end(),
                )
        };
        let round = |key: &'static str, glyph: &'static str, label: &'static str| {
            row()
                .id(id(key))
                .size(34.0, 34.0)
                .no_shrink()
                .justify_center()
                .align_center()
                .circle()
                .bg(th.ink(0.08))
                .role(Role::Button)
                .label(label)
                .child(text(glyph, TextStyle::albert(18.0, 400).color(th.ink)))
        };
        let speed_value = speed_pitch_label(speed, 0).unwrap_or_else(|| "1×".into());
        let body = col()
            .child(head("Speed", speed_value))
            .child(bar.margin(12.0, 0.0, 0.0, 0.0))
            .child(seg.margin(10.0, 0.0, 0.0, 0.0))
            .child(head("Pitch", pitch_words(pitch)))
            .child(
                row()
                    .align_center()
                    .gap(6.0)
                    .margin(10.0, 0.0, 0.0, 0.0)
                    .child(round("app.sp.down", "−", "Lower the pitch"))
                    .child(
                        text(pitch_words(pitch), TextStyle::albert(14.0, 400).color(th.ink))
                            .grow(1.0)
                            .align_center(),
                    )
                    .child(round("app.sp.up", "+", "Raise the pitch")),
            );
        let btn = |key: &str, label: &'static str, tone, primary, cancel| DialogButton {
            id: id(key),
            label,
            tone,
            primary,
            cancel,
        };
        let mut buttons = vec![];
        if self.changed() {
            buttons.push(btn("app.sp.reset", "Back to normal", Tone::Plain, false, false));
        }
        buttons.push(btn("app.sp.done", "Done", Tone::Accent, true, true));
        let shown = dialog(ui, id("app.sp"), "Speed and pitch", None, 400.0, body, buttons);
        if ui.clicked(id("app.sp.done")) {
            return None;
        }
        Some(shown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(speed_pitch_label(1.25, 0).as_deref(), Some("1.25×"));
        assert_eq!(speed_pitch_label(1.0, 2).as_deref(), Some("+2"));
        assert_eq!(speed_pitch_label(0.75, -1).as_deref(), Some("0.75× · −1"));
        assert_eq!(speed_pitch_label(1.5, 0).as_deref(), Some("1.5×"));
        assert_eq!(speed_pitch_label(1.0, 0), None);
    }
    #[test]
    fn pitch() {
        assert_eq!(pitch_words(0), "Normal");
        assert_eq!(pitch_words(1), "1 step higher");
        assert_eq!(pitch_words(-2), "2 steps lower");
    }
    #[test]
    fn snaps() {
        assert_eq!(snap_speed(1.12), 1.1);
        assert_eq!(snap_speed(1.13), 1.15);
        assert_eq!(snap_speed(0.3), 0.5);
        assert_eq!(snap_speed(2.4), 2.0);
    }
    #[test]
    fn dialog_builds() {
        crate::testkit::with_fake_cx(|cx| {
            let mut ui = engine::testing::ui_only();
            assert!(SpeedPitchDialog::new(cx).view(&mut ui, cx).is_some());
        });
    }
}
