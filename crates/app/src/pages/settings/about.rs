//! Settings group About & updates: the update row, keyboard shortcuts, Discord, credits.

use super::SettingsPage;
use crate::AppCx;
use crate::pages::kit::{ItemOpts, action, item, section};
use engine::{El, Ui, col, id};
use platform::updates::{Release, UpdateAction, UpdateView, Updates, checked_text};

const DISCORD: &str = "https://discord.gg/HXEdru9u2y";
const PICTURES: &str = "Photos from Wikimedia Commons: morning by Jakub Hałun (CC BY-SA 4.0), afternoon by PattayaPatrol (CC BY-SA 4.0), evening by Martin St-Amant (CC BY-SA 3.0), night by Vincent Lock (CC BY 2.0).";

#[derive(Default)]
pub struct AboutState {
    // rows borrow their words from the page
    line: String,
}

pub fn action_label(a: &UpdateAction) -> Option<&'static str> {
    match a {
        UpdateAction::CheckNow => Some("Check now"),
        UpdateAction::Update => Some("Update"),
        UpdateAction::Install => Some("Install"),
        UpdateAction::Restart => Some("Restart"),
        UpdateAction::Nothing => None,
    }
}

/// The desktop's update view; without the desktop (tests) the line is the last check.
fn update_state(cx: &AppCx) -> (UpdateView, Option<Release>) {
    if let Some(v) = &cx.state.desktop.update {
        return (v.clone(), cx.state.desktop.update_available.clone());
    }
    let line = checked_text(cx.settings.update_checked());
    (
        UpdateView {
            line,
            action: if updates(cx).is_some() {
                UpdateAction::CheckNow
            } else {
                UpdateAction::Nothing
            },
        },
        None,
    )
}

fn updates<'c>(cx: &'c AppCx) -> Option<&'c Updates> {
    cx.desktop().map(|d| d.updates())
}

pub fn press_update(cx: &mut AppCx) {
    let (view, release) = update_state(cx);
    let Some(u) = updates(cx) else { return };
    match view.action {
        UpdateAction::CheckNow => u.check(),
        UpdateAction::Update => {
            if let Some(r) = &release {
                u.install(r);
            }
        }
        UpdateAction::Install | UpdateAction::Restart => {
            u.finish();
            cx.quit();
        }
        UpdateAction::Nothing => {}
    }
}

pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx, page: &'a mut SettingsPage) -> El<'a> {
    let (update, _) = update_state(cx);
    page.about.line = update.line;
    let label = action_label(&update.action);
    let line = page.about.line.as_str();

    let (version, pressed) = item(
        ui,
        id("about.update"),
        "Spotifry",
        Some(line),
        ItemOpts {
            clickable: label.is_some(),
            ..Default::default()
        },
        label.map(|l| action(l, false)),
    );
    let (keys, keys_hit) = item(
        ui,
        id("about.keys"),
        "Keyboard shortcuts",
        Some("Every key the app answers to."),
        ItemOpts {
            clickable: true,
            ..Default::default()
        },
        None,
    );
    let (discord, discord_hit) = item(
        ui,
        id("about.discord"),
        "Discord server",
        Some("Questions, bug reports and ideas."),
        ItemOpts {
            clickable: true,
            external: true,
            ..Default::default()
        },
        None,
    );
    let (music, _) = item(
        ui,
        id("about.music"),
        "Music from YouTube",
        Some("Through Spotifry's own YouTube client."),
        ItemOpts::default(),
        None,
    );
    let (pictures, _) = item(
        ui,
        id("about.pictures"),
        "Home pictures",
        Some(PICTURES),
        ItemOpts::default(),
        None,
    );
    if pressed {
        press_update(cx);
    }
    if keys_hit {
        cx.show_keys();
    }
    if discord_hit {
        cx.open_url(DISCORD);
    }
    col()
        .child(section(None, vec![version, keys, discord, music, pictures]))
        .child(problems(ui, cx))
}

/// Copies what went wrong lately, for a bug report, as the phone does. Nothing leaves the computer unless it is pasted.
fn problems<'a>(ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
    let log = &cx.store.error_log;
    let empty = log.text().is_empty();
    let (copy, copy_hit) = item(
        ui,
        id("about.errors"),
        "Copy error log",
        Some(if empty {
            "Nothing went wrong lately."
        } else {
            "What went wrong lately, with your app and system version, to paste into a bug report. It stays on this computer."
        }),
        ItemOpts {
            clickable: true,
            ..Default::default()
        },
        None,
    );
    let mut rows = vec![copy];
    if copy_hit {
        let system = format!("{} {}", std::env::consts::OS, std::env::consts::ARCH);
        let report = log.report(env!("CARGO_PKG_VERSION"), &system);
        let said = if ui.clipboard.set_text(&report) {
            "Copied"
        } else {
            "Couldn't copy. Try again."
        };
        cx.toasts.show(said, None);
    }
    if !empty {
        let (clear, clear_hit) = item(
            ui,
            id("about.errors.clear"),
            "Clear error log",
            None,
            ItemOpts {
                clickable: true,
                ..Default::default()
            },
            None,
        );
        if clear_hit {
            cx.store.error_log.clear();
        }
        rows.push(clear);
    }
    section(Some("Problems"), rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;

    #[test]
    fn action_labels() {
        assert_eq!(action_label(&UpdateAction::CheckNow), Some("Check now"));
        assert_eq!(action_label(&UpdateAction::Update), Some("Update"));
        assert_eq!(action_label(&UpdateAction::Install), Some("Install"));
        assert_eq!(action_label(&UpdateAction::Restart), Some("Restart"));
        assert_eq!(action_label(&UpdateAction::Nothing), None);
    }

    #[test]
    fn no_desktop_no_crash() {
        testkit::with_fake_cx(|cx| {
            assert!(cx.desktop().is_none());
            press_update(cx);
        });
    }

    #[test]
    fn no_dead_button_without_updates() {
        crate::testkit::with_fake_cx(|cx| {
            assert_eq!(action_label(&update_state(cx).0.action), None);
        });
    }
}
