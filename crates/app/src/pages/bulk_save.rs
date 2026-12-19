//! The bulk save question and the end-of-batch toast.

use crate::pages::toast::ToastAction;
use crate::{AppCx, Overlay, Route};
use audio::saving::bulk::{estimate_mb, plan, should_warn};
use engine::widgets::{DialogButton, Tone, dialog};
use engine::{TextStyle, col, id, row, text};
use model::Song;
use std::collections::HashSet;

/// "These 3 songs will save as large lossless files."
pub fn ask_line(n: usize) -> String {
    format!(
        "These {n} song{} will save as large lossless files.",
        if n == 1 { "" } else { "s" }
    )
}

fn saved_ids(cx: &AppCx) -> HashSet<String> {
    cx.db.saved_ids().unwrap_or_default().into_iter().map(|i| i.0).collect()
}

fn start(cx: &mut AppCx, songs: Vec<Song>, export: bool, normal_quality: bool) {
    let said = cx.bulk.start(songs, &saved_ids(cx), export, normal_quality);
    let view = ToastAction {
        label: "View".into(),
        run: Box::new(|cx: &mut AppCx| cx.nav.go(Route::Saving)),
    };
    cx.toasts.show(said, Some(view));
}

/// Saves the songs, asking first when Lossless is on and something is left to save.
/// shortcut: the saved-ids read is a quick local query on the UI thread, not a Job; move it if the library grows huge.
pub fn save_many(cx: &mut AppCx, songs: Vec<Song>, export: bool) {
    let to_save = plan(&songs, &saved_ids(cx)).to_save;
    let add_ons = sources::lossless::parse_add_ons(&cx.settings.add_ons_raw().unwrap_or_default());
    let lossless = sources::lossless::lossless_on(cx.settings.monochrome(), &add_ons);
    if should_warn(lossless, to_save.len()) {
        cx.overlays.open(Box::new(LosslessDialog { songs: to_save, export }));
    } else {
        start(cx, songs, export, false);
    }
}

/// Each finished batch becomes a toast; one with failures offers "Try again".
pub fn show_batch_ends(cx: &mut AppCx) {
    let rx = cx.toasts.batches.get_or_insert_with(|| cx.bulk.batch_done());
    let mut ended = vec![];
    while let Ok(b) = rx.try_recv() {
        ended.push(b);
    }
    for b in ended {
        let again = (!b.retry.is_empty()).then(|| {
            let retry = b.retry;
            ToastAction {
                label: "Try again".into(),
                run: Box::new(move |cx: &mut AppCx| save_many(cx, retry, false)),
            }
        });
        cx.toasts.show(b.text, again);
    }
}

pub struct LosslessDialog {
    songs: Vec<Song>,
    export: bool,
}

impl Overlay for LosslessDialog {
    fn view(&mut self, ui: &mut engine::Ui, cx: &mut AppCx) -> Option<engine::Overlay> {
        let th = *ui.theme();
        let line = |name: &str, lossless: bool| {
            row()
                .margin(4.0, 0.0, 4.0, 0.0)
                .child(text(name.to_string(), TextStyle::albert(14.0, 600).color(th.ink)).grow(1.0))
                .child(text(
                    format!("about {} MB", estimate_mb(&self.songs, lossless)),
                    TextStyle::albert(14.0, 400).color(th.ink(0.6)),
                ))
        };
        let body = col()
            .margin(14.0, 0.0, 0.0, 0.0)
            .pad(12.0, 12.0, 12.0, 12.0)
            .radius(10.0)
            .bg(th.ink(0.06))
            .child(line("In Lossless", true))
            .child(line("Normal quality", false));
        let b = |label, key, tone, primary, cancel| DialogButton {
            id: id(key),
            label,
            tone,
            primary,
            cancel,
        };
        let buttons = vec![
            b("Cancel", "app.bulk.cancel", Tone::Plain, false, true),
            b("Save in normal quality", "app.bulk.normal", Tone::Plain, false, false),
            b("Save in Lossless", "app.bulk.lossless", Tone::Accent, true, false),
        ];
        let lead = ask_line(self.songs.len());
        let shown = dialog(ui, id("app.bulk"), "Lossless is on", Some(&lead), 480.0, body, buttons);
        if ui.clicked(id("app.bulk.cancel")) {
            return None;
        }
        for (key, normal) in [("app.bulk.normal", true), ("app.bulk.lossless", false)] {
            if ui.clicked(id(key)) {
                start(cx, std::mem::take(&mut self.songs), self.export, normal);
                return None;
            }
        }
        Some(shown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;

    #[test]
    fn asks_only_with_lossless_and_songs_to_save() {
        testkit::with_fake_cx(|cx| {
            let songs: Vec<Song> = ["a", "b", "c"].map(testkit::song).into();
            cx.settings.set_monochrome(true);
            save_many(cx, songs.clone(), false);
            assert!(cx.overlays.is_open());
            assert!(cx.toasts.current().is_none());
            cx.overlays.close_all();
            cx.settings.set_monochrome(false);
            save_many(cx, songs, false);
            assert!(!cx.overlays.is_open());
            assert_eq!(cx.toasts.current(), Some("Saving 3 songs."));
        });
    }

    #[test]
    fn ask_words() {
        assert_eq!(ask_line(3), "These 3 songs will save as large lossless files.");
        assert_eq!(ask_line(1), "These 1 song will save as large lossless files.");
    }

    #[test]
    fn batch_end_with_failures_offers_retry() {
        testkit::with_fake_cx(|cx| {
            cx.bulk = audio::saving::bulk::BulkSave::new(
                cx.rt.clone(),
                std::sync::Arc::new(|_, _| Box::pin(async {})),
                std::sync::Arc::new(|_| Box::pin(async { audio::DownloadState::Failed("no".into()) })),
                std::sync::Arc::new(|_| Box::pin(async { None })),
            );
            show_batch_ends(cx); // makes the receiver before the batch
            save_many(cx, vec![testkit::song("x")], false);
            for _ in 0..200 {
                show_batch_ends(cx);
                if cx.toasts.current() == Some("1 song didn\u{2019}t save") {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert_eq!(cx.toasts.current(), Some("1 song didn\u{2019}t save"));
            assert!(cx.toasts.has_action("Try again"));
        });
    }
}
