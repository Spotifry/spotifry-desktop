//! Settings group History & privacy: recent searches, listening history.

use super::SettingsPage;
use crate::AppCx;
use crate::pages::dialogs::ConfirmDialog;
use crate::pages::kit::{ItemOpts, action, item, section};
use engine::{El, Ui, id};

#[derive(Default)]
pub struct HistoryState {
    // rows borrow their words from the page
    searches: String,
}

pub fn searches_line(n: usize) -> String {
    if n == 0 {
        "Nothing to clear".into()
    } else {
        format!("{n} kept")
    }
}

/// Empties history, plays and listens; saved songs and playlists stay.
fn clear_listening(cx: &mut AppCx) {
    if let Err(e) = cx.db.clear_listening() {
        log::warn!("could not clear the listening history: {e}");
    }
}

fn clear_dialog() -> ConfirmDialog {
    ConfirmDialog::new(
        "Clear listening history?",
        "Empties Recently played, Most played and your listening. Saved songs and playlists stay.",
        "Clear",
        clear_listening,
    )
}

pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx, page: &'a mut SettingsPage) -> El<'a> {
    let n = cx.store.recent_searches.list().len();
    page.history.searches = searches_line(n);
    let line = page.history.searches.as_str();

    let (searches, clear_searches) = item(
        ui,
        id("history.searches"),
        "Clear recent searches",
        Some(line),
        ItemOpts {
            clickable: n > 0,
            ..Default::default()
        },
        (n > 0).then(|| action("Clear", false)),
    );
    if clear_searches && n > 0 {
        cx.store.recent_searches.clear();
    }
    let (listening, clear) = item(
        ui,
        id("history.listening"),
        "Clear listening history",
        Some("Empties Recently played, Most played and your listening"),
        ItemOpts {
            danger: true,
            clickable: true,
            ..Default::default()
        },
        Some(action("Clear", true)),
    );
    if clear {
        cx.overlays.open(Box::new(clear_dialog()));
    }

    section(None, vec![searches, listening])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{self, song};

    #[test]
    fn searches_line_words() {
        assert_eq!(searches_line(0), "Nothing to clear");
        assert_eq!(searches_line(6), "6 kept");
    }

    #[test]
    fn clearing_history_empties_listening() {
        testkit::with_fake_cx(|cx| {
            let s = song("a");
            cx.db.record_played(&s, 10).unwrap();
            cx.db.count_play("a", 10).unwrap();
            cx.db
                .insert_listen(&store::Listen {
                    started_at: 10,
                    song_id: s.id.clone(),
                    seconds_heard: 30,
                    skipped: false,
                })
                .unwrap();
            cx.db.upsert_song(&song("b")).unwrap();
            cx.db.create_playlist("Mix", 1).unwrap();
            cx.db.mark_saved("b", std::path::Path::new("/x.mp3"), None, 1).unwrap();
            clear_listening(cx);
            assert!(cx.db.recent().unwrap().is_empty());
            assert!(cx.db.all_plays().unwrap().is_empty());
            assert!(cx.db.all_listens().unwrap().is_empty());
            assert_eq!(cx.db.saved_count().unwrap(), 1);
            assert_eq!(cx.db.playlists().unwrap().len(), 1);
        });
    }

    #[test]
    fn view_builds() {
        testkit::with_fake_cx(|cx| {
            let mut p = SettingsPage::new(cx);
            let mut ui = engine::testing::ui_only();
            let _ = view(&mut ui, cx, &mut p);
        });
    }
}
