//! The Saving page, ring and chip.

use crate::pages::song_cover;
use crate::{AppCx, Overlay, Page, Route};
use audio::DownloadState;
use engine::widgets::{DialogButton, Tone, button, dialog, icon_button, link, progress_ring};
use engine::{Color, Cursor, El, Role, TextStyle, Theme, Ui, col, div, icon, id, row, text};
use model::Song;
use std::collections::HashSet;

/// The repository's reason is an error message; the page shows one of three short words for it.
pub fn short_reason(reason: &str) -> &'static str {
    if reason.to_lowercase().contains("space") {
        "Not enough space"
    } else if reason.starts_with("HTTP 4") {
        "Not available"
    } else {
        "No connection"
    }
}

/// What the cancel-all question says, given the songs already saved and the ones still going.
pub fn cancel_body(done: usize, left: usize) -> String {
    let kept = match done {
        0 => String::new(),
        1 => "The 1 song already saved stays saved. ".into(),
        n => format!("The {n} songs already saved stay saved. "),
    };
    let stopped = match (done, left) {
        (0, 1) => "It stops and won’t be saved.".into(),
        (0, n) => format!("All {n} stop and won’t be saved."),
        (_, 1) => "The other 1 stops and won’t be saved.".into(),
        (_, n) => format!("The other {n} stop and won’t be saved."),
    };
    kept + &stopped
}

/// "3 of 9 done · 1 couldn’t save"; nothing when there is nothing.
pub fn header_line(done: usize, saving: usize, failed: usize) -> Option<String> {
    let total = done + saving + failed;
    (total > 0).then(|| {
        let bad = if failed == 0 {
            String::new()
        } else {
            format!(" · {failed} couldn’t save")
        };
        format!("{done} of {total} done{bad}")
    })
}

/// The chip's word and its tooltip; nothing while idle.
pub fn chip_label(saving: usize, failed: usize) -> Option<(String, String)> {
    if saving > 0 {
        let songs = if saving == 1 { "song" } else { "songs" };
        Some((
            format!("Saving {saving}"),
            format!("{saving} {songs} left. Open the list."),
        ))
    } else if failed > 0 {
        Some((format!("{failed} didn’t save"), "Open the list to try again".into()))
    } else {
        None
    }
}

/// A thin ring that fills clockwise to `part` (0 to 1).
pub fn save_ring<'a>(part: f32, size: f32, tint: Color) -> El<'a> {
    progress_ring(size, 2.0, part, Theme::default().ink(0.18), tint).role(Role::Image)
}

/// A 4 px bar filled to `part`.
fn bar<'a>(part: f32, th: &Theme) -> El<'a> {
    div()
        .h(4.0)
        .radius(2.0)
        .clip()
        .bg(th.ink(0.12))
        .child(div().h(4.0).w_pct(part.clamp(0.0, 1.0)).bg(th.accent))
}

/// shortcut: `El::tooltip` wants a borrowed str that outlives the frame, so each distinct text is kept once (one per
/// song count); drop this when 05 takes an owned tooltip (see requests.md).
fn interned(s: String) -> &'static str {
    use std::sync::{LazyLock, Mutex};
    static SEEN: LazyLock<Mutex<HashSet<&'static str>>> = LazyLock::new(Default::default);
    let mut seen = SEEN.lock().unwrap();
    if let Some(k) = seen.get(s.as_str()) {
        return k;
    }
    let k: &'static str = Box::leak(s.into_boxed_str());
    seen.insert(k);
    k
}

/// Top right while songs save, or in red while some couldn’t. Nothing when idle.
pub fn saving_chip<'a>(ui: &mut Ui, cx: &mut AppCx) -> Option<El<'a>> {
    let (saving, failed) = (cx.downloads.pending().len(), cx.downloads.failed().len());
    let (label, tip) = chip_label(saving, failed)?;
    let done = cx.downloads.done_since_idle();
    let th = *ui.theme();
    let tint = if saving > 0 { th.ink } else { th.danger };
    let cid = id("saving.chip");
    if ui.clicked(cid) {
        cx.nav.go(Route::Saving);
    }
    let lead = if saving > 0 {
        save_ring(done as f32 / (done + saving + failed) as f32, 16.0, th.accent)
    } else {
        icon("info", 16.0, tint)
    };
    let hot = if ui.hovered(cid) { 0.1 } else { 0.06 };
    Some(
        row()
            .id(cid)
            .h(40.0)
            .pad(0.0, 14.0, 0.0, 14.0)
            .gap(8.0)
            .align_center()
            .radius(12.0)
            .bg(th.ink(hot))
            .role(Role::Button)
            .label(label.clone())
            .cursor(Cursor::Pointer)
            .tooltip(interned(tip), None, engine::Side::Bottom)
            .child(lead)
            .child(text(label, TextStyle::albert(13.0, 700).color(tint).lines(1))),
    )
}

/// "Cancel n saves?" with Keep saving and Cancel saves.
struct CancelAll {
    done: usize,
    left: usize,
}

impl Overlay for CancelAll {
    fn view(&mut self, ui: &mut Ui, cx: &mut AppCx) -> Option<engine::Overlay> {
        let title = format!(
            "Cancel {} {}?",
            self.left,
            if self.left == 1 { "save" } else { "saves" }
        );
        let body = cancel_body(self.done, self.left);
        let btn = |key: &str, label, tone, primary, cancel| DialogButton {
            id: id(key),
            label,
            tone,
            primary,
            cancel,
        };
        let buttons = vec![
            btn("saving.keep", "Keep saving", Tone::Plain, false, true),
            btn("saving.stop", "Cancel saves", Tone::Danger, true, false),
        ];
        let shown = dialog(ui, id("saving.dlg"), &title, Some(&body), 440.0, div(), buttons);
        if ui.clicked(id("saving.keep")) {
            return None;
        }
        if ui.clicked(id("saving.stop")) {
            cx.downloads.cancel_all();
            return None;
        }
        Some(shown)
    }
}

pub struct SavingPage;

impl SavingPage {
    pub fn new() -> Self {
        Self
    }
}

impl Default for SavingPage {
    fn default() -> Self {
        Self::new()
    }
}

/// What the right end of a row shows.
enum Tail {
    Bar(f32),
    Waiting,
    Retry,
}

#[allow(clippy::too_many_arguments)]
fn queue_row<'a>(
    ui: &mut Ui,
    cx: &mut AppCx,
    song: &Song,
    line: String,
    bad: bool,
    tail: Tail,
    copied: bool,
) -> El<'a> {
    let th = *ui.theme();
    let key = &song.id.0;
    let (xid, retry) = (id(&format!("saving.x.{key}")), id(&format!("saving.retry.{key}")));
    let tip = if bad {
        "Take it off the list"
    } else {
        "Stop saving this song"
    };
    if ui.clicked(xid) {
        if bad {
            cx.downloads.dismiss_failed(key);
        } else {
            cx.downloads.cancel(key);
        }
    }
    if ui.clicked(retry) {
        cx.downloads.retry(song.clone());
    }
    let sub_line = row()
        .align_center()
        .gap(4.0)
        .min_w(0.0)
        .child(text(
            line,
            TextStyle::albert(13.0, 400)
                .color(if bad { th.danger } else { th.ink(0.52) })
                .lines(1),
        ))
        .child_opt(copied.then(|| {
            row()
                .align_center()
                .gap(4.0)
                .child(text("·", TextStyle::albert(13.0, 400).color(th.ink(0.52))))
                .child(icon("folder", 14.0, th.ink(0.52)))
                .child(text(
                    "Then copied to Music folder",
                    TextStyle::albert(13.0, 400).color(th.ink(0.52)).lines(1),
                ))
        }));
    let tail = match tail {
        Tail::Bar(p) => row()
            .w(200.0)
            .no_shrink()
            .align_center()
            .gap(10.0)
            .child(bar(p, &th).grow(1.0))
            .child(text(
                format!("{}%", (p * 100.0) as u32),
                TextStyle::albert(13.0, 600).color(th.ink).tabular(),
            )),
        Tail::Waiting => row()
            .w(200.0)
            .no_shrink()
            .align_center()
            .gap(10.0)
            .child(save_ring(0.0, 16.0, th.accent))
            .child(text("Waiting", TextStyle::albert(13.0, 400).color(th.ink(0.52)))),
        Tail::Retry => button(ui, retry, "Try again", None, Tone::Plain),
    };
    row()
        .h(62.0)
        .w_full()
        .pad(0.0, 6.0, 0.0, 10.0)
        .align_center()
        .gap(16.0)
        .child(song_cover(ui, song, 44.0, 6.0))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(text(
                    song.title.clone(),
                    TextStyle::albert(15.0, 600).color(th.ink).lines(1),
                ))
                .child(sub_line),
        )
        .child(tail)
        .child(icon_button(ui, xid, "close", 34.0, 18.0, tip))
}

fn section_title<'a>(t: String, th: &Theme) -> El<'a> {
    text(t, TextStyle::manrope(20.0, 700).color(th.ink)).margin(34.0, 0.0, 8.0, 0.0)
}

impl Page for SavingPage {
    fn view<'a>(&'a mut self, ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
        let th = *ui.theme();
        let states = cx.state.data.downloads.clone();
        let (pending, failed) = (cx.downloads.pending(), cx.downloads.failed());
        let copy: HashSet<String> = cx.bulk.to_copy().borrow().clone();
        let done = cx.downloads.done_since_idle();
        // a song that just finished can still be listed for a moment: it belongs to no section
        let progress = |s: &Song| match states.get(&s.id.0) {
            Some(DownloadState::Downloading(p)) => Some(*p),
            _ => None,
        };
        let waiting: Vec<&Song> = pending
            .iter()
            .filter(|s| states.get(&s.id.0) == Some(&DownloadState::Waiting))
            .collect();
        let now: Vec<&Song> = pending.iter().filter(|s| progress(s).is_some()).collect();
        let total = done + pending.len() + failed.len();

        if ui.clicked(id("saving.back")) {
            cx.nav.back();
        }
        let back = link(
            ui,
            id("saving.back"),
            "‹ Back",
            TextStyle::albert(14.0, 600).color(th.ink(0.6)),
        );
        if ui.clicked(id("saving.all")) {
            cx.overlays.open(Box::new(CancelAll {
                done,
                left: pending.len(),
            }));
        }
        let line = header_line(done, pending.len(), failed.len());
        let head = row()
            .align_center()
            .gap(16.0)
            .margin(14.0, 0.0, 0.0, 0.0)
            .child(
                col()
                    .grow(1.0)
                    .child(text("Saving", TextStyle::manrope(46.0, 800).color(th.ink)))
                    .child_opt(
                        line.map(|l| {
                            text(l, TextStyle::albert(15.0, 400).color(th.ink(0.6))).margin(6.0, 0.0, 0.0, 0.0)
                        }),
                    ),
            )
            .child_opt((!pending.is_empty()).then(|| button(ui, id("saving.all"), "Cancel all", None, Tone::Plain)));

        let mut page = col().pad(0.0, 0.0, 110.0, 0.0).child(back).child(head);
        if total > 0 {
            page = page.child(bar(done as f32 / total as f32, &th).margin(18.0, 0.0, 0.0, 0.0));
        } else {
            page = page.child(
                col()
                    .margin(80.0, 0.0, 0.0, 0.0)
                    .max_w(480.0)
                    .child(text("Nothing saving", TextStyle::manrope(28.0, 700).color(th.ink)))
                    .child(
                        text(
                            "Songs you save show here until they’re done. Your saved songs are in Library, Songs.",
                            TextStyle::albert(15.0, 400).color(th.ink(0.6)).line_height(1.5),
                        )
                        .margin(10.0, 0.0, 0.0, 0.0),
                    ),
            );
        }
        if !failed.is_empty() {
            page = page.child(section_title(format!("Couldn’t save · {}", failed.len()), &th));
            for s in &failed {
                let why = match states.get(&s.id.0) {
                    Some(DownloadState::Failed(r)) => short_reason(r),
                    _ => short_reason(""),
                };
                page = page.child(queue_row(ui, cx, s, why.into(), true, Tail::Retry, false));
            }
        }
        if !now.is_empty() {
            page = page.child(section_title("Saving now · 3 at a time".into(), &th));
            for s in now {
                let p = progress(s).unwrap_or(0.0);
                page = page.child(queue_row(
                    ui,
                    cx,
                    s,
                    s.artist.clone(),
                    false,
                    Tail::Bar(p),
                    copy.contains(&s.id.0),
                ));
            }
        }
        if !waiting.is_empty() {
            page = page.child(section_title(format!("Waiting · {}", waiting.len()), &th));
            for s in waiting {
                page = page.child(queue_row(
                    ui,
                    cx,
                    s,
                    s.artist.clone(),
                    false,
                    Tail::Waiting,
                    copy.contains(&s.id.0),
                ));
            }
        }
        page
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::with_fake_cx;

    #[test]
    fn reasons() {
        assert_eq!(short_reason("No space left on device"), "Not enough space");
        assert_eq!(short_reason("HTTP 403"), "Not available");
        assert_eq!(short_reason("timeout"), "No connection");
    }

    #[test]
    fn bodies() {
        assert_eq!(cancel_body(0, 1), "It stops and won’t be saved.");
        assert_eq!(cancel_body(0, 4), "All 4 stop and won’t be saved.");
        assert_eq!(
            cancel_body(1, 1),
            "The 1 song already saved stays saved. The other 1 stops and won’t be saved."
        );
        assert_eq!(
            cancel_body(3, 2),
            "The 3 songs already saved stay saved. The other 2 stop and won’t be saved."
        );
    }

    #[test]
    fn header() {
        assert_eq!(header_line(3, 5, 1).as_deref(), Some("3 of 9 done · 1 couldn’t save"));
        assert_eq!(header_line(0, 0, 0), None);
    }

    #[test]
    fn chip() {
        assert_eq!(
            chip_label(3, 0),
            Some(("Saving 3".into(), "3 songs left. Open the list.".into()))
        );
        assert_eq!(
            chip_label(0, 2),
            Some(("2 didn’t save".into(), "Open the list to try again".into()))
        );
        assert_eq!(chip_label(0, 0), None);
    }

    #[test]
    fn page_and_chip_build_when_idle() {
        with_fake_cx(|cx| {
            let mut ui = engine::testing::ui_only();
            let _ = SavingPage::new().view(&mut ui, cx);
            assert!(saving_chip(&mut ui, cx).is_none());
        });
    }
}
