//! Toasts with an action or Undo. The engine draws the box (look, slide-in, fade); this keeps the clock and what ends it.

use crate::AppCx;
use engine::{El, Id, col, id};
use std::time::{Duration, Instant};

const PLAIN: Duration = Duration::from_millis(5_000);
const WITH_ACTION: Duration = Duration::from_millis(8_000);

type Settle = Box<dyn FnOnce(&mut AppCx, bool) + Send>;

pub struct ToastAction {
    pub label: String,
    pub run: Box<dyn FnOnce(&mut AppCx) + Send>,
}

struct Current {
    text: String,
    action: Option<ToastAction>,
    settle: Option<Settle>,
    life: Duration,
    /// Set by the first `tick` after `show`.
    started: Option<Instant>,
    /// Handed to the engine's own toast box.
    drawn: bool,
}

#[derive(Default)]
pub struct Toasts {
    cur: Option<Current>,
    /// Settles of toasts that were replaced; they run on the next `tick`, which has the context `show` lacks.
    replaced: Vec<Settle>,
    /// The notice last drawn, so one that stays in the player's state shows once.
    noticed: Option<String>,
    /// The one listener for finished bulk saves, made by `show_batch_ends`.
    pub(crate) batches: Option<tokio::sync::broadcast::Receiver<audio::saving::bulk::BatchDone>>,
}

fn action_id() -> Id {
    id("app.toast.action")
}

/// The toast's text first, else the player's notice.
pub fn shown_text<'a>(toast: Option<&'a str>, notice: Option<&'a str>) -> Option<&'a str> {
    toast.or(notice)
}

impl Toasts {
    pub fn show(&mut self, text: impl Into<String>, action: Option<ToastAction>) {
        self.put(text.into(), action, None);
    }

    /// `settle(cx, undone)` runs once, when the toast ends.
    pub fn show_undo(
        &mut self,
        text: impl Into<String>,
        undo: impl FnOnce(&mut AppCx) + Send + 'static,
        settle: impl FnOnce(&mut AppCx, bool) + Send + 'static,
    ) {
        let action = ToastAction {
            label: "Undo".into(),
            run: Box::new(undo),
        };
        self.put(text.into(), Some(action), Some(Box::new(settle)));
    }

    fn put(&mut self, text: String, action: Option<ToastAction>, settle: Option<Settle>) {
        if let Some(old) = self.cur.take().and_then(|c| c.settle) {
            self.replaced.push(old);
        }
        let life = if action.is_some() { WITH_ACTION } else { PLAIN };
        self.cur = Some(Current {
            text,
            action,
            settle,
            life,
            started: None,
            drawn: false,
        });
    }

    #[cfg(test)]
    pub(crate) fn has_action(&self, label: &str) -> bool {
        self.cur
            .as_ref()
            .and_then(|c| c.action.as_ref())
            .is_some_and(|a| a.label == label)
    }

    pub fn current(&self) -> Option<&str> {
        self.cur.as_ref().map(|c| c.text.as_str())
    }

    /// The action was pressed: it runs, then the toast settles as acted on.
    pub fn press(&mut self, cx: &mut AppCx) {
        let Some(c) = self.cur.take() else { return };
        if let Some(a) = c.action {
            (a.run)(cx);
        }
        if let Some(s) = c.settle {
            s(cx, true);
        }
    }

    pub fn tick(&mut self, now: Instant, cx: &mut AppCx) {
        for s in std::mem::take(&mut self.replaced) {
            s(cx, false);
        }
        let Some(c) = &mut self.cur else { return };
        let started = *c.started.get_or_insert(now);
        if now.saturating_duration_since(started) < c.life {
            return;
        }
        if let Some(s) = self.cur.take().and_then(|c| c.settle) {
            s(cx, false);
        }
    }

    pub fn view<'a>(&'a mut self, ui: &mut engine::Ui, cx: &mut AppCx, notice: Option<&str>) -> El<'a> {
        if ui.clicked(action_id()) {
            self.press(cx);
        }
        match &mut self.cur {
            Some(c) if !c.drawn => {
                c.drawn = true;
                ui.toast(&c.text, c.action.as_ref().map(|a| (a.label.as_str(), action_id())));
            }
            Some(_) => {}
            None => {
                if notice != self.noticed.as_deref() {
                    if let Some(n) = shown_text(None, notice) {
                        ui.toast(n, None);
                    }
                    self.noticed = notice.map(str::to_owned);
                }
            }
        }
        col()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;
    use std::sync::{Arc, Mutex};

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    type Log = Arc<Mutex<Vec<&'static str>>>;

    fn undo_toast(t: &mut Toasts, text: &str, log: &Log) {
        let (a, b) = (log.clone(), log.clone());
        t.show_undo(
            text,
            move |_| a.lock().unwrap().push("undo"),
            move |_, undone| {
                b.lock()
                    .unwrap()
                    .push(if undone { "settle true" } else { "settle false" })
            },
        );
    }

    #[test]
    fn plain_lasts_five_seconds() {
        testkit::with_fake_cx(|cx| {
            let (mut t, t0) = (Toasts::default(), Instant::now());
            t.show("Saved", None);
            t.tick(t0, cx);
            t.tick(t0 + ms(4_900), cx);
            assert!(t.current().is_some());
            t.tick(t0 + ms(5_000), cx);
            assert!(t.current().is_none());
        });
    }

    #[test]
    fn with_action_lasts_eight() {
        testkit::with_fake_cx(|cx| {
            let (mut t, t0) = (Toasts::default(), Instant::now());
            let run = Box::new(|_: &mut AppCx| {});
            t.show(
                "Added",
                Some(ToastAction {
                    label: "View".into(),
                    run,
                }),
            );
            t.tick(t0, cx);
            t.tick(t0 + ms(7_900), cx);
            assert!(t.current().is_some());
            t.tick(t0 + ms(8_000), cx);
            assert!(t.current().is_none());
        });
    }

    #[test]
    fn undo_runs_undo_then_settles_true() {
        testkit::with_fake_cx(|cx| {
            let (mut t, log) = (Toasts::default(), Log::default());
            undo_toast(&mut t, "Removed", &log);
            t.tick(Instant::now(), cx);
            t.press(cx);
            assert_eq!(*log.lock().unwrap(), ["undo", "settle true"]);
            assert!(t.current().is_none());
            t.tick(Instant::now() + ms(9_000), cx);
            assert_eq!(log.lock().unwrap().len(), 2);
        });
    }

    #[test]
    fn expiry_settles_false() {
        testkit::with_fake_cx(|cx| {
            let (mut t, log, t0) = (Toasts::default(), Log::default(), Instant::now());
            undo_toast(&mut t, "Removed", &log);
            t.tick(t0, cx);
            t.tick(t0 + ms(8_000), cx);
            assert_eq!(*log.lock().unwrap(), ["settle false"]);
        });
    }

    #[test]
    fn replaced_toast_settles_as_kept() {
        testkit::with_fake_cx(|cx| {
            let (mut t, log, t0) = (Toasts::default(), Log::default(), Instant::now());
            undo_toast(&mut t, "A", &log);
            t.tick(t0, cx);
            t.show("B", None);
            t.tick(t0 + ms(10), cx);
            assert_eq!(*log.lock().unwrap(), ["settle false"]);
            assert_eq!(t.current(), Some("B"));
        });
    }

    #[test]
    fn notice_shows_when_no_toast() {
        assert_eq!(
            shown_text(None, Some("Couldn't play this song")),
            Some("Couldn't play this song")
        );
        assert_eq!(shown_text(Some("Saved"), Some("x")), Some("Saved"));
    }
}
