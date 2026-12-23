//! The steps of pairing a phone, in one dialog that follows what sync says.

use super::question::Settled;
use super::{phone_name, qr, sentence};
use crate::pages::dialogs::button;
use crate::pages::kit::{ItemOpts, action, item, section};
use crate::window::host::scroll_id;
use crate::{AppCx, PairProblem, PhoneSync, SyncCmd, SyncStatus, SyncView};
use engine::widgets::{DialogButton, Tone, dialog, spinner};
use engine::{El, Overlay, TextStyle, Ui, col, div, id, row, text};
use platform::sync::{KeyId, PairingState};
use std::time::{Duration, Instant};

pub(super) const WIDTH: f32 = 440.0;
/// The code's widest side, and the height of all the rest around it.
const QR_MAX: f32 = 264.0;
const QR_AROUND: f32 = 278.0;

/// What the user said yes to.
struct Yes {
    phone: KeyId,
    name: String,
    /// Paired before this pairing too.
    known: bool,
    cancelled: bool,
}

/// Dropping it, whatever closed it, cancels the pairing.
struct Pairing {
    sync: PhoneSync,
    /// The number of its own `Pair`.
    attempt: u64,
    /// The code or the digits were on screen, so a closed pairing is over and not still to start.
    started: bool,
    help: bool,
    copied: Option<&'static str>,
    yes: Option<Yes>,
    on: Settled<(KeyId, bool)>,
}

impl Drop for Pairing {
    fn drop(&mut self) {
        // sent already when the user cancelled during the backup
        if !self.yes.as_ref().is_some_and(|y| y.cancelled) {
            self.sync.send(SyncCmd::CancelPairing(self.attempt));
        }
    }
}

pub(super) fn open(cx: &mut AppCx) {
    let mut p = Pairing {
        sync: cx.sync.clone(),
        attempt: 0,
        started: false,
        help: false,
        copied: None,
        yes: None,
        on: Settled::default(),
    };
    p.again();
    cx.overlays.open(Box::new(p));
}

/// Hands `code` to the clipboard and says how that went.
pub(super) fn copied(code: &str, set: impl FnOnce(&str) -> bool) -> &'static str {
    if set(code) {
        "Copied. Paste it on your phone."
    } else {
        "Couldn't copy the code. Try again."
    }
}

fn step(ui: &mut Ui, title: &str, lead: &str, body: El<'static>, buttons: Vec<DialogButton>) -> Option<Overlay> {
    let lead = Some(lead).filter(|l| !l.is_empty());
    Some(dialog(ui, id("sync.steps"), title, lead, WIDTH, body, buttons))
}

fn cancel() -> DialogButton<'static> {
    button("Cancel", "sync.cancel", Tone::Plain, false, true)
}

fn again(label: &'static str) -> DialogButton<'static> {
    button(label, "sync.again", Tone::Accent, true, false)
}

fn waiting(ui: &mut Ui) -> El<'static> {
    let accent = ui.theme().accent;
    row().margin(18.0, 0.0, 0.0, 0.0).child(spinner(ui, 28.0, accent))
}

impl Pairing {
    fn again(&mut self) {
        self.attempt = self.sync.pair();
        (self.started, self.help) = (false, false);
        (self.copied, self.yes) = (None, None);
    }

    /// `code` with the time it has left, or `None` while it is being made.
    fn code(&mut self, ui: &mut Ui, cx: &AppCx, code: Option<(&str, Duration)>) -> Option<Overlay> {
        // in a low window the code gets smaller, so the buttons stay on screen
        let page = ui.rect(scroll_id(cx.state.nav.key()));
        let room = (page.map_or(f32::MAX, |r| r.h) - QR_AROUND).min(QR_MAX);
        let th = *ui.theme();
        let strong = TextStyle::albert(15.0, 600).color(th.ink).tabular();
        let small = TextStyle::albert(13.0, 400).color(th.ink(0.52));
        let mut body = col().align_center().margin(20.0, 0.0, 0.0, 0.0);
        let mut buttons = vec![cancel()];
        if let Some((code, left)) = code {
            if ui.clicked(id("sync.copy")) {
                self.copied = Some(copied(code, |t| ui.clipboard.set_text(t)));
            }
            let secs = left.as_secs_f32().ceil() as u64;
            ui.wake_in(left.saturating_sub(Duration::from_secs(secs.saturating_sub(1))));
            let under = (self.copied).unwrap_or("No camera? Copy the code and paste it on your phone.");
            body = body
                .child(qr::picture(code, room).passive(id("sync.qr")))
                .child(text(format!("{}:{:02} left", secs / 60, secs % 60), strong).margin(14.0, 0.0, 0.0, 0.0))
                .child(text(under, small).margin(6.0, 0.0, 0.0, 0.0));
            buttons.push(button("Copy code", "sync.copy", Tone::Plain, false, false));
        } else {
            let wait = spinner(ui, 28.0, th.accent);
            body = body
                .child(col().size(room, room).align_center().justify_center().child(wait))
                .child(text("Making the code…", strong).margin(14.0, 0.0, 0.0, 0.0));
        }
        let lead = "On your phone, open Spotifry, go to Settings > Sync and tap Scan the code. Both must be on the same \
                    Wi-Fi.";
        step(ui, "Scan this with your phone", lead, body, buttons)
    }

    fn digits(&mut self, ui: &mut Ui, v: &SyncView, phone: KeyId, name: &str, digits: &str) -> Option<Overlay> {
        let ready = self.on.ready(ui, (phone, false));
        if ready && ui.clicked(id("sync.match")) {
            self.sync.send(SyncCmd::AnswerPairing(phone, true));
            self.yes = Some(Yes {
                phone,
                name: phone_name(name),
                known: v.phones.iter().any(|(id, ..)| *id == phone),
                cancelled: false,
            });
        }
        let th = *ui.theme();
        let (a, b) = digits.split_at_checked(3).unwrap_or((digits, ""));
        let big = TextStyle::manrope(44.0, 700).color(th.ink).tabular().lines(1);
        let body = col()
            .child(
                row()
                    .justify_center()
                    .margin(18.0, 0.0, 14.0, 0.0)
                    .child(text(format!("{a} {b}"), big)),
            )
            .child(
                text(
                    "If they match, Spotifry saves a backup on this computer, then syncs for the first time.",
                    TextStyle::albert(14.0, 400).color(th.ink(0.6)).line_height(1.5),
                )
                .margin(8.0, 0.0, 0.0, 0.0),
            );
        let buttons = vec![
            button("They don't", "sync.differ", Tone::Plain, false, true),
            // not Enter's: the digits come up by themselves, and a yes needs a look at them
            button("They match", "sync.match", Tone::Accent, false, false),
        ];
        let lead = format!("{} should show the same 6 digits.", phone_name(name));
        let shown = step(ui, "Do the digits match?", &lead, body, buttons);
        // after the dialog, which turns Esc into this click
        if ui.clicked(id("sync.differ")) {
            self.sync.send(SyncCmd::AnswerPairing(phone, false));
            return None;
        }
        shown
    }

    /// From the yes until the phone is saved or refused.
    fn saving(&mut self, ui: &mut Ui) -> Option<Overlay> {
        let yes = self.yes.as_mut()?;
        let ready = self.on.ready(ui, (yes.phone, true));
        let body = waiting(ui);
        if yes.cancelled {
            return step(ui, "Cancelling…", "", body, vec![]);
        }
        let lead = format!(
            "Spotifry saves your library on this computer before it pairs with {}.",
            yes.name
        );
        let shown = step(ui, "Saving a backup", &lead, body, vec![cancel()]);
        if ready && ui.clicked(id("sync.cancel")) {
            yes.cancelled = true;
            self.sync.send(SyncCmd::CancelPairing(self.attempt));
        }
        shown
    }

    fn expired(&mut self, ui: &mut Ui) -> Option<Overlay> {
        let (title, lead, rows);
        if self.help {
            title = "If your phone can't connect";
            lead = "Check these two things, then make a new code.";
            let mut thing = |name, text| item(ui, id(name), name, Some(text), ItemOpts::default(), None).0;
            rows = vec![
                thing(
                    "Wi-Fi",
                    "Put your phone and this computer on the same Wi-Fi. Guest and office Wi-Fi often stop devices from \
                     connecting to each other.",
                ),
                thing(
                    "Firewall",
                    "In this computer's firewall settings, allow port 47821 for both TCP and UDP.",
                ),
            ];
        } else {
            title = "The code has expired";
            lead = "Each code works for 2 minutes. Make a new one and scan it with your phone.";
            let opts = ItemOpts {
                clickable: true,
                ..Default::default()
            };
            let why = "Wi-Fi or a firewall may block it.";
            let (row, help) = item(
                ui,
                id("sync.help"),
                "Phone couldn't connect?",
                Some(why),
                opts,
                Some(action("See what to check", false)),
            );
            self.help = help;
            rows = vec![row.label("See what to check").value(why)];
        }
        let body = section(None, rows).margin(14.0, 0.0, 0.0, 0.0);
        step(ui, title, lead, body, vec![cancel(), again("Make a new code")])
    }

    fn failed(&mut self, ui: &mut Ui, problem: PairProblem, status: &SyncStatus) -> Option<Overlay> {
        let cannot;
        let (title, lead, button) = match problem {
            PairProblem::NoPort => {
                cannot = match status {
                    SyncStatus::PortTaken => "Another app is using port 47821, which sync needs. Close that app, then \
                                              try again. If you don't know which app it is, restart the computer."
                        .into(),
                    SyncStatus::Failed(why) => {
                        format!("{} Try again. If it keeps happening, restart Spotifry.", sentence(why))
                    }
                    // opened meanwhile
                    _ => "Sync can start now. Try again.".into(),
                };
                ("Couldn't start pairing", cannot.as_str(), "Try again")
            }
            PairProblem::NoAddress => (
                "This computer isn't on a local network",
                "Connect it to the same Wi-Fi as your phone, or by cable to the same router, then try again.",
                "Try again",
            ),
            PairProblem::NoBackup => (
                "Couldn't save a backup",
                "Pairing needs one first, so it stopped. Nothing changed. Check that there's room on this computer, then \
                 make a new code.",
                "Make a new code",
            ),
            PairProblem::NotSaved => (
                "Couldn't save the phone",
                "Pairing stopped, and your library didn't change. Restart Spotifry, then make a new code.",
                "Make a new code",
            ),
        };
        step(ui, title, lead, div(), vec![cancel(), again(button)])
    }
}

impl crate::Overlay for Pairing {
    fn belongs_to_page(&self) -> bool {
        true
    }

    fn view(&mut self, ui: &mut Ui, cx: &mut AppCx) -> Option<Overlay> {
        let v = &cx.state.data.sync;
        if v.attempt != self.attempt {
            // still about an earlier pairing
            let shown = self.code(ui, cx, None);
            return shown.filter(|_| !ui.clicked(id("sync.cancel")));
        }
        if let PairingState::Confirm { phone, name, digits } = &v.pairing {
            self.started = true;
            return if self.yes.as_ref().is_some_and(|y| y.phone == *phone) {
                self.saving(ui)
            } else {
                self.digits(ui, v, *phone, name, digits)
            };
        }
        if let Some(yes) = self.yes.as_ref().filter(|y| y.cancelled) {
            // the cancel came too late if the phone is there now
            if yes.known || !v.phones.iter().any(|(id, ..)| *id == yes.phone) {
                return None;
            }
            let ok = button("OK", "sync.ok", Tone::Accent, true, true);
            let title = format!("{} is paired", yes.name);
            let lead = "It was saved before you cancelled. If you don't want to sync with it, unpair it.";
            let shown = step(ui, &title, lead, div(), vec![ok]);
            return shown.filter(|_| !ui.clicked(id("sync.ok")));
        }
        let now = Instant::now();
        let shown = match (&v.pairing, &v.code) {
            (PairingState::Showing { until }, Some(code)) if *until > now => {
                self.started = true;
                self.code(ui, cx, Some((code, *until - now)))
            }
            (PairingState::Showing { .. } | PairingState::Expired, _) => self.expired(ui),
            _ => match v.problem {
                Some(problem) => self.failed(ui, problem, &v.status),
                None if self.started => return None,
                None => self.code(ui, cx, None),
            },
        };
        if ui.clicked(id("sync.again")) {
            self.again();
        }
        shown.filter(|_| !ui.clicked(id("sync.cancel")))
    }
}
