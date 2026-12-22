//! The Equalizer page: header, the device it is for, presets and the four tabs. 07.18 and later fill the tabs.

pub mod bands;
mod compact;
pub mod graph;
pub mod headphone;
pub mod text;
pub mod tuning;
pub use compact::{compact, sound_path};

use crate::{AppCx, Page, Route};
use audio::eq::eq_presets;
use audio::output::SoundOutput;
use audio::settings::set_per_device;
use audio::{FineTuneSetting, SoundSet, SoundSettings};
use engine::widgets::switch;
use engine::{Cursor, El, Role, Side, TextStyle, Ui, col, div, icon, id, row, sub, text as words};
use engine::{Id, Theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum EqTab {
    #[default]
    Graph,
    Bands,
    Headphone,
    Tuning,
}

const TABS: [(EqTab, &str); 4] = [
    (EqTab::Graph, "Graph"),
    (EqTab::Bands, "Bands"),
    (EqTab::Headphone, "Headphone correction"),
    (EqTab::Tuning, "Tuning"),
];

/// The Graph / Bands / Headphone correction / Tuning row, with the dot on Tuning when it is changed; the tab clicked.
pub(crate) fn tab_row<'a>(ui: &Ui, th: &Theme, me: Id, on: EqTab, neutral: bool) -> (El<'a>, Option<EqTab>) {
    let mut tabs = row()
        .gap(28.0)
        .margin(30.0, 0.0, 0.0, 0.0)
        .w_full()
        .hairline(Side::Bottom, th.ink(0.08));
    let mut clicked = None;
    for (i, (t, label)) in TABS.iter().enumerate() {
        let tid = sub(me, 200 + i as u64);
        if ui.clicked(tid) {
            clicked = Some(*t);
        }
        let picked = on == *t;
        let hot = picked || ui.hovered(tid);
        let mut word = row()
            .id(tid)
            .role(Role::Tab)
            .label(*label)
            .cursor(Cursor::Pointer)
            .focusable()
            .align_center()
            .pad(0.0, 0.0, 13.0, 0.0)
            .child(words(
                *label,
                TextStyle::albert(15.0, 600)
                    .color(th.ink(if hot { 1.0 } else { 0.45 }))
                    .lines(1),
            ));
        if *t == EqTab::Tuning && !neutral {
            word = word.child(
                div()
                    .size(6.0, 6.0)
                    .circle()
                    .bg(th.accent)
                    .margin(0.0, 0.0, 0.0, 6.0)
                    .tooltip("Changed", None, Side::Top),
            );
        }
        if picked {
            word = word.hairline(Side::Bottom, th.ink(1.0));
        }
        tabs = tabs.child(word);
    }
    (tabs, clicked)
}

pub struct EqualizerPage {
    pub tab: EqTab,
    head: headphone::HeadphoneTab,
}

impl EqualizerPage {
    pub fn new(_cx: &AppCx) -> Self {
        Self {
            tab: EqTab::Graph,
            head: headphone::HeadphoneTab::new(_cx),
        }
    }
}

pub fn device_title(set: &str) -> &'static str {
    if set == "headphones" {
        "For: Headphones"
    } else {
        "For: Speakers"
    }
}

pub fn device_line(o: &SoundOutput, set: &str) -> String {
    if set == "headphones" {
        let who = match (o.headphones, o.bluetooth) {
            (false, _) => "Headphones".to_string(),
            (true, true) => format!("{} · Bluetooth", o.name),
            (true, false) => o.name.clone(),
        };
        format!("{who}. Changes here are for these headphones only. Unplug them to set the speakers' sound.")
    } else {
        let who = if o.headphones { "Speakers" } else { &o.name };
        format!("{who}. Changes here are for the speakers only. Plug in headphones to set their sound.")
    }
}

fn set_word(s: SoundSet) -> &'static str {
    match s {
        SoundSet::Headphones => "headphones",
        SoundSet::Speaker => "speaker",
    }
}

/// `s` after a drag: no preset, those band levels, the equalizer on.
fn shaped(s: &SoundSettings, changes: &[(usize, i32)]) -> SoundSettings {
    let mut s = s.clone();
    for &(band, mb) in changes {
        if let Some(l) = s.eq_levels_mb.get_mut(band) {
            *l = mb;
        }
    }
    s.eq_preset = None;
    s.eq_on = true;
    s
}

fn preset_set(s: &SoundSettings, name: &str) -> SoundSettings {
    let mut s = s.clone();
    if let Some((n, levels)) = eq_presets().into_iter().find(|(n, _)| *n == name) {
        s.eq_preset = Some(n.into());
        s.eq_base = Some(n.into());
        s.eq_levels_mb = levels;
        s.eq_on = true;
    }
    s
}

/// Any drag on the graph or the bands; saved by `done` when it ends.
pub fn shape(cx: &mut AppCx, changes: &[(usize, i32)]) {
    cx.set_sound(shaped(cx.sound(), changes), false);
}

/// A drag that ends on the frame it moved: `shape` then `done` would save the levels from before it.
pub fn shape_and_done(cx: &mut AppCx, changes: &[(usize, i32)]) {
    cx.set_sound(shaped(cx.sound(), changes), true);
}

pub fn done(cx: &mut AppCx) {
    cx.set_sound(cx.sound().clone(), true);
}

pub fn pick_preset(cx: &mut AppCx, name: &str) {
    cx.set_sound(preset_set(cx.sound(), name), true);
}

pub fn reset_eq(cx: &mut AppCx) {
    cx.set_sound(preset_set(cx.sound(), "Flat"), true);
}

fn pill<'a>(ui: &Ui, th: &Theme, i: Id, label: &'a str, on: bool, strong: bool) -> El<'a> {
    let hot = ui.hovered(i);
    let (fg, bg) = if on && strong {
        (th.on_accent, th.accent)
    } else if on {
        (th.ink(1.0), th.ink(0.12))
    } else {
        (
            th.ink(if hot { 1.0 } else { 0.55 }),
            th.ink(if hot { 0.07 } else { 0.0 }),
        )
    };
    row()
        .id(i)
        .role(Role::Button)
        .label(label)
        .cursor(Cursor::Pointer)
        .focusable()
        .pad(6.0, 11.0, 6.0, 11.0)
        .radius(15.0)
        .bg(bg)
        .child(words(
            label,
            TextStyle::albert(14.0, if on { 600 } else { 400 }).color(fg).lines(1),
        ))
}

impl Page for EqualizerPage {
    fn view<'a>(&'a mut self, ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
        let th = *ui.theme();
        let me = id("equalizer");
        let s = cx.sound().clone();
        let preset = s.eq_preset.as_deref();
        let neutral = s.tune == FineTuneSetting::neutral();

        let back = sub(me, 1);
        if ui.clicked(back) {
            cx.nav.go(Route::Settings);
        }
        let (cmp_id, reset_id, sw_id) = (sub(me, 2), sub(me, 3), sub(me, 4));
        if ui.clicked(cmp_id) {
            let mut n = s.clone();
            n.compare = !n.compare;
            cx.set_sound(n, false);
        }
        if ui.clicked(reset_id) {
            reset_eq(cx);
        }
        if ui.clicked(sw_id) || ui.clicked(sub(sw_id, 1)) {
            let mut n = s.clone();
            n.eq_on = !n.eq_on;
            cx.set_sound(n, true);
        }

        let status = text::header_status(s.eq_on, preset, neutral);
        let header = row()
            .align_end()
            .gap(18.0)
            .margin(18.0, 0.0, 0.0, 0.0)
            .child(words(
                "Equalizer",
                TextStyle::manrope(46.0, 800).color(th.ink(1.0)).lines(1),
            ))
            .child(words(status, TextStyle::albert(14.0, 400).color(th.ink(0.55)).lines(1)).margin(0.0, 0.0, 6.0, 0.0))
            .child(
                row()
                    .grow(1.0)
                    .justify_end()
                    .align_center()
                    .gap(6.0)
                    .pad(0.0, 0.0, 4.0, 0.0)
                    .child(
                        pill(
                            ui,
                            &th,
                            cmp_id,
                            if s.compare { "Original" } else { "Compare" },
                            s.compare,
                            true,
                        )
                        .tooltip("Hear the music without your changes", None, Side::Top),
                    )
                    .child(pill(ui, &th, reset_id, "Reset", false, false))
                    .child(
                        div()
                            .id(sw_id)
                            .margin(0.0, 0.0, 0.0, 10.0)
                            .role(Role::Toggle)
                            .label("Equalizer")
                            .toggled(s.eq_on)
                            .cursor(Cursor::Pointer)
                            .tooltip("Equalizer on or off", None, Side::Top)
                            .child(switch(ui, sub(sw_id, 1), s.eq_on)),
                    ),
            );

        let device = cx
            .state
            .detail
            .output
            .clone()
            .map(|o| device_row(ui, cx, &th, me, &s, &o));

        let mut pre = row()
            .wrap()
            .gap(4.0)
            .margin(22.0, 0.0, 0.0, -11.0)
            .opacity(if s.compare {
                0.45
            } else if s.eq_on {
                1.0
            } else {
                0.4
            });
        let names: Vec<&'static str> = eq_presets().into_iter().map(|(n, _)| n).collect();
        let extra = text::extra_chip(preset);
        for (i, n) in names.iter().enumerate() {
            let pid = sub(me, 100 + i as u64);
            if ui.clicked(pid) {
                pick_preset(cx, n);
            }
            pre = pre.child(pill(ui, &th, pid, n, preset == Some(n), false));
        }
        if let Some(e) = extra {
            pre = pre.child(pill(ui, &th, sub(me, 150), e, true, false));
        }

        let (tabs, picked) = tab_row(ui, &th, me, self.tab, neutral);
        if let Some(t) = picked {
            self.tab = t;
        }

        // 07.18-07.21 draw what each tab holds; Headphone correction and Tuning never dim for off
        let off_dims = matches!(self.tab, EqTab::Graph | EqTab::Bands) && !s.eq_on;
        if self.tab != EqTab::Graph {
            cx.player.spectrum.set_listening(false);
        }
        let graph = (self.tab == EqTab::Graph).then(|| graph::view(ui, cx));
        let bands = (self.tab == EqTab::Bands).then(|| bands::view(ui, cx));
        let head = (self.tab == EqTab::Headphone).then(|| headphone::view(ui, cx, &mut self.head));
        let tune = (self.tab == EqTab::Tuning).then(|| tuning::view(ui, cx));
        let body = col()
            .margin(26.0, 0.0, 0.0, 0.0)
            .child_opt(head)
            .child_opt(graph)
            .child_opt(bands)
            .child_opt(tune)
            .opacity(if s.compare {
                0.45
            } else if off_dims {
                0.4
            } else {
                1.0
            });

        col().pad(0.0, 0.0, 110.0, 0.0).child(
            col()
                .max_w(900.0)
                .w_full()
                .child(
                    row()
                        .id(back)
                        .role(Role::Button)
                        .label("Settings")
                        .cursor(Cursor::Pointer)
                        .align_center()
                        .gap(4.0)
                        .child(icon("back", 16.0, th.ink(if ui.hovered(back) { 1.0 } else { 0.6 })))
                        .child(words("Settings", TextStyle::albert(14.0, 600).color(th.ink(0.6)))),
                )
                .child(header)
                .child_opt(device)
                .child(pre)
                .child(tabs)
                .child(body),
        )
    }
}

fn device_row<'a>(ui: &mut Ui, cx: &mut AppCx, th: &Theme, me: Id, s: &SoundSettings, o: &SoundOutput) -> El<'a> {
    let sw_id = sub(me, 10);
    if ui.clicked(sw_id) || ui.clicked(sub(sw_id, 1)) {
        let now = if o.headphones {
            SoundSet::Headphones
        } else {
            SoundSet::Speaker
        };
        let new = set_per_device(&mut cx.prefs(), !s.per_device, now, s);
        cx.set_sound(new, false);
    }
    let sw = div()
        .id(sw_id)
        .role(Role::Toggle)
        .label("Separate sound for headphones")
        .toggled(s.per_device)
        .cursor(Cursor::Pointer)
        .child(switch(ui, sub(sw_id, 1), s.per_device));
    let set = set_word(s.sound_set);
    let ink2 = th.ink(0.55);
    let mut r = row()
        .align_center()
        .gap(20.0)
        .margin(26.0, 0.0, 0.0, 0.0)
        .pad(14.0, 0.0, 14.0, 0.0)
        .w_full()
        .hairline(Side::Top, th.ink(0.08))
        .hairline(Side::Bottom, th.ink(0.08));
    let (title, line) = if s.per_device {
        (device_title(set).to_string(), device_line(o, set))
    } else {
        (
            "Separate sound for headphones".to_string(),
            "Off · one sound for everything".to_string(),
        )
    };
    if s.per_device {
        r = r.child(
            row()
                .size(38.0, 38.0)
                .no_shrink()
                .circle()
                .justify_center()
                .align_center()
                .bg(th.accent.with_alpha(0.15))
                .child(icon(
                    if set == "headphones" { "headphones" } else { "volume" },
                    19.0,
                    th.accent,
                )),
        );
    }
    r = r.child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .child(words(title, TextStyle::albert(14.5, 600).color(th.ink(1.0)).lines(1)))
            .child(words(line, TextStyle::albert(13.0, 400).color(ink2).lines(2)).margin(2.0, 0.0, 0.0, 0.0)),
    );
    r.child(
        row()
            .align_center()
            .gap(14.0)
            .no_shrink()
            .child_if(s.per_device, || {
                words(
                    "Separate sound for headphones",
                    TextStyle::albert(13.0, 400).color(ink2).lines(1),
                )
            })
            .child(sw),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;

    fn out(name: &str, headphones: bool, bluetooth: bool) -> SoundOutput {
        SoundOutput {
            name: name.into(),
            headphones,
            bluetooth,
            spec: None,
            server: None,
        }
    }

    #[test]
    fn device_words() {
        let o = out("Sony WH-1000XM4", true, true);
        assert_eq!(
            device_line(&o, "headphones"),
            "Sony WH-1000XM4 · Bluetooth. Changes here are for these headphones only. Unplug them to set the speakers' sound."
        );
        let s = out("Built-in", false, false);
        assert_eq!(
            device_line(&s, "headphones"),
            "Headphones. Changes here are for these headphones only. Unplug them to set the speakers' sound."
        );
        assert_eq!(
            device_line(&s, "speaker"),
            "Built-in. Changes here are for the speakers only. Plug in headphones to set their sound."
        );
    }

    #[test]
    fn device_title_words() {
        assert_eq!(device_title("headphones"), "For: Headphones");
        assert_eq!(device_title("speaker"), "For: Speakers");
    }

    // the fake cx drops the queued sound, so the changes are checked on what is sent
    #[test]
    fn shaping_turns_eq_on() {
        let mut s = SoundSettings::read(&audio::fake::MemoryPrefs::default());
        s.eq_on = false;
        let s = shaped(&s, &[(3, -200)]);
        assert!(s.eq_on);
        assert_eq!(s.eq_preset, None);
        assert_eq!(s.eq_levels_mb[3], -200);
        testkit::with_fake_cx(|cx| {
            shape(cx, &[(3, -200)]);
            done(cx);
        });
    }

    #[test]
    fn preset_click() {
        let s = preset_set(&SoundSettings::read(&audio::fake::MemoryPrefs::default()), "Rock");
        assert_eq!(s.eq_preset.as_deref(), Some("Rock"));
        assert_eq!(s.eq_base.as_deref(), Some("Rock"));
        assert!(s.eq_on);
        testkit::with_fake_cx(|cx| pick_preset(cx, "Rock"));
    }

    #[test]
    fn reset() {
        let s = preset_set(
            &shaped(&SoundSettings::read(&audio::fake::MemoryPrefs::default()), &[(0, 300)]),
            "Flat",
        );
        assert_eq!(s.eq_preset.as_deref(), Some("Flat"));
        assert_eq!(s.eq_levels_mb, [0; 10]);
        testkit::with_fake_cx(reset_eq);
    }

    #[test]
    fn page_builds() {
        testkit::with_fake_cx(|cx| {
            let mut p = EqualizerPage::new(cx);
            let mut ui = engine::testing::ui_only();
            let _ = p.view(&mut ui, cx);
        });
    }
}
