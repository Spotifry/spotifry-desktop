//! First launch: the name, with a way to restore a backup, then the artists, before the shell shows.

use crate::pages::backup::BackupStep;
use crate::pages::{BackupFlow, artists::ArtistPicker};
use crate::{AppCx, Page};
use engine::widgets::{FieldOpts, Tone, button, text_field};
use engine::{Align, Color, Cursor, El, Role, Shadow, TextStyle, Ui, col, div, icon, id, row, text};
use std::cell::Cell;
use std::f32::consts::TAU;

const LOGO: f32 = 84.0;
const RESTORING: &str = "Restoring…";

thread_local! {
    // a restore marks first launch seen, so this keeps the screen up until the person presses Continue
    static HOLD: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Welcome,
    Artists,
}

pub struct FirstLaunch {
    pub(crate) name: String,
    pub(crate) step: Step,
    backup: BackupFlow,
    picker: ArtistPicker,
    born: Option<f32>,
    summary: String,
    restored: bool,
}

impl FirstLaunch {
    pub fn new() -> Self {
        Self {
            name: String::new(),
            step: Step::Welcome,
            backup: Default::default(),
            picker: ArtistPicker::new(true, FirstLaunch::picker_done),
            born: None,
            summary: String::new(),
            restored: false,
        }
    }

    /// An error reading the store counts as not fresh.
    pub fn is_fresh(cx: &AppCx) -> bool {
        HOLD.get() || store::is_fresh_install(&cx.settings, &cx.db).unwrap_or(false)
    }

    /// Saves the name, then the artists.
    pub fn continue_(&mut self, cx: &mut AppCx) {
        cx.settings.set_name(self.name.trim());
        self.step = Step::Artists;
    }

    /// The picker is done: the shell shows from the next frame, because `is_fresh` turns false.
    pub fn picker_done(cx: &mut AppCx) {
        cx.settings.mark_first_launch_seen();
    }

    fn restoring(&self) -> bool {
        HOLD.get() && matches!(self.backup.step, BackupStep::Working(_))
    }

    /// Drives the restore and puts its dialogs on screen; a restored library skips the artists, as it always did.
    fn restore_flow(&mut self, ui: &mut Ui, cx: &mut AppCx) {
        let shown = self.backup.view(ui, cx);
        match &self.backup.step {
            BackupStep::Confirm { file, .. } => self.summary = file.summary(),
            BackupStep::Working(t) if t == RESTORING => HOLD.set(true),
            BackupStep::Note { .. } => HOLD.set(false),
            _ => {}
        }
        if HOLD.get() && matches!(self.backup.step, BackupStep::Working(_)) && cx.settings.first_launch_seen() {
            self.backup.step = BackupStep::None;
            self.restored = true;
        }
        if !matches!(self.backup.step, BackupStep::Working(_))
            && let Some(o) = shown
        {
            ui.overlay(o);
        }
    }

    fn welcome<'a>(&'a mut self, ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
        self.restore_flow(ui, cx);
        let th = *ui.theme();
        let reduce = ui.reduce_motion();
        let born = *self.born.get_or_insert(ui.time());
        // under reduce motion every part is already in place
        let age = if reduce { 99.0 } else { ui.time() - born };
        let (restoring, restored) = (self.restoring(), self.restored);

        let fid = id("fl.name");
        let go = id("fl.continue");
        let rid = id("fl.restore");
        let name = cx.settings.name();
        let (field, out) = text_field(
            ui,
            fid,
            &mut self.name,
            FieldOpts {
                placeholder: "What should we call you?",
                style: TextStyle::albert(17.0, 500).color(th.ink).align(Align::Center),
                max_len: store::NAME_MAX,
                autofocus: true,
                ..Default::default()
            },
        );
        if restored {
            if ui.clicked(go) {
                HOLD.set(false);
                // this page isn't drawn again, so it can't tell of a failure any more
                self.backup = BackupFlow::default();
            }
        } else if out.submitted || ui.clicked(go) {
            self.continue_(cx);
        }
        if ui.clicked(rid) && !restoring {
            self.backup.choose(cx);
        }

        let (title, line) = if restored {
            let title = if name.is_empty() {
                "Welcome back.".to_string()
            } else {
                format!("Welcome back,\n{name}.")
            };
            (title, "Your playlists and history are back.")
        } else if restoring {
            (
                "Restoring your\nbackup.".to_string(),
                "Bringing back your playlists, history and name.",
            )
        } else {
            (
                "Welcome to\nSpotifry.".to_string(),
                "Music from YouTube, with no ads and no skip limit.",
            )
        };

        let boxed = row()
            .w(420.0)
            .h(52.0)
            .pad(0.0, 20.0, 0.0, 20.0)
            .radius(26.0)
            .bg(th.ink(0.07))
            .child(field.w_full());
        let hint = text(
            "Name or nickname. You can leave it empty.",
            TextStyle::albert(13.0, 400).color(th.ink(0.45)),
        );
        let cont = button(ui, go, "Continue", None, Tone::Accent)
            .pad(14.0, 40.0, 14.0, 40.0)
            .radius(26.0)
            .shadow(Shadow::css(0.0, 8.0, 28.0, th.accent.with_alpha(0.3)));
        let link_hot = ui.hovered(rid);
        let link = row()
            .id(rid)
            .role(Role::Button)
            .label("Restore a backup")
            .cursor(Cursor::Pointer)
            .child(text(
                "Have a backup? ",
                TextStyle::albert(15.0, 400).color(th.ink(0.55)),
            ))
            .child(text(
                "Restore it",
                TextStyle::albert(15.0, 500)
                    .color(if link_hot { th.accent } else { th.ink(0.9) })
                    .underline(4.0, 1.0),
            ));
        let tiny = text(
            "Backups from Spotifry on your phone work too.",
            TextStyle::albert(12.0, 400).color(th.ink(0.4)),
        );

        let mut body = col()
            .align_center()
            .child(rise(logo(age, th.accent, th.on_accent), age, 0))
            .child(rise(
                text(title, TextStyle::manrope(52.0, 800).color(th.ink).align(Align::Center))
                    .margin(22.0, 0.0, 0.0, 0.0),
                age,
                1,
            ))
            .child(rise(
                text(
                    line,
                    TextStyle::albert(17.0, 400).color(th.ink(0.52)).align(Align::Center),
                )
                .margin(14.0, 0.0, 30.0, 0.0),
                age,
                2,
            ));
        if restoring {
            body = body.child(progress(ui, &self.summary, th.accent, th.ink, reduce));
        } else if restored {
            body = body.child(rise(cont, age, 3));
        } else {
            body = body
                .child(rise(boxed, age, 3))
                .child(rise(hint.margin(12.0, 0.0, 26.0, 0.0), age, 4))
                .child(rise(cont, age, 5))
                .child(rise(link.margin(22.0, 0.0, 0.0, 0.0), age, 6))
                .child(rise(tiny.margin(8.0, 0.0, 0.0, 0.0), age, 7));
        }

        if !reduce {
            ui.keep_moving();
        }
        let (w, h) = cx.win.as_ref().map_or((1280.0, 800.0), |w| w.size());
        let mut stage = div()
            .w_pct(1.0)
            .h_pct(1.0)
            .bg(Color::hex(0x0a0b0e).lerp(th.accent, 0.03))
            .clip()
            .align_center()
            .justify_center();
        for layer in backdrop(ui, th.accent, (w, h), reduce) {
            stage = stage.child(layer);
        }
        stage.child(body.pad(0.0, 120.0, 0.0, 120.0))
    }
}

/// One part of the page rising into place, `i` places behind the one before it.
fn rise(el: El<'_>, age: f32, i: usize) -> El<'_> {
    let p = ((age - 0.12 * i as f32) / 1.1).clamp(0.0, 1.0);
    let e = 1.0 - (1.0 - p).powi(3);
    el.opacity(e).translate(0.0, 18.0 * (1.0 - e))
}

/// The accent square with the logo, a soft light crossing it every 9 s.
fn logo<'a>(age: f32, accent: Color, on_accent: Color) -> El<'a> {
    let mut el = div()
        .w(LOGO)
        .h(LOGO)
        .radius(19.0)
        .bg(accent)
        .clip()
        .shadow(Shadow::css(0.0, 14.0, 40.0, accent.with_alpha(0.35)))
        .child(icon("logo", LOGO, on_accent));
    let u = ((age - 1.6).max(0.0) % 9.0) / 9.0;
    if age > 1.6 && age < 60.0 && (0.35..0.6).contains(&u) {
        let k = (u - 0.35) / 0.25;
        let eased = 0.5 - 0.5 * (k * std::f32::consts::PI).cos();
        let half = LOGO * 0.15;
        let centre = LOGO * (-1.18 + 3.06 * eased);
        let lit = Color::WHITE.with_alpha(0.35);
        let clear = Color::WHITE.with_alpha(0.0);
        // two 2-stop halves, because a 3-stop gradient loses the logo's rounded clip
        el = el.child(
            row()
                .absolute()
                .top(0.0)
                .left(centre - half)
                .child(div().w(half).h(LOGO).gradient(90.0, &[(0.0, clear), (1.0, lit)]))
                .child(div().w(half).h(LOGO).gradient(90.0, &[(0.0, lit), (1.0, clear)])),
        );
    }
    el
}

/// The file's summary, a bar that keeps sliding while the restore runs, and what is happening.
fn progress<'a>(ui: &mut Ui, summary: &str, accent: Color, ink: Color, reduce: bool) -> El<'a> {
    const W: f32 = 420.0;
    const BEAD: f32 = 150.0;
    let at = if reduce { 0.5 } else { (ui.time() * 0.7) % 1.0 };
    col()
        .w(W)
        .child(text(
            summary.to_string(),
            TextStyle::albert(15.0, 400).color(ink.with_alpha(0.55)).lines(1),
        ))
        .child(
            div()
                .w(W)
                .h(6.0)
                .radius(3.0)
                .bg(ink.with_alpha(0.08))
                .clip()
                .margin(14.0, 0.0, 0.0, 0.0)
                .child(
                    div()
                        .absolute()
                        .top(0.0)
                        .left(at * (W + BEAD) - BEAD)
                        .w(BEAD)
                        .h(6.0)
                        .radius(3.0)
                        .bg(accent),
                ),
        )
        .child(text(RESTORING, TextStyle::albert(16.0, 500).color(ink.with_alpha(0.9))).margin(14.0, 0.0, 0.0, 0.0))
}

/// Three accent glows on their own slow loops, a vignette, and a wide light trailing the pointer.
fn backdrop<'a>(ui: &mut Ui, accent: Color, (w, h): (f32, f32), reduce: bool) -> Vec<El<'a>> {
    let (sx, sy) = (w / 1920.0, h / 1080.0);
    let s = sx.max(sy);
    let t = if reduce { 0.0 } else { ui.time() };
    // the css ease-in-out loop: 0 to 1 and back over `period` seconds
    let swing = |period: f32| 0.5 - 0.5 * (TAU * t / period).cos();
    let lerp = |a: f32, b: f32, p: f32| a + (b - a) * p;
    let glow = |x: f32, y: f32, bw: f32, bh: f32, c: Color, drift: (f32, f32), k: f32| {
        let (bw, bh) = (bw * s, bh * s);
        div()
            .absolute()
            .left(x * sx)
            .top(y * sy)
            .w(bw)
            .h(bh)
            .radial_gradient(bw / 2.0, bh / 2.0, (0.5, 0.5), &[(0.0, c), (1.0, c.with_alpha(0.0))])
            .translate(drift.0 * sx, drift.1 * sy)
            .scale(k)
    };
    let (p1, p2, p3) = (swing(29.0), swing(37.0), swing(43.0));
    let pale = accent.lerp(Color::WHITE, 0.3);
    let mut layers = vec![
        glow(
            360.0,
            -420.0,
            1200.0,
            900.0,
            accent.with_alpha(0.26),
            (150.0 * p1, 90.0 * p1),
            lerp(1.0, 1.15, p1),
        ),
        glow(
            -120.0,
            380.0,
            1000.0,
            800.0,
            accent.with_alpha(0.15),
            (260.0 * p2, -110.0 * p2),
            lerp(1.1, 0.9, p2),
        ),
        glow(
            1000.0,
            420.0,
            1100.0,
            800.0,
            pale.with_alpha(0.14),
            (-280.0 * p3, -80.0 * p3),
            lerp(0.95, 1.12, p3),
        ),
        // the css fades from 45% out; a plain ramp from the middle at lower strength lands the same at the corners
        div().absolute().inset(0.0).radial_gradient(
            1900.0 * sx,
            1100.0 * sy,
            (0.5, 0.5),
            &[
                (0.0, Color::BLACK.with_alpha(0.0)),
                (1.0, Color::BLACK.with_alpha(0.25)),
            ],
        ),
    ];
    // the light lags the pointer by about a third of a second, and rests mid-window until it has one
    let rest = (w / 2.0, h / 2.0);
    let aim = if reduce { rest } else { ui.pointer().unwrap_or(rest) };
    let (lx, ly) = if reduce {
        rest
    } else {
        (
            ui.spring_from(id("fl.light.x"), rest.0, aim.0, 12.0, 1.0),
            ui.spring_from(id("fl.light.y"), rest.1, aim.1, 12.0, 1.0),
        )
    };
    let r = 450.0 * s;
    layers.push(
        div()
            .absolute()
            .left(lx - r)
            .top(ly - r)
            .w(2.0 * r)
            .h(2.0 * r)
            .radial_gradient(
                r,
                r,
                (0.5, 0.5),
                &[(0.0, accent.with_alpha(0.2)), (1.0, accent.with_alpha(0.0))],
            ),
    );
    layers
}

impl Page for FirstLaunch {
    fn view<'a>(&'a mut self, ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
        match self.step {
            Step::Welcome => self.welcome(ui, cx),
            Step::Artists => div()
                .w_pct(1.0)
                .h_pct(1.0)
                .align_center()
                .justify_center()
                .child(self.picker.view(ui, cx).pad(60.0, 30.0, 60.0, 30.0)),
        }
    }
}

impl Default for FirstLaunch {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;

    #[test]
    fn fresh_follows_the_store() {
        testkit::with_fake_cx(|cx| {
            assert_eq!(
                FirstLaunch::is_fresh(cx),
                store::is_fresh_install(&cx.settings, &cx.db).unwrap()
            );
            cx.settings.mark_first_launch_seen();
            assert!(!FirstLaunch::is_fresh(cx));
        });
    }

    #[test]
    fn continue_saves_the_name() {
        testkit::with_fake_cx(|cx| {
            let mut p = FirstLaunch::new();
            p.name = "  Ali ".into();
            p.continue_(cx);
            assert_eq!(cx.settings.name(), "Ali");
            assert_eq!(p.step, Step::Artists);
        });
    }

    #[test]
    fn picker_done_marks_seen() {
        testkit::with_fake_cx(|cx| {
            let mut p = FirstLaunch::new();
            p.step = Step::Artists;
            assert!(!cx.settings.first_launch_seen());
            FirstLaunch::picker_done(cx);
            assert!(cx.settings.first_launch_seen());
            assert!(!FirstLaunch::is_fresh(cx));
        });
    }

    #[test]
    fn every_step_builds() {
        testkit::with_fake_cx(|cx| {
            let mut ui = engine::testing::ui_only();
            for step in [Step::Welcome, Step::Artists] {
                let mut p = FirstLaunch::new();
                p.step = step;
                let _ = p.view(&mut ui, cx);
            }
        });
    }

    #[test]
    fn a_restore_holds_the_page_until_continue() {
        testkit::with_fake_cx(|cx| {
            let mut ui = engine::testing::ui_only();
            let mut p = FirstLaunch::new();
            p.backup.step = BackupStep::Working(RESTORING.into());
            let _ = p.view(&mut ui, cx);
            assert!(p.restoring() && !p.restored);
            // the restore wrote the settings, as the real one does
            cx.settings.set_name("Mira");
            cx.settings.mark_first_launch_seen();
            assert!(FirstLaunch::is_fresh(cx));
            let _ = p.view(&mut ui, cx);
            assert!(p.restored && !p.restoring());
            assert_eq!(p.backup.step, BackupStep::None);
            HOLD.set(false);
            assert!(!FirstLaunch::is_fresh(cx));
        });
    }

    #[test]
    fn continue_during_the_restore_still_restarts() {
        use crate::pages::backup::tests::{cx_of, restarts_once, with_services};
        with_services(|rt, s, inbox| {
            let file = s.store.backups("t").build(1).unwrap();
            cx_of(s, &testkit::fake_state(), |cx| {
                let mut p = FirstLaunch::new();
                p.backup.restore(cx, file);
                let _ = p.view(&mut engine::testing::ui_only(), cx);
                assert!(HOLD.replace(false));
            });
            restarts_once(rt, inbox);
        });
    }

    /// The page isn't drawn after Continue, so it must not keep what a late failure has to say.
    #[test]
    fn continue_lets_go_of_the_restore() {
        testkit::with_fake_cx(|cx| {
            let mut ui = engine::testing::ui_only();
            let mut p = FirstLaunch::new();
            p.restored = true;
            p.backup = crate::pages::backup::tests::endless(cx);
            HOLD.set(true);
            cx.settings.mark_first_launch_seen();
            for n in 0..200 {
                engine::testing::layout(&mut ui, 1280.0, 800.0, |ui| p.view(ui, cx));
                engine::testing::advance(&mut ui, 16);
                if n == 150 {
                    let r = ui.rect(id("fl.continue")).expect("shown");
                    engine::testing::pointer(&mut ui, r.x + r.w / 2.0, r.y + r.h / 2.0);
                    engine::testing::press(&mut ui, Default::default());
                    engine::testing::release(&mut ui);
                }
            }
            assert!(!HOLD.get());
            assert!(!p.backup.is_restoring());
        });
    }

    #[test]
    fn a_failed_restore_lets_the_page_go() {
        testkit::with_fake_cx(|cx| {
            let mut ui = engine::testing::ui_only();
            let mut p = FirstLaunch::new();
            HOLD.set(true);
            p.backup.step = BackupStep::Note {
                title: "Couldn't restore".into(),
                text: "x".into(),
            };
            let _ = p.view(&mut ui, cx);
            assert!(!p.restoring());
            assert!(!HOLD.get());
        });
    }
}
