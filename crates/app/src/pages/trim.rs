//! Trim: the playing song as one bar with a start and an end handle, a second either way, and Listen to check by
//! ear. Listen tries the unsaved trim on the player; nothing is kept until Save.

use crate::{AppCx, Overlay};
use audio::Command;
use audio::trim::{TrimExt, clip_text};
use engine::widgets::{DialogButton, Tone, dialog, drag_point};
use engine::{Color, Cursor, Id, Role, TextStyle, Ui, col, div, icon, id, row, sub, text};
use model::{Song, Trim};

const WIDTH: f32 = 480.0;
// the dialog's inside: its width less 28 px padding each side
const BAR_W: f32 = WIDTH - 56.0;
/// Listen on the end plays this much before it.
pub const ENDING_MS: u32 = 5_000;

/// "Plays 3:25 of 4:09", and where the trim came from when Smart trim set it.
pub fn plays_line(t: &Trim, whole: u32, smart: bool) -> String {
    let set = if smart { " · set by Smart trim" } else { "" };
    format!("Plays {} of {}{set}", clip_text(t.kept_ms(whole)), clip_text(whole))
}

/// What Listen on each end sends: from the start on, or the last seconds before the end.
pub fn listen_at(t: &Trim, whole: u32, end: bool) -> (u64, Option<u64>) {
    if !end {
        return (u64::from(t.start_ms), None);
    }
    let stop = t.end_ms.unwrap_or(whole);
    let at = stop.saturating_sub(ENDING_MS).max(t.start_ms);
    (u64::from(at), Some(u64::from(stop - at)))
}

/// `t` with one handle moved; the kept part never gets shorter than `MIN_KEPT_MS`.
pub fn moved(t: &Trim, end: bool, ms: u32, whole: u32) -> Trim {
    let ms = ms.min(whole);
    if end {
        t.with_end(ms, whole)
    } else {
        t.with_start(ms, whole)
    }
}

/// The trim to save: `None` when the song plays whole.
pub fn to_save(t: &Trim) -> Option<Trim> {
    (!t.is_whole()).then_some(*t)
}

pub struct TrimDialog {
    song: Song,
    whole: u32,
    draft: Trim,
    saved: Option<Trim>,
    smart: bool,
    // which handle a press on the bar moves: true for the end
    dragging: Option<bool>,
    // a tried trim is on the player, so closing without Save puts the saved one back
    tried: bool,
}

impl TrimDialog {
    /// `None` when nothing is playing.
    pub fn new(cx: &AppCx) -> Option<Self> {
        let song = cx.state.player.current()?.clone();
        let saved = cx.state.detail.trim;
        let known = (cx.state.detail.whole_ms as u32).max(song.duration_sec * 1000);
        // a song never loaded can have no length yet: room past its end then
        let whole = if known > 0 {
            known
        } else {
            saved.map_or(0, |t| t.end_ms.unwrap_or(t.start_ms)) + 60_000
        };
        Some(Self {
            smart: saved.is_some() && !cx.store.trims.contains(&song.id.0),
            song,
            whole,
            draft: saved.unwrap_or(Trim {
                start_ms: 0,
                end_ms: None,
            }),
            saved,
            dragging: None,
            tried: false,
        })
    }

    fn set(&mut self, end: bool, ms: u32) {
        self.draft = moved(&self.draft, end, ms, self.whole);
    }

    fn x(&self, ms: u32) -> f32 {
        BAR_W * ms as f32 / self.whole.max(1) as f32
    }

    fn bar(&mut self, ui: &mut Ui, cx: &AppCx, me: Id) -> engine::El<'static> {
        let th = *ui.theme();
        let bar = sub(me, 1);
        match drag_point(ui, bar).filter(|(r, ..)| r.w > 0.0) {
            Some((r, (px, _), ended)) => {
                let f = ((px - r.x) / r.w).clamp(0.0, 1.0);
                // whole seconds, so −1 s / +1 s land on round times
                let ms = ((f * self.whole as f32 / 1000.0).round() * 1000.0) as u32;
                let end = *self.dragging.get_or_insert_with(|| {
                    let (s, e) = (self.draft.start_ms, self.draft.end_ms.unwrap_or(self.whole));
                    ms.abs_diff(e) < ms.abs_diff(s)
                });
                self.set(end, ms);
                if ended {
                    self.dragging = None;
                }
            }
            None => self.dragging = None,
        }
        let (s, e) = (
            self.x(self.draft.start_ms),
            self.x(self.draft.end_ms.unwrap_or(self.whole)),
        );
        let now = self.x((cx.state.song_ms() as u32).min(self.whole));
        let knob = |x: f32| {
            div()
                .absolute()
                .left(x - 8.0)
                .top(4.0)
                .size(16.0, 32.0)
                .radius(8.0)
                .bg(Color::hex(0x161719))
                .child(
                    div()
                        .absolute()
                        .left(2.0)
                        .top(2.0)
                        .size(12.0, 28.0)
                        .radius(6.0)
                        .bg(th.accent),
                )
        };
        div()
            .id(bar)
            .w(BAR_W)
            .h(40.0)
            .margin(22.0, 0.0, 0.0, 0.0)
            .cursor(if self.dragging.is_some() {
                Cursor::Grabbing
            } else {
                Cursor::Grab
            })
            .child(
                div()
                    .absolute()
                    .left(0.0)
                    .top(16.0)
                    .w(BAR_W)
                    .h(8.0)
                    .radius(4.0)
                    .bg(th.ink(0.14)),
            )
            .child(
                div()
                    .absolute()
                    .left(s)
                    .top(16.0)
                    .w((e - s).max(0.0))
                    .h(8.0)
                    .bg(th.accent),
            )
            .child(
                div()
                    .absolute()
                    .left(now - 1.0)
                    .top(10.0)
                    .size(2.0, 20.0)
                    .radius(1.0)
                    .bg(th.ink),
            )
            .child(knob(s))
            .child(knob(e))
    }
}

/// A small round-ended button with words.
fn pill(ui: &mut Ui, key: Id, words: &str, label: String, filled: bool) -> engine::El<'static> {
    let th = *ui.theme();
    let hot = ui.hovered(key);
    let bg = match (filled, hot) {
        (true, true) => th.ink(0.16),
        (true, false) => th.ink(0.1),
        (false, true) => th.ink(0.07),
        (false, false) => th.ink(0.0),
    };
    let mut el = row()
        .id(key)
        .h(34.0)
        .pad(0.0, 12.0, 0.0, 12.0)
        .no_shrink()
        .align_center()
        .radius(17.0)
        .bg(bg)
        .role(Role::Button)
        .label(label)
        .cursor(Cursor::Pointer)
        .focusable()
        .gap(7.0)
        .child_opt(filled.then(|| icon("play", 12.0, th.ink)))
        .child(text(
            words.to_string(),
            TextStyle::albert(13.0, 600).color(th.ink).lines(1),
        ));
    if !filled {
        el = el.border(1.0, th.ink(0.16));
    }
    el
}

impl Overlay for TrimDialog {
    fn view(&mut self, ui: &mut Ui, cx: &mut AppCx) -> Option<engine::Overlay> {
        // another song came on: the player already dropped any tried trim
        if cx.state.player.current().is_none_or(|c| c.id != self.song.id) {
            return None;
        }
        let th = *ui.theme();
        let me = id("app.trim");
        let k = |n: u64| sub(me, n);
        for (end, n) in [(false, 10), (true, 20)] {
            let at = if end {
                self.draft.end_ms.unwrap_or(self.whole)
            } else {
                self.draft.start_ms
            };
            if ui.clicked(k(n)) {
                self.set(end, at.saturating_sub(1_000));
            }
            if ui.clicked(k(n + 1)) {
                self.set(end, at + 1_000);
            }
            if ui.clicked(k(n + 2)) {
                let (at_ms, for_ms) = listen_at(&self.draft, self.whole, end);
                cx.send(Command::TryTrim(Some(self.draft)));
                cx.send(Command::Listen { at_ms, for_ms });
                self.tried = true;
            }
        }
        let bar = self.bar(ui, cx, me);

        let edge = |ui: &mut Ui, end: bool, n: u64, ms: u32| {
            let (name, listen) = if end {
                ("Ends at", "Listen to the last seconds")
            } else {
                ("Starts at", "Listen from the start")
            };
            row()
                .align_center()
                .gap(8.0)
                .pad(14.0, 0.0, 14.0, 0.0)
                .child(
                    col()
                        .grow(1.0)
                        .child(text(name, TextStyle::albert(12.0, 400).color(th.ink(0.55))))
                        .child(
                            text(
                                clip_text(ms),
                                TextStyle::manrope(24.0, 700).tracking(-0.02).color(th.ink).tabular(),
                            )
                            .margin(2.0, 0.0, 0.0, 0.0),
                        ),
                )
                .child(pill(ui, k(n), "−1 s", format!("{name} one second earlier"), false))
                .child(pill(ui, k(n + 1), "+1 s", format!("{name} one second later"), false))
                .child(pill(ui, k(n + 2), "Listen", listen.into(), true))
        };
        let starts = edge(ui, false, 10, self.draft.start_ms);
        let ends = edge(ui, true, 20, self.draft.end_ms.unwrap_or(self.whole));
        let smart = self.smart && Some(self.draft) == self.saved;
        let body = col()
            .child(bar)
            .child(
                row()
                    .w(BAR_W)
                    .margin(2.0, 0.0, 6.0, 0.0)
                    .child(text("0:00", TextStyle::albert(12.0, 400).color(th.ink(0.5)).tabular()).grow(1.0))
                    .child(text(
                        format!("whole song {}", clip_text(self.whole)),
                        TextStyle::albert(12.0, 400).color(th.ink(0.5)).tabular(),
                    )),
            )
            .child(starts)
            .child(ends.hairline(engine::Side::Top, th.ink(0.07)))
            .child(text(
                plays_line(&self.draft, self.whole, smart),
                TextStyle::albert(14.0, 400).color(th.ink(0.65)).tabular(),
            ));

        let btn = |n: u64, label, tone, primary, cancel| DialogButton {
            id: k(n),
            label,
            tone,
            primary,
            cancel,
        };
        let mut buttons = vec![];
        if self.saved.is_some() || !self.draft.is_whole() {
            buttons.push(btn(30, "Play the whole song", Tone::Plain, false, false));
        }
        buttons.push(btn(31, "Cancel", Tone::Plain, false, true));
        buttons.push(btn(32, "Save", Tone::Accent, true, false));
        let lead = format!("{} · {}", self.song.title, self.song.artist);
        let shown = dialog(ui, me, "Trim", Some(&lead), WIDTH, body, buttons);

        let id = self.song.id.clone();
        let save = |cx: &AppCx, trim: Option<Trim>| cx.send(Command::SetTrim { id, trim, skip: false });
        if ui.clicked(k(30)) {
            save(cx, None);
            return None;
        }
        if ui.clicked(k(32)) {
            match to_save(&self.draft) {
                Some(t) if Some(t) != self.saved || self.smart => save(cx, Some(t)),
                Some(_) => {}
                // whole and nothing was set: only undo a try
                None if self.saved.is_none() => {
                    if self.tried {
                        cx.send(Command::TryTrim(None));
                    }
                }
                None => save(cx, None),
            }
            return None;
        }
        if ui.clicked(k(31)) {
            if self.tried {
                cx.send(Command::TryTrim(None));
            }
            return None;
        }
        Some(shown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use audio::trim::MIN_KEPT_MS;

    fn t(start_ms: u32, end_ms: Option<u32>) -> Trim {
        Trim { start_ms, end_ms }
    }

    #[test]
    fn plays_lines() {
        assert_eq!(
            plays_line(&t(15_000, Some(220_000)), 249_000, false),
            "Plays 3:25 of 4:09"
        );
        assert_eq!(
            plays_line(&t(15_000, None), 249_000, true),
            "Plays 3:54 of 4:09 · set by Smart trim"
        );
    }

    #[test]
    fn listen_points() {
        assert_eq!(listen_at(&t(15_000, Some(220_000)), 249_000, false), (15_000, None));
        assert_eq!(
            listen_at(&t(15_000, Some(220_000)), 249_000, true),
            (215_000, Some(5_000))
        );
        assert_eq!(listen_at(&t(0, None), 249_000, true), (244_000, Some(5_000)));
        // a short trim's ending starts no earlier than its start
        let short = t(100_000, Some(100_000 + MIN_KEPT_MS / 4));
        assert_eq!(listen_at(&short, 249_000, true), (100_000, Some(2_500)));
    }

    #[test]
    fn whole_saves_as_none() {
        assert_eq!(to_save(&t(0, None)), None);
        assert_eq!(to_save(&t(1_000, None)), Some(t(1_000, None)));
    }

    #[test]
    fn handles_keep_ten_seconds_and_each_other() {
        let d = moved(&t(0, None), true, 30_000, 60_000);
        let d = moved(&d, false, 25_000, 60_000);
        assert_eq!(d, t(20_000, Some(30_000)), "the start stops 10 s before the end");
        assert_eq!(
            moved(&d, true, 90_000, 60_000),
            t(20_000, None),
            "an end past the song is no end"
        );
        assert_eq!(
            moved(&d, true, 1_000, 60_000),
            t(20_000, Some(30_000)),
            "the end stops 10 s after the start"
        );
    }
}
