//! Settings group Look: name, home picture, accent colour, motion.

use super::SettingsPage;
use crate::AppCx;
use crate::pages::NameDialog;
use crate::pages::accent::{AccentChoice, playing_cover_accent};
use crate::pages::colour_dialog::{ColourDialog, argb_of};
use crate::pages::kit::{ItemOpts, Job, action, item, section, toggle_row};
use engine::{Color, Cursor, El, Role, TextStyle, Ui, col, div, id, row, sub, text};
use std::path::{Path, PathBuf};

const DOTS: [AccentChoice; 6] = [
    AccentChoice::Cover,
    AccentChoice::Ember,
    AccentChoice::Blue,
    AccentChoice::Golden,
    AccentChoice::Chili,
    AccentChoice::Custom,
];

#[derive(Default)]
pub struct LookState {
    picking: Option<Job<Option<PathBuf>>>,
    // rows borrow their subtitles from the page
    words: [String; 2],
}

pub fn name_value(name: &str) -> &str {
    if name.is_empty() { "Not set" } else { name }
}

pub fn home_picture_line(p: Option<&Path>) -> String {
    match p {
        None => "Changes with the time of day".into(),
        Some(p) => p.file_name().map_or_else(
            || p.to_string_lossy().into_owned(),
            |n| n.to_string_lossy().into_owned(),
        ),
    }
}

/// A preset writes its own colour; Custom is left to the colour dialog.
pub fn pick_accent(cx: &mut AppCx, choice: AccentChoice) {
    cx.settings.set_accent(choice.accent(), argb_of(choice.color()));
}

fn dots<'a>(ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
    let th = *ui.theme();
    let (cur, argb) = cx.settings.accent();
    let cur = AccentChoice::of(cur);
    let from_cover = playing_cover_accent(ui, cx.state).unwrap_or(AccentChoice::Ember.color());
    let mut r = row().gap(12.0).align_center();
    for (i, c) in DOTS.into_iter().enumerate() {
        let did = sub(id("look.dot"), i as u64);
        if ui.clicked(did) {
            if c == AccentChoice::Custom {
                let start = Color::hex(argb & 0xFF_FFFF);
                cx.overlays.open(Box::new(ColourDialog::new(start)));
            } else {
                pick_accent(cx, c);
            }
        }
        let mut dot = div()
            .id(did)
            .size(24.0, 24.0)
            .circle()
            .role(Role::Button)
            .label(c.label())
            .cursor(Cursor::Pointer);
        dot = if c == AccentChoice::Cover {
            dot.gradient(135.0, &[(0.0, from_cover), (1.0, Color::hex(0x2A2E35))])
        } else if c != AccentChoice::Custom {
            dot.bg(c.color())
        } else if cur == c {
            dot.bg(Color::hex(argb & 0xFF_FFFF))
        } else {
            // shortcut: a straight rainbow, the engine has no sweep fill; upgrade when it gets one
            dot.gradient(
                135.0,
                &(0..7)
                    .map(|i| (i as f32 / 6.0, engine::color::from_hsv(i as f32 * 60.0, 1.0, 1.0)))
                    .collect::<Vec<_>>(),
            )
        };
        if cur == c {
            dot = dot.ring(1.5, 5.0, th.ink);
        }
        r = r.child(dot);
    }
    r
}

pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx, page: &'a mut SettingsPage) -> El<'a> {
    let th = *ui.theme();
    if let Some(Some(p)) = page.look.picking.as_mut().and_then(Job::take) {
        cx.settings.set_home_picture(Some(&p));
        page.look.picking = None;
    }
    let busy = page.look.picking.as_ref().is_some_and(Job::running);
    if !busy {
        page.look.picking = None;
    }

    let name = cx.settings.name();
    let picture = cx.settings.home_picture();
    page.look.words[0] = home_picture_line(picture.as_deref());
    page.look.words[1] = match AccentChoice::of(cx.settings.accent().0) {
        AccentChoice::Cover => "Cover · follows the song playing, grey covers keep orange".into(),
        c => format!("{} · buttons, switches and what is playing", c.label()),
    };
    let [line, label] = &page.look.words;
    let clickable = ItemOpts {
        clickable: true,
        ..Default::default()
    };

    let (name_row, name_clicked) = item(
        ui,
        id("look.name"),
        "Name",
        Some("Shown in the greeting"),
        clickable,
        Some(
            row()
                .gap(16.0)
                .align_center()
                .child(text(
                    name_value(&name).to_string(),
                    TextStyle::albert(14.0, 400).color(th.ink(0.52)).lines(1),
                ))
                .child(action("Edit", false)),
        ),
    );
    if name_clicked {
        cx.overlays
            .open(Box::new(NameDialog::new("Your name", "Save", &name, |cx, n| {
                cx.settings.set_name(&n)
            })));
    }

    let reset_id = id("look.reset");
    let mut trailing = row().gap(16.0).align_center();
    if picture.is_some() {
        trailing = trailing.child(
            text(
                "Use time of day",
                TextStyle::albert(14.0, 600).color(th.ink(0.52)).lines(1),
            )
            .id(reset_id)
            .role(Role::Button)
            .cursor(Cursor::Pointer),
        );
        if ui.clicked(reset_id) {
            cx.settings.set_home_picture(None);
        }
    }
    trailing = trailing.child(action(if picture.is_some() { "Change" } else { "Choose" }, false));
    let (pic_row, pic_clicked) = item(
        ui,
        id("look.picture"),
        "Home picture",
        Some(line),
        clickable,
        Some(trailing),
    );
    if pic_clicked && !busy {
        page.look.picking = Some(Job::spawn(cx, platform::files::pick_picture("Pick a picture for Home")));
    }

    let dots = dots(ui, cx);
    let (accent_row, _) = item(
        ui,
        id("look.accent"),
        "Accent colour",
        Some(label),
        ItemOpts::default(),
        Some(dots),
    );
    let (motion_row, flip) = toggle_row(
        ui,
        id("look.motion"),
        "Reduce motion",
        Some("Fewer slides and no moving decorations."),
        cx.settings.reduce_motion(),
    );
    if let Some(v) = flip {
        cx.settings.set_reduce_motion(v);
    }

    col()
        .child(section(None, vec![name_row, pic_row]))
        .child(section(Some("Colours"), vec![accent_row]))
        .child(section(Some("Motion"), vec![motion_row]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;

    #[test]
    fn accent_written_as_kotlin_int() {
        testkit::with_fake_cx(|cx| {
            pick_accent(cx, AccentChoice::Blue);
            assert_eq!(cx.store.prefs.get("accent"), Some(store::PrefValue::Str("BLUE".into())));
            assert_eq!(
                cx.store.prefs.get("accent_color"),
                Some(store::PrefValue::Int(0xFF5B95FFu32 as i32))
            );
        });
    }

    #[test]
    fn home_picture_line_words() {
        assert_eq!(home_picture_line(None), "Changes with the time of day");
        assert_eq!(home_picture_line(Some(Path::new("/p/sea.jpg"))), "sea.jpg");
    }

    #[test]
    fn name_value_words() {
        assert_eq!(name_value(""), "Not set");
        assert_eq!(name_value("Ali"), "Ali");
    }
}
