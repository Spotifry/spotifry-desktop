//! Name, confirm and note dialogs. The engine's `dialog` draws the frame, veil, Enter and Esc.

use crate::{AppCx, Overlay, Route};
use engine::widgets::{DialogButton, FieldOpts, Tone, dialog, text_field};
use engine::{TextStyle, col, div, id};
use model::{PlaylistId, Song};
use store::{NAME_MAX, NOTE_MAX, SongNote, clean_name, clean_note, cut_name};

const WIDTH: f32 = 440.0;

type NameDone = Box<dyn FnOnce(&mut AppCx, String) + Send>;
type ConfirmDone = Box<dyn FnOnce(&mut AppCx) + Send>;

/// The trimmed name, or `None` while it is blank.
pub fn name_result(raw: &str) -> Option<String> {
    Some(clean_name(raw, NAME_MAX)).filter(|n| !n.is_empty())
}

/// What the note field holds after typing: one line, at most `NOTE_MAX`.
pub fn note_input(raw: &str) -> String {
    let one_line = raw.replace(['\r', '\n'], " ");
    cut_name(&one_line, NOTE_MAX).to_string()
}

pub fn note_title(song_title: &str) -> String {
    format!("Note for {song_title}")
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Saves the note; an empty one deletes it.
pub fn save_note(cx: &mut AppCx, song: &Song, raw: &str) {
    let text = clean_note(raw);
    let saved = if text.is_empty() {
        cx.db.delete_note(&song.id.0)
    } else {
        cx.db.put_note(&SongNote {
            song_id: song.id.clone(),
            text,
            edited_at: now_ms(),
        })
    };
    // a note that did not save is not worth a dialog of its own; the next open shows what is stored
    let _ = saved;
}

pub(crate) fn button(label: &'static str, key: &str, tone: Tone, primary: bool, cancel: bool) -> DialogButton<'static> {
    DialogButton {
        id: id(key),
        label,
        tone,
        primary,
        cancel,
    }
}

pub struct NameDialog {
    title: String,
    confirm: String,
    value: String,
    done: Option<NameDone>,
}

impl NameDialog {
    pub fn new(
        title: &str,
        confirm: &str,
        initial: &str,
        done: impl FnOnce(&mut AppCx, String) + Send + 'static,
    ) -> Self {
        Self {
            title: title.into(),
            confirm: confirm.into(),
            value: initial.into(),
            done: Some(Box::new(done)),
        }
    }
}

impl Overlay for NameDialog {
    fn view(&mut self, ui: &mut engine::Ui, cx: &mut AppCx) -> Option<engine::Overlay> {
        let accent = ui.theme().accent;
        let opts = FieldOpts {
            max_len: NAME_MAX,
            autofocus: true,
            ..Default::default()
        };
        let (field, _) = text_field(ui, id("app.dlg.field"), &mut self.value, opts);
        let body = col()
            .margin(22.0, 0.0, 0.0, 0.0)
            .child(col().pad(8.0, 0.0, 8.0, 0.0).child(field))
            .child(div().h(1.5).bg(accent));
        let buttons = vec![
            button("Cancel", "app.dlg.cancel", Tone::Plain, false, true),
            DialogButton {
                id: id("app.dlg.ok"),
                label: &self.confirm,
                tone: Tone::Accent,
                primary: true,
                cancel: false,
            },
        ];
        let shown = dialog(ui, id("app.dlg"), &self.title, None, WIDTH, body, buttons);
        if ui.clicked(id("app.dlg.cancel")) {
            return None;
        }
        if ui.clicked(id("app.dlg.ok"))
            && let Some(name) = name_result(&self.value)
        {
            if let Some(done) = self.done.take() {
                done(cx, name);
            }
            return None;
        }
        Some(shown)
    }
}

pub struct ConfirmDialog {
    title: String,
    text: String,
    confirm: String,
    done: Option<ConfirmDone>,
}

impl ConfirmDialog {
    pub fn new(title: &str, text: &str, confirm: &str, done: impl FnOnce(&mut AppCx) + Send + 'static) -> Self {
        Self {
            title: title.into(),
            text: text.into(),
            confirm: confirm.into(),
            done: Some(Box::new(done)),
        }
    }
}

impl Overlay for ConfirmDialog {
    fn view(&mut self, ui: &mut engine::Ui, cx: &mut AppCx) -> Option<engine::Overlay> {
        let buttons = vec![
            button("Cancel", "app.dlg.cancel", Tone::Plain, false, true),
            DialogButton {
                id: id("app.dlg.ok"),
                label: &self.confirm,
                tone: Tone::Danger,
                primary: true,
                cancel: false,
            },
        ];
        let shown = dialog(ui, id("app.dlg"), &self.title, Some(&self.text), WIDTH, div(), buttons);
        if ui.clicked(id("app.dlg.cancel")) {
            return None;
        }
        if ui.clicked(id("app.dlg.ok")) {
            if let Some(done) = self.done.take() {
                done(cx);
            }
            return None;
        }
        Some(shown)
    }
}

pub struct NoteDialog {
    song: Song,
    value: String,
    had_note: bool,
}

impl NoteDialog {
    pub fn new(song: &Song, initial: &str) -> Self {
        Self {
            song: song.clone(),
            value: note_input(initial),
            had_note: !clean_note(initial).is_empty(),
        }
    }
}

impl Overlay for NoteDialog {
    fn view(&mut self, ui: &mut engine::Ui, cx: &mut AppCx) -> Option<engine::Overlay> {
        let th = *ui.theme();
        let opts = FieldOpts {
            placeholder: "What this song means to you",
            style: TextStyle::albert(15.0, 400).color(th.ink(0.85)).line_height(1.5),
            max_len: NOTE_MAX,
            multi_line: Some(4),
            autofocus: true,
            ..Default::default()
        };
        let (field, _) = text_field(ui, id("app.dlg.field"), &mut self.value, opts);
        let typed = note_input(&self.value);
        if typed != self.value {
            self.value = typed;
        }
        let body = col().margin(22.0, 0.0, 0.0, 0.0).child(
            div()
                .min_h(84.0)
                .pad(12.0, 14.0, 12.0, 14.0)
                .radius(10.0)
                .border(1.0, th.ink(0.16))
                .child(field),
        );
        let mut buttons = vec![];
        if self.had_note {
            buttons.push(button("Delete", "app.dlg.delete", Tone::Danger, false, false));
        }
        buttons.push(button("Cancel", "app.dlg.cancel", Tone::Plain, false, true));
        buttons.push(button("Save", "app.dlg.ok", Tone::Accent, true, false));
        let title = note_title(&self.song.title);
        let lead = "Only you see it. It shows under the song in Now playing.";
        let shown = dialog(ui, id("app.dlg"), &title, Some(lead), WIDTH, body, buttons);
        if ui.clicked(id("app.dlg.cancel")) {
            return None;
        }
        if ui.clicked(id("app.dlg.delete")) {
            save_note(cx, &self.song, "");
            return None;
        }
        if ui.clicked(id("app.dlg.ok")) {
            save_note(cx, &self.song, &self.value);
            return None;
        }
        Some(shown)
    }
}

/// "Delete this playlist?" confirmed: the playlist, its cover file, then back.
pub fn remove_playlist(cx: &mut AppCx, id: PlaylistId) {
    let cover = cx.db.cover_of(id).ok().flatten();
    if cx.db.delete_playlist(id).is_ok() {
        cx.store.covers.delete(cover.as_deref());
        cx.nav.back();
    }
}

pub fn delete_playlist_dialog(id: PlaylistId) -> ConfirmDialog {
    ConfirmDialog::new(
        "Delete this playlist?",
        "The songs stay saved. Only the playlist goes.",
        "Delete",
        move |cx| remove_playlist(cx, id),
    )
}

pub fn rename_playlist_dialog(id: PlaylistId, name: &str) -> NameDialog {
    NameDialog::new("Rename playlist", "Rename", name, move |cx, name| {
        let _ = cx.db.rename_playlist(id, &name);
    })
}

/// Makes the playlist `name`; with `then_add` the song goes in and a toast offers Undo.
pub fn make_playlist(cx: &mut AppCx, name: &str, then_add: Option<&Song>, open_after: bool) {
    let now = now_ms();
    let Ok(id) = cx.db.create_playlist(name, now) else {
        return;
    };
    if let Some(song) = then_add {
        let added = cx
            .db
            .upsert_song(song)
            .and_then(|()| cx.db.add_to_playlist(id, &song.id.0, now));
        if added.is_ok() {
            let undo_db = cx.db.clone();
            cx.toasts.show_undo(
                format!("Made {name}. Added {}.", song.title),
                move |_| {
                    let _ = undo_db.delete_playlist(id);
                },
                |_, _| {},
            );
        }
    }
    if open_after {
        cx.nav.go(Route::Playlist(id));
    }
}

/// `open_after`: go to the new playlist.
pub fn new_playlist_dialog(then_add: Option<Song>, open_after: bool) -> NameDialog {
    NameDialog::new("New playlist", "Create", "", move |cx, name| {
        make_playlist(cx, &name, then_add.as_ref(), open_after);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{self, song};

    #[test]
    fn names_are_trimmed_and_blank_refused() {
        assert_eq!(name_result("  Rainy days "), Some("Rainy days".into()));
        assert_eq!(name_result("   "), None);
    }

    #[test]
    fn note_typing_keeps_one_line_and_140() {
        let s = note_input(&"a\nb".repeat(100));
        assert!(!s.contains('\n'));
        assert_eq!(s.chars().count(), 140);
    }

    #[test]
    fn empty_note_deletes() {
        testkit::with_fake_cx(|cx| {
            save_note(cx, &song("x"), "hi");
            assert_eq!(cx.db.note("x").unwrap(), Some("hi".into()));
            save_note(cx, &song("x"), "   ");
            assert_eq!(cx.db.note("x").unwrap(), None);
        });
    }

    #[test]
    fn note_title_names_the_song() {
        assert_eq!(note_title("Love Galore"), "Note for Love Galore");
    }

    #[test]
    fn delete_playlist_removes_cover_file() {
        testkit::with_fake_cx(|cx| {
            let id = cx.db.create_playlist("Mix", 1).unwrap();
            let name = cx.store.covers.save(id, b"jpeg", 1).unwrap();
            cx.db.set_cover(id, Some(&name)).unwrap();
            assert!(cx.store.covers.file(Some(&name)).is_some());
            remove_playlist(cx, id);
            assert!(cx.db.playlist(id).unwrap().is_none());
            assert!(cx.store.covers.file(Some(&name)).is_none());
            assert_eq!(cx.nav.queued(), [crate::NavMsg::Back]);
        });
    }

    #[test]
    fn new_playlist_can_open_it() {
        testkit::with_fake_cx(|cx| {
            make_playlist(cx, "Gym", Some(&song("a")), true);
            let all = cx.db.playlists().unwrap();
            assert_eq!(all.len(), 1);
            assert_eq!(all[0].playlist.name, "Gym");
            assert_eq!(
                cx.nav.queued(),
                [crate::NavMsg::Go(Route::Playlist(all[0].playlist.id))]
            );
            assert!(cx.toasts.current().unwrap().starts_with("Made Gym. Added"));
        });
    }
}
