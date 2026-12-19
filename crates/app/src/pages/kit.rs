//! Shared helpers of the pages lane. 07.2 fills the text helpers and the rows.

use crate::AppCx;
use engine::widgets::{SliderLook, segmented, slider, switch};
use engine::{Color, Cursor, El, Id, Role, Side, TextStyle, Ui, col, row, sub, text};
use std::path::Path;
use tokio::sync::oneshot;

/// Work on the shared runtime whose answer comes back to the UI thread.
pub struct Job<T> {
    rx: Option<oneshot::Receiver<T>>,
}

impl<T: Send + 'static> Job<T> {
    pub fn spawn(cx: &AppCx, fut: impl Future<Output = T> + Send + 'static) -> Self {
        let waker = cx.win.as_ref().map(|w| w.waker());
        Self::spawn_on(
            &cx.rt,
            move || {
                if let Some(w) = &waker {
                    w.wake();
                }
            },
            fut,
        )
    }

    /// `wake` runs after the answer is sent, so the page repaints and picks it up.
    fn spawn_on(
        rt: &tokio::runtime::Handle,
        wake: impl FnOnce() + Send + 'static,
        fut: impl Future<Output = T> + Send + 'static,
    ) -> Self {
        let (tx, rx) = oneshot::channel();
        rt.spawn(async move {
            let _ = tx.send(fut.await);
            wake();
        });
        Self { rx: Some(rx) }
    }

    /// `Some` once, when done.
    pub fn take(&mut self) -> Option<T> {
        let got = self.rx.as_mut()?.try_recv().ok()?;
        self.rx = None;
        Some(got)
    }

    pub fn running(&self) -> bool {
        self.rx.is_some()
    }
}

/// "~/Music"; long ones keep the first and last folder: "~/…/music".
pub fn short_path(path: &Path, home: &Path) -> String {
    use std::path::{Component, MAIN_SEPARATOR as SEP};
    let (rel, mut lead) = match path.strip_prefix(home) {
        Ok(rel) => (rel, String::from("~")),
        Err(_) => (path, String::new()),
    };
    let mut names = vec![];
    for c in rel.components() {
        match c {
            Component::Normal(n) => names.push(n.to_string_lossy().into_owned()),
            Component::Prefix(p) => lead.push_str(&p.as_os_str().to_string_lossy()),
            Component::RootDir => lead.push(SEP),
            _ => {}
        }
    }
    let joined = names.join(std::path::MAIN_SEPARATOR_STR);
    let full = if lead == "~" && !names.is_empty() {
        format!("~{SEP}{joined}")
    } else {
        format!("{lead}{joined}")
    };
    if full.chars().count() <= 32 || names.len() < 2 {
        return full;
    }
    let head = if lead == "~" {
        lead
    } else {
        format!("{lead}{}", names[0])
    };
    format!("{head}{SEP}…{SEP}{}", names[names.len() - 1])
}

/// "−45"
pub fn signed(n: i32) -> String {
    n.to_string().replacen('-', "−", 1)
}

/// "1,204"
pub fn count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[derive(Clone, Copy, Default)]
pub struct ItemOpts {
    pub danger: bool,
    pub indent: bool,
    pub external: bool,
    pub clickable: bool,
}

/// A group of rows under a small heading, no box; a hairline separates the rows.
pub fn section<'a>(title: Option<&'a str>, rows: Vec<El<'a>>) -> El<'a> {
    let th = engine::Theme::default();
    let last = rows.len().saturating_sub(1);
    col()
        .margin(34.0, 0.0, 0.0, 0.0)
        .child_opt(title.map(|t| text(t, TextStyle::albert(13.0, 600).color(th.ink(0.45))).margin(0.0, 0.0, 4.0, 0.0)))
        .children(rows.into_iter().enumerate().map(|(i, r)| {
            if i == last {
                r
            } else {
                r.hairline(Side::Bottom, th.ink(0.07))
            }
        }))
}

fn words<'a>(title: &'a str, subtitle: Option<&'a str>, color: Color, underline: bool, ink2: Color) -> El<'a> {
    let mut style = TextStyle::albert(15.0, 600).color(color);
    if underline {
        style = style.underline(3.0, 1.0);
    }
    col().grow(1.0).min_w(0.0).child(text(title, style)).child_opt(
        subtitle.map(|s| text(s, TextStyle::albert(13.0, 400).color(ink2).lines(3)).margin(3.0, 0.0, 0.0, 0.0)),
    )
}

fn shell<'a>(opts: ItemOpts) -> El<'a> {
    let r = row()
        .align_center()
        .gap(24.0)
        .min_h(64.0)
        .pad(15.0, 0.0, 15.0, if opts.indent { 22.0 } else { 0.0 });
    r.w_full()
}

fn item_inner<'a>(
    ui: &mut Ui,
    id: Id,
    title: &'a str,
    subtitle: Option<&'a str>,
    opts: ItemOpts,
    trailing: Option<El<'a>>,
    underline: bool,
) -> (El<'a>, bool) {
    let th = *ui.theme();
    let color = if opts.danger { th.danger } else { th.ink };
    let hover = opts.clickable && underline && ui.hovered(id);
    let mut el = shell(opts).child(words(title, subtitle, color, hover, th.ink(0.52)));
    el = match trailing {
        Some(t) => el.child(t),
        None if opts.clickable => el.child(text(
            if opts.external { "↗" } else { "›" },
            TextStyle::albert(18.0, 400).color(th.ink(0.45)),
        )),
        None => el,
    };
    if opts.clickable {
        el = el.id(id).role(Role::Button).label(title).cursor(Cursor::Pointer);
    }
    (el, opts.clickable && ui.clicked(id))
}

/// A row of words with something at its end; `clicked` when a clickable row was pressed.
pub fn item<'a>(
    ui: &mut Ui,
    id: Id,
    title: &'a str,
    subtitle: Option<&'a str>,
    opts: ItemOpts,
    trailing: Option<El<'a>>,
) -> (El<'a>, bool) {
    item_inner(ui, id, title, subtitle, opts, trailing, true)
}

pub fn toggle_row<'a>(
    ui: &mut Ui,
    id: Id,
    title: &'a str,
    subtitle: Option<&'a str>,
    on: bool,
) -> (El<'a>, Option<bool>) {
    let sw = switch(ui, sub(id, 1), on);
    let opts = ItemOpts {
        clickable: true,
        ..Default::default()
    };
    let (el, clicked) = item_inner(ui, id, title, subtitle, opts, Some(sw), false);
    (el.toggled(on), clicked.then_some(!on))
}

pub fn seg_row<'a>(
    ui: &mut Ui,
    id: Id,
    title: &'a str,
    subtitle: Option<&'a str>,
    options: &[&'a str],
    selected: Option<usize>,
) -> (El<'a>, Option<usize>) {
    let (strip, picked) = segmented(ui, sub(id, 1), options, selected.unwrap_or(usize::MAX));
    let (el, _) = item(ui, id, title, subtitle, ItemOpts::default(), Some(strip));
    (el, picked)
}

/// The row, the value while dragging and whether the drag has ended.
#[allow(clippy::too_many_arguments)]
pub fn slide_row<'a>(
    ui: &mut Ui,
    id: Id,
    title: &'a str,
    subtitle: Option<&'a str>,
    value_text: String,
    v: f32,
    min: f32,
    max: f32,
    step: f32,
) -> (El<'a>, Option<f32>, bool) {
    let th = *ui.theme();
    // the width the row had last frame
    let narrow = ui.rect(id).is_some_and(|r| r.w < 600.0);
    let look = SliderLook {
        width: (!narrow).then_some(290.0),
        track: 4.0,
        fill: th.accent,
        knob: 14.0,
        knob_on_hover: true,
    };
    let (slider, new, released) = slider(ui, sub(id, 1), v, min, max, step, look);
    let val = text(value_text, TextStyle::albert(13.0, 600).color(th.ink(0.7)).tabular())
        .w(62.0)
        .no_shrink()
        .align_end()
        .self_end();
    let w = words(title, subtitle, th.ink, false, th.ink(0.52));
    let el = if narrow {
        col()
            .id(id)
            .w_full()
            .min_h(64.0)
            .pad(15.0, 0.0, 15.0, 0.0)
            .gap(10.0)
            .child(w)
            .child(row().align_center().gap(12.0).child(slider).child(val))
    } else {
        shell(ItemOpts::default()).id(id).child(w).child(slider).child(val)
    };
    (el, new, released)
}

/// A word-button at the end of a row.
pub fn action<'a>(text_: &'a str, danger: bool) -> El<'a> {
    let th = engine::Theme::default();
    text(
        text_,
        TextStyle::albert(14.0, 600)
            .color(if danger { th.danger } else { th.accent })
            .lines(1),
    )
    .no_shrink()
}

/// A small spaced-out label above a block.
pub fn kicker<'a>(t: &'a str) -> El<'a> {
    let th = engine::Theme::default();
    text(t, TextStyle::albert(12.0, 600).color(th.ink(0.45)).tracking(0.1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;
    use std::time::Duration;

    #[cfg(unix)]
    #[test]
    fn short_paths() {
        let home = Path::new("/home/a");
        assert_eq!(short_path(Path::new("/home/a/Music"), home), "~/Music");
        assert_eq!(
            short_path(Path::new("/home/a/very/long/folder/names/here/music"), home),
            "~/…/music"
        );
        assert_eq!(
            short_path(Path::new("/mnt/storage/very/long/path/to/my/music/folder"), home),
            "/mnt/…/folder"
        );
    }

    #[test]
    fn minus() {
        assert_eq!(signed(-45), "−45");
        assert_eq!(signed(3), "3");
    }

    #[test]
    fn counts() {
        assert_eq!(count(1204), "1,204");
        assert_eq!(count(12), "12");
        assert_eq!(count(1_000_000), "1,000,000");
    }

    #[test]
    fn job_hands_back_once() {
        testkit::with_fake_cx(|cx| {
            let mut j = Job::spawn(cx, async { 7 });
            std::thread::sleep(Duration::from_millis(20));
            assert_eq!(j.take(), Some(7));
            assert_eq!(j.take(), None);
            assert!(!j.running());
        });
    }

    #[test]
    fn job_wakes_after_sending() {
        testkit::with_fake_cx(|cx| {
            let (wtx, wrx) = std::sync::mpsc::channel();
            let mut j = Job::spawn_on(&cx.rt, move || wtx.send(()).unwrap(), async { 1 });
            wrx.recv_timeout(Duration::from_secs(2)).expect("woke");
            assert_eq!(j.take(), Some(1));
        });
    }

    #[test]
    fn rows_build() {
        let mut ui = engine::testing::ui_only();
        let id = engine::id("r");
        let (a, _) = toggle_row(&mut ui, id, "A", Some("b"), true);
        let (b, _) = seg_row(&mut ui, sub(id, 9), "B", None, &["x", "y"], Some(0));
        let (c, ..) = slide_row(&mut ui, sub(id, 8), "C", None, "1".into(), 0.5, 0.0, 1.0, 0.1);
        let _ = section(Some("S"), vec![a, b, c, action("Go", true), kicker("K")]);
    }
}
