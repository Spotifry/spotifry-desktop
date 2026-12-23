//! "Remove these from this computer?": asked when a sync would take a lot away here.

use super::phone_name;
use crate::pages::dialogs::button;
use crate::pages::kit::count;
use crate::{AppCx, SyncCmd};
use engine::widgets::{Tone, dialog};
use engine::{El, TextStyle, Ui, col, id, row, text};
use platform::sync::KeyId;
use store::Loss;

/// How long something new refuses answers, so a click or key meant for what was there before is none.
pub(crate) const SETTLE: f32 = 0.5;

pub(super) struct Settled<T> {
    shown: Option<T>,
    since: f32,
}

impl<T> Default for Settled<T> {
    fn default() -> Self {
        Settled {
            shown: None,
            since: 0.0,
        }
    }
}

impl<T: PartialEq> Settled<T> {
    /// Told every frame what is on screen; whether that takes answers yet.
    pub fn ready(&mut self, ui: &mut Ui, now: T) -> bool {
        if self.shown.as_ref() != Some(&now) {
            self.shown = Some(now);
            self.since = ui.time();
            ui.blur();
        }
        ui.time() - self.since >= SETTLE
    }
}

#[derive(Default)]
pub(crate) struct RemovalQuestion {
    on: Settled<(KeyId, Loss)>,
}

pub(super) fn losses(loss: &Loss) -> Vec<(String, &'static str)> {
    [
        (loss.songs, "song in a playlist", "songs in playlists"),
        (loss.playlists, "playlist", "playlists"),
        (
            loss.notes,
            "note, trim, artist or station",
            "notes, trims, artists and stations",
        ),
    ]
    .into_iter()
    .filter(|(n, ..)| *n > 0)
    .map(|(n, one, many)| (count(n.into()), if n == 1 { one } else { many }))
    .collect()
}

impl RemovalQuestion {
    pub fn is_open(&self) -> bool {
        self.on.shown.is_some()
    }

    /// Open for as long as the state asks: only an answer closes it.
    pub fn view(&mut self, ui: &mut Ui, cx: &mut AppCx) -> Option<engine::Overlay> {
        let v = &cx.state.data.sync;
        let Some((phone, loss)) = v.asking else {
            self.on = Settled::default();
            return None;
        };
        let ready = self.on.ready(ui, (phone, loss));
        let (keep, remove) = (id("sync.keep"), id("sync.remove"));
        if ready && (ui.clicked(keep) || ui.clicked(remove)) {
            cx.sync.send(SyncCmd::Remove(phone, ui.clicked(remove)));
            // still on screen until sync has taken the answer
            self.on.since = ui.time();
        }
        let known = v.phones.iter().find(|(id, ..)| *id == phone);
        let name = known.map_or("your phone".into(), |(_, name, _)| phone_name(name));
        let th = *ui.theme();
        let ink = TextStyle::albert(15.0, 400).color(th.ink);
        let lines = losses(&loss);
        let digits = lines.iter().map(|(n, _)| n.len()).max().unwrap_or(0);
        let list: Vec<El> = (lines.into_iter())
            .map(|(n, what)| {
                let n = text(n, TextStyle::albert(15.0, 700).color(th.ink).tabular().lines(1));
                row()
                    .gap(14.0)
                    .pad(6.0, 0.0, 6.0, 0.0)
                    .child(
                        row()
                            .w((digits as f32 * 9.0).max(24.0))
                            .no_shrink()
                            .justify_end()
                            .child(n),
                    )
                    .child(text(what, ink.clone()))
            })
            .collect();
        let after = text(
            "Saved song files stay on this computer. Nothing syncs until you choose.",
            TextStyle::albert(14.0, 400).color(th.ink(0.6)).line_height(1.5),
        );
        let body = col()
            .child(col().margin(16.0, 0.0, 14.0, 0.0).children(list))
            .child(after.margin(8.0, 0.0, 0.0, 0.0));
        let lead =
            format!("They are no longer on {name}. Remove them here too, or keep them and put them back on the phone.");
        Some(dialog(
            ui,
            id("sync.removal"),
            "Remove these from this computer?",
            Some(&lead),
            super::pairing::WIDTH,
            body,
            // neither is what Enter or Esc presses
            vec![
                button("Keep and put back", "sync.keep", Tone::Plain, false, false),
                button("Remove here", "sync.remove", Tone::Danger, false, false),
            ],
        ))
    }
}
