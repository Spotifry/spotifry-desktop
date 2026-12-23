//! Backup and restore steps and their dialogs.

use crate::pages::kit::Job;
use crate::{AppCx, Effect, Msg};
use engine::widgets::{DialogButton, Tone, dialog, spinner};
use engine::{Overlay, Ui, div, id};
use store::{BackupFile, StoreError, backup_file_name};

const WIDTH: f32 = 440.0;
const NOTE_FAILED: &str = "Couldn't restore";

#[derive(Debug, Default, PartialEq)]
pub enum BackupStep {
    #[default]
    None,
    Working(String),
    Note {
        title: String,
        text: String,
    },
    Confirm {
        file: Box<BackupFile>,
        unusable: usize,
    },
}

type Saved = Option<Result<BackupFile, StoreError>>;
type Read = Option<Result<(BackupFile, usize), StoreError>>;

#[derive(Default)]
pub struct BackupFlow {
    pub step: BackupStep,
    saving: Option<Job<Saved>>,
    reading: Option<Job<Read>>,
    restoring: Option<Job<Option<Failure>>>,
    restored: bool,
}

fn note(title: &str, text: &str) -> BackupStep {
    BackupStep::Note {
        title: title.into(),
        text: text.into(),
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn backups(s: &store::Store) -> store::Backups {
    s.backups(concat!("desktop-", env!("CARGO_PKG_VERSION")))
}

pub fn confirm_text(summary: &str, unusable: usize) -> String {
    let skipped = match unusable {
        0 => String::new(),
        1 => " 1 setting in the file can't be used here and stays as it is.".into(),
        n => format!(" {n} settings in the file can't be used here and stay as they are."),
    };
    format!(
        "{summary}.\n\nThese join what's on this computer; nothing newer is overwritten. Your settings are replaced by the ones in the backup.{skipped} The app restarts, so music stops."
    )
}

pub fn saved_note(summary: &str) -> BackupStep {
    note(
        "Backup saved",
        &format!("Saved {summary}. It holds your listening history, so keep it somewhere private."),
    )
}

pub fn read_failed(e: &StoreError) -> BackupStep {
    match e {
        StoreError::Backup(msg) => note(NOTE_FAILED, msg),
        _ => note(NOTE_FAILED, "Couldn't open that file. Nothing was changed."),
    }
}

pub fn restore_failed(e: &StoreError) -> BackupStep {
    match e {
        StoreError::PartlyApplied(_) => note(
            "Restored only in part",
            "Your playlists, songs and history were added, but your settings or trims may not have been. Restoring the same file again is safe.",
        ),
        _ => note(NOTE_FAILED, "Something went wrong, so nothing was added. Try again."),
    }
}

/// Restores while sync stands still. After a success it stays still: the app restarts, and a sync in between would write
/// to files the new store has already read.
pub async fn restore_alone(store: store::Store, sync: crate::PhoneSync, file: BackupFile) -> store::Result<usize> {
    sync.stop().await;
    let done = tokio::task::spawn_blocking(move || backups(&store).restore(&file, now_ms()))
        .await
        .unwrap_or_else(|_| Err(StoreError::Io(std::io::ErrorKind::Other.into())));
    if done.is_err() {
        sync.go_on();
    }
    done
}

/// Why a restore failed. If no dialog reads it, because that is gone, the message line shows it.
struct Failure {
    error: Option<StoreError>,
    post: crate::Post,
}

impl Failure {
    fn read(mut self) -> Option<StoreError> {
        self.error.take()
    }
}

impl Drop for Failure {
    fn drop(&mut self) {
        let text = match &self.error {
            None => return,
            Some(StoreError::PartlyApplied(_)) => {
                "The backup was restored only in part. Restoring the same file again is safe."
            }
            Some(_) => "Couldn't restore the backup. Nothing was added.",
        };
        let (text, action) = (text.into(), None);
        self.post.send(Msg::Run(Box::new(Effect::Toast { text, action })));
    }
}

impl BackupFlow {
    pub fn save(&mut self, cx: &mut AppCx) {
        let store = cx.store.clone();
        let name = backup_file_name(jiff::Zoned::now().date());
        self.step = BackupStep::Working("Saving your backup…".into());
        self.saving = Some(Job::spawn(cx, async move {
            let path = platform::files::save_backup("Save backup", &name).await?;
            let made = tokio::task::spawn_blocking(move || backups(&store).save_to(&path, now_ms())).await;
            Some(made.unwrap_or_else(|_| Err(StoreError::Io(std::io::ErrorKind::Other.into()))))
        }));
    }

    pub fn choose(&mut self, cx: &mut AppCx) {
        let store = cx.store.clone();
        self.step = BackupStep::Working("Reading the backup…".into());
        self.reading = Some(Job::spawn(cx, async move {
            let path = platform::files::open_backup("Restore backup").await?;
            let read = tokio::task::spawn_blocking(move || backups(&store).read_from(&path)).await;
            Some(read.unwrap_or_else(|_| Err(StoreError::Io(std::io::ErrorKind::Other.into()))))
        }));
    }

    pub fn restore(&mut self, cx: &mut AppCx, file: BackupFile) {
        self.step = BackupStep::Working("Restoring…".into());
        let restore = restore_alone(cx.store.clone(), cx.sync.clone(), file);
        let post = cx.post.clone();
        self.restoring = Some(Job::spawn(cx, async move {
            let done = restore.await;
            // from here, because this dialog can be gone by now
            let error = done.map(|_| post.send(Msg::Restart)).err();
            error.map(|e| Failure { error: Some(e), post })
        }));
    }

    fn poll(&mut self) {
        if let Some(done) = self.saving.as_mut().and_then(Job::take) {
            self.saving = None;
            self.step = match done {
                None => BackupStep::None,
                Some(Ok(file)) => saved_note(&file.summary()),
                Some(Err(_)) => note(
                    "Couldn't save the backup",
                    "Check that there's room on this computer, then try again.",
                ),
            };
        }
        if let Some(done) = self.reading.as_mut().and_then(Job::take) {
            self.reading = None;
            self.step = match done {
                None => BackupStep::None,
                Some(Ok((file, unusable))) => BackupStep::Confirm {
                    file: Box::new(file),
                    unusable,
                },
                Some(Err(e)) => read_failed(&e),
            };
        }
        if let Some(done) = self.restoring.as_mut().and_then(Job::take) {
            self.restoring = None;
            match done.and_then(Failure::read) {
                None => self.restored = true,
                Some(e) => self.step = restore_failed(&e),
            }
        }
    }

    /// The open dialog, if any; the caller hands it to `Ui::overlay` every frame.
    pub fn view(&mut self, ui: &mut Ui, cx: &mut AppCx) -> Option<Overlay> {
        self.poll();
        let ok = |label, key, tone, primary, cancel| DialogButton {
            id: id(key),
            label,
            tone,
            primary,
            cancel,
        };
        match &self.step {
            BackupStep::None => None,
            BackupStep::Working(text) => {
                let accent = ui.theme().accent;
                let body = engine::row()
                    .margin(18.0, 0.0, 0.0, 0.0)
                    .child(spinner(ui, 28.0, accent));
                Some(dialog(ui, id("app.backup"), text, None, WIDTH, body, vec![]))
            }
            BackupStep::Note { title, text } => {
                let shown = dialog(
                    ui,
                    id("app.backup"),
                    title,
                    Some(text),
                    WIDTH,
                    div(),
                    vec![ok("OK", "app.backup.ok", Tone::Accent, true, true)],
                );
                if ui.clicked(id("app.backup.ok")) {
                    self.step = BackupStep::None;
                    return None;
                }
                Some(shown)
            }
            BackupStep::Confirm { file, unusable } => {
                let text = confirm_text(&file.summary(), *unusable);
                let buttons = vec![
                    ok("Cancel", "app.backup.cancel", Tone::Plain, false, true),
                    ok("Restore", "app.backup.restore", Tone::Accent, true, false),
                ];
                let shown = dialog(
                    ui,
                    id("app.backup"),
                    "Restore this backup?",
                    Some(&text),
                    WIDTH,
                    div(),
                    buttons,
                );
                if ui.clicked(id("app.backup.cancel")) {
                    self.step = BackupStep::None;
                    return None;
                }
                if ui.clicked(id("app.backup.restore"))
                    && let BackupStep::Confirm { file, .. } = std::mem::take(&mut self.step)
                {
                    self.restore(cx, *file);
                    return None;
                }
                Some(shown)
            }
        }
    }
}

impl crate::host::Overlay for BackupFlow {
    fn view(&mut self, ui: &mut Ui, cx: &mut AppCx) -> Option<Overlay> {
        BackupFlow::view(self, ui, cx).filter(|_| !self.restored)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{Services, UserEvent, testkit};
    use std::time::Duration;
    use tokio::sync::mpsc::UnboundedReceiver;

    pub(crate) type Inbox = UnboundedReceiver<UserEvent>;

    pub(crate) fn with_services(test: impl FnOnce(&tokio::runtime::Runtime, &mut Services, &mut Inbox)) {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (mut services, mut inbox) = testkit::fake_services(rt.handle());
        test(&rt, &mut services, &mut inbox);
        drop(services);
        rt.shutdown_background();
    }

    pub(crate) fn cx_of<T>(s: &Services, state: &crate::AppState, f: impl FnOnce(&mut AppCx) -> T) -> T {
        let (mut overlays, mut toasts) = Default::default();
        f(&mut AppCx::new(s, state, &mut overlays, &mut toasts, None))
    }

    /// A restore that never ends.
    pub(crate) fn endless(cx: &AppCx) -> BackupFlow {
        BackupFlow {
            restoring: Some(Job::spawn(cx, std::future::pending())),
            ..Default::default()
        }
    }

    impl BackupFlow {
        pub(crate) fn is_restoring(&self) -> bool {
            self.restoring.is_some()
        }
    }

    pub(crate) fn restarts_once(rt: &tokio::runtime::Runtime, inbox: &mut Inbox) {
        let mut next = |ms| rt.block_on(async { tokio::time::timeout(Duration::from_millis(ms), inbox.recv()).await });
        assert!(matches!(next(10_000), Ok(Some(UserEvent::Msg(Msg::Restart)))));
        assert!(next(300).is_err(), "only one restart");
    }

    /// The message line speaks only when no dialog did, also if the dialog goes after the restore failed.
    #[test]
    fn a_failure_is_told_once() {
        with_services(|_, s, inbox| {
            let failure = || Failure {
                error: Some(StoreError::PartlyApplied(Box::new(StoreError::Io(
                    std::io::ErrorKind::Other.into(),
                )))),
                post: s.post.clone(),
            };
            assert!(failure().read().is_some());
            assert!(inbox.try_recv().is_err());
            drop(failure());
            let said = inbox.try_recv().unwrap();
            assert!(matches!(said, UserEvent::Msg(Msg::Run(e))
                if matches!(&*e, Effect::Toast { text, .. } if text.contains("only in part"))));
        });
    }

    fn playing(id: &str) -> crate::AppState {
        let mut state = testkit::fake_state();
        state.player = model::PlayerState {
            song: Some(testkit::song(id)),
            queue: vec![testkit::song(id)],
            ..Default::default()
        };
        state
    }

    #[test]
    fn a_song_change_during_a_restore_still_restarts() {
        with_services(|rt, s, inbox| {
            let mut ui = engine::testing::ui_only();
            let file = s.store.backups("t").build(1).unwrap();
            let (mut overlays, mut toasts) = Default::default();
            for song in ["a", "b"] {
                let state = playing(song);
                let mut cx = AppCx::new(s, &state, &mut overlays, &mut toasts, None);
                if song == "a" {
                    let mut flow = BackupFlow::default();
                    flow.restore(&mut cx, file.clone());
                    cx.overlays.open(Box::new(flow));
                }
                crate::pages::now_playing::close_menus_on_song_change(&mut ui, &mut cx);
                assert_eq!(cx.overlays.is_open(), song == "a");
            }
            restarts_once(rt, inbox);
        });
    }

    #[test]
    fn an_open_dialog_restarts_once_and_closes() {
        with_services(|rt, s, inbox| {
            let mut ui = engine::testing::ui_only();
            let file = s.store.backups("t").build(1).unwrap();
            let state = testkit::fake_state();
            let (mut overlays, mut toasts) = Default::default();
            let mut cx = AppCx::new(s, &state, &mut overlays, &mut toasts, None);
            let mut flow = BackupFlow::default();
            flow.restore(&mut cx, file);
            cx.overlays.open(Box::new(flow));
            let until = std::time::Instant::now() + Duration::from_secs(2);
            while cx.overlays.is_open() && std::time::Instant::now() < until {
                crate::host::draw_overlays(&mut ui, &mut cx);
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(!cx.overlays.is_open(), "the dialog stays over the restarted app");
            assert_eq!(cx.into_queued(), []);
            restarts_once(rt, inbox);
        });
    }

    #[test]
    fn a_failed_restore_without_its_dialog_says_so_and_lets_sync_go_on() {
        with_services(|rt, s, inbox| {
            let dir = tempfile::tempdir().unwrap();
            let paths = store::DataPaths::at(dir.path().to_path_buf());
            let sql = paths.music_db();
            s.store = store::Store::open(paths).unwrap();
            s.sync = crate::PhoneSync::start(rt.handle(), s.store.clone(), testkit::sync_options());
            let playlist = s.store.db.create_playlist("P", 1).unwrap();
            let file = s.store.backups("t").build(1).unwrap();
            s.store.db.delete_playlist(playlist).unwrap();
            let refuse = "CREATE TRIGGER no BEFORE INSERT ON playlists BEGIN SELECT RAISE(ABORT, 'no'); END";
            rusqlite::Connection::open(sql).unwrap().execute_batch(refuse).unwrap();
            cx_of(s, &testkit::fake_state(), |cx| BackupFlow::default().restore(cx, file));
            let view = s.sync.view();
            let until = std::time::Instant::now() + Duration::from_secs(10);
            while view.borrow().code.is_none() && view.borrow().problem.is_none() {
                assert!(std::time::Instant::now() < until, "sync stayed off");
                s.sync.send(crate::SyncCmd::Pair);
                std::thread::sleep(Duration::from_millis(50));
            }
            std::thread::sleep(Duration::from_millis(100));
            let Ok(UserEvent::Msg(Msg::Run(said))) = inbox.try_recv() else {
                panic!("nothing said")
            };
            let Effect::Toast { text, .. } = *said else {
                panic!("{said:?}")
            };
            assert_eq!(text, "Couldn't restore the backup. Nothing was added.");
            assert!(inbox.try_recv().is_err(), "no restart");
        });
    }

    #[test]
    fn confirm_words() {
        assert_eq!(
            confirm_text("2 playlists, 30 songs, 1 trim", 0),
            "2 playlists, 30 songs, 1 trim.\n\nThese join what's on this computer; nothing newer is overwritten. Your settings are replaced by the ones in the backup. The app restarts, so music stops."
        );
        assert!(
            confirm_text("x", 1)
                .contains(" 1 setting in the file can't be used here and stays as it is. The app restarts")
        );
        assert!(
            confirm_text("x", 2)
                .contains(" 2 settings in the file can't be used here and stay as they are. The app restarts")
        );
    }

    #[test]
    fn saved_note_words() {
        assert_eq!(
            saved_note("3 playlists"),
            BackupStep::Note {
                title: "Backup saved".into(),
                text: "Saved 3 playlists. It holds your listening history, so keep it somewhere private.".into()
            }
        );
    }

    #[test]
    fn read_errors() {
        assert_eq!(
            read_failed(&StoreError::Backup(store::NOT_A_BACKUP.into())),
            BackupStep::Note {
                title: "Couldn't restore".into(),
                text: store::NOT_A_BACKUP.into()
            }
        );
        assert_eq!(
            read_failed(&StoreError::Io(std::io::ErrorKind::Other.into())),
            BackupStep::Note {
                title: "Couldn't restore".into(),
                text: "Couldn't open that file. Nothing was changed.".into()
            }
        );
    }

    #[test]
    fn partly_applied() {
        assert_eq!(restore_failed(&StoreError::PartlyApplied(Box::new(StoreError::Io(std::io::ErrorKind::Other.into())))),
            BackupStep::Note { title: "Restored only in part".into(), text: "Your playlists, songs and history were added, but your settings or trims may not have been. Restoring the same file again is safe.".into() });
    }
}
