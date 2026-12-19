//! Now playing's Equalizer tab and the Sound path panel (mockup `.eqp`).
//!
//! The small helpers here (`shape`, `done`, the preset click, the device line, the graph) are this file's
//! own: the Equalizer page's versions live on the settings lane and are not on this branch yet.

use super::EqTab;
use crate::pages::now_playing;
use crate::{AppCx, Msg, Route};
use audio::eq::{EQ_MAX_MB, EqDesign, eq_presets};
use audio::output::SoundOutput;
use audio::sound_path::{PathIcon, PathSettings, sound_path_groups, sound_path_reason, sound_path_verdict};
use audio::{FineTuneSetting, PlayerDetail, SoundSettings};
use engine::widgets::switch;
use engine::{Cursor, El, Id, Path, PathStyle, Rect, Role, Side, TextStyle, Theme, Ui};
use engine::{col, div, icon, id, paint, row, sub, text as words};
use std::collections::{HashMap, HashSet};

const GRAPH_HEIGHT: f32 = 250.0;

/// What the Sound path panel needs to know the listener turned on.
pub fn path_settings(s: &SoundSettings, d: &PlayerDetail) -> PathSettings {
    PathSettings {
        eq_on: s.eq_on && !s.compare,
        eq_name: s.eq_preset.clone(),
        leveling: s.same_loudness,
        fade_seconds: s.fade_seconds,
        speed: s.speed,
        pitch: s.pitch,
        trim: d.trim,
        mono: s.mono,
        skip_silence: s.skip_silence,
        spatial: s.spatial_on,
        sound_set: s.per_device.then_some(s.sound_set),
        tuning: s.tune != FineTuneSetting::neutral() && !s.compare,
    }
}

/// The line under "Sound path".
pub fn path_lead(bot_channel: Option<&str>) -> String {
    match bot_channel {
        Some(c) => format!("Discord · {c}: friends hear it there, this computer stays silent."),
        None => "Every step from the song to your speakers, live.".into(),
    }
}

fn header_status(s: &SoundSettings) -> String {
    if s.eq_on {
        let name = s
            .eq_preset
            .as_deref()
            .map_or("Custom", |p| p.strip_prefix(audio::autoeq::AUTOEQ_PREFIX).unwrap_or(p));
        format!("On · {name}")
    } else if s.tune != FineTuneSetting::neutral() {
        "Off · Tuning still works".into()
    } else {
        "Off".into()
    }
}

fn device_line(o: &SoundOutput, headphones_set: bool) -> String {
    if headphones_set {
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

/// The level a pointer height means, in half-dB steps.
fn mb_at(y: f32, top: f32, bottom: f32) -> i32 {
    let t = ((y - top) / (bottom - top)).clamp(0.0, 1.0);
    let mb = EQ_MAX_MB as f32 - t * (2 * EQ_MAX_MB) as f32;
    (mb / 50.0).round() as i32 * 50
}

fn with_levels(s: &SoundSettings, changes: &[(usize, i32)]) -> SoundSettings {
    let mut s = s.clone();
    for &(b, mb) in changes {
        if let Some(l) = s.eq_levels_mb.get_mut(b) {
            *l = mb;
        }
    }
    s.eq_preset = None;
    s.eq_on = true;
    s
}

fn with_preset(s: &SoundSettings, name: &str) -> SoundSettings {
    let mut s = s.clone();
    if let Some((n, levels)) = eq_presets().into_iter().find(|(n, _)| *n == name) {
        s.eq_preset = Some(n.into());
        s.eq_base = Some(n.into());
        s.eq_levels_mb = levels;
        s.eq_on = true;
    }
    s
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

#[derive(Default)]
struct Drag(Option<usize>);

/// Points drag up and down; a tap sets the nearest band. Saved when the drag ends.
fn graph<'a>(ui: &mut Ui, cx: &mut AppCx, s: &SoundSettings) -> El<'a> {
    let gid = id("eqp.graph");
    let hz = s.eq_shape.hz;
    let bounds = |r: Rect| (r.x + 6.0, r.x + r.w - 6.0, r.y + 12.0, r.y + r.h - 12.0);
    let x_of = |hz: f64, l: f32, r: f32| l + ((hz / 20.0).log10() / 1000f64.log10()) as f32 * (r - l);
    let y_of = |mb: f32, t: f32, b: f32| t + (EQ_MAX_MB as f32 - mb) / (2 * EQ_MAX_MB) as f32 * (b - t);

    let (clicked, pressed) = (ui.clicked(gid), ui.pressed(gid));
    let mut drag = ui.memory::<Drag>(gid).0;
    if let Some(((px, py), r)) = ui.pointer().zip(ui.rect(gid)) {
        let (l, rt, t, b) = bounds(r);
        let nearest = || {
            (0..hz.len())
                .min_by(|&a, &c| {
                    (x_of(hz[a], l, rt) - px)
                        .abs()
                        .total_cmp(&(x_of(hz[c], l, rt) - px).abs())
                })
                .unwrap_or(0)
        };
        if pressed {
            let band = drag.unwrap_or_else(nearest);
            drag = Some(band);
            cx.set_sound(with_levels(cx.sound(), &[(band, mb_at(py, t, b))]), false);
        } else if drag.take().is_some() {
            cx.set_sound(cx.sound().clone(), true);
        } else if clicked {
            cx.set_sound(with_levels(cx.sound(), &[(nearest(), mb_at(py, t, b))]), true);
        }
    } else if drag.take().is_some() {
        cx.set_sound(cx.sound().clone(), true);
    }
    ui.memory::<Drag>(gid).0 = drag;

    let (levels, on) = (s.eq_levels_mb, s.eq_on);
    let design = EqDesign::new(&levels, 48_000, &s.eq_shape);
    let canvas = paint(move |p, r| {
        let th = *p.theme;
        let (l, rt, t, b) = bounds(r);
        for mb in [1200, 0, -1200] {
            let y = y_of(mb as f32, t, b);
            p.scene.fill(
                Rect::new(l, y - 0.5, rt - l, 1.0),
                0.0,
                th.ink(if mb == 0 { 0.16 } else { 0.06 }),
            );
        }
        let mut curve = Path::new();
        for i in 0..120 {
            let f = 20.0 * 1000f64.powf(i as f64 / 119.0);
            let mb = (design.response_db(f) * 100.0).clamp(-1200.0, 1200.0) as f32;
            let (x, y) = (x_of(f, l, rt), y_of(mb, t, b));
            if i == 0 {
                curve.move_to(x, y)
            } else {
                curve.line_to(x, y)
            }
        }
        let ink = if on { th.accent } else { th.ink(0.3) };
        p.scene.path(
            p.text,
            &curve,
            PathStyle::Stroke {
                width: 2.5,
                dash: None,
                round: true,
            },
            ink,
        );
        for (i, &f) in hz.iter().enumerate() {
            let (x, y) = (x_of(f, l, rt), y_of(levels[i] as f32, t, b));
            p.scene.path(p.text, &Path::circle(x, y, 3.5), PathStyle::Fill, ink);
        }
    });
    canvas.id(gid).cursor(Cursor::Pointer).w_full().h(GRAPH_HEIGHT)
}

/// The Equalizer tab of Now playing.
pub fn compact<'a>(ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
    let th = *ui.theme();
    let me = id("eqp");
    let s = cx.sound().clone();

    let (cmp_id, reset_id, sw_id) = (sub(me, 1), sub(me, 2), sub(me, 3));
    if ui.clicked(cmp_id) {
        let mut n = s.clone();
        n.compare = !n.compare;
        cx.set_sound(n, false);
    }
    if ui.clicked(reset_id) {
        cx.set_sound(with_preset(&s, "Flat"), true);
    }
    if ui.clicked(sw_id) || ui.clicked(sub(sw_id, 1)) {
        let mut n = s.clone();
        n.eq_on = !n.eq_on;
        cx.set_sound(n, true);
    }
    // the full page's tabs, opened here so the listener stays in Now playing
    let tab_id = sub(me, 5);
    let on = *ui.memory::<EqTab>(tab_id);
    let (tabs, picked) = super::tab_row(ui, &th, me, on, s.tune == FineTuneSetting::neutral());
    if let Some(t) = picked {
        *ui.memory::<EqTab>(tab_id) = t;
    }

    let head = row()
        .align_center()
        .gap(14.0)
        .child(words(
            "Equalizer",
            TextStyle::manrope(22.0, 800).color(th.ink(1.0)).lines(1),
        ))
        .child(words(
            header_status(&s),
            TextStyle::albert(13.0, 400).color(th.ink(0.55)).lines(1),
        ))
        .child(
            row()
                .grow(1.0)
                .justify_end()
                .align_center()
                .gap(6.0)
                .child(pill(
                    ui,
                    &th,
                    cmp_id,
                    if s.compare { "Original" } else { "Compare" },
                    s.compare,
                    true,
                ))
                .child(pill(ui, &th, reset_id, "Reset", false, false))
                .child(
                    div()
                        .id(sw_id)
                        .margin(0.0, 0.0, 0.0, 10.0)
                        .role(Role::Toggle)
                        .label("Equalizer")
                        .toggled(s.eq_on)
                        .cursor(Cursor::Pointer)
                        .child(switch(ui, sub(sw_id, 1), s.eq_on)),
                ),
        );

    let device = cx.state.detail.output.clone().map(|o| {
        let headphones = s.sound_set == audio::SoundSet::Headphones;
        let (name, line) = if s.per_device {
            (
                if headphones { "headphones" } else { "volume" },
                device_line(&o, headphones),
            )
        } else {
            ("volume", format!("{}. One sound for everything.", o.name))
        };
        row()
            .align_center()
            .gap(10.0)
            .margin(14.0, 0.0, 0.0, 0.0)
            .child(icon(name, 16.0, th.accent))
            .child(
                words(line, TextStyle::albert(13.0, 400).color(th.ink(0.55)).lines(2))
                    .grow(1.0)
                    .min_w(0.0),
            )
    });

    let preset = s.eq_preset.as_deref();
    let mut presets = row().wrap().gap(4.0).margin(26.0, 0.0, 0.0, -11.0);
    for (i, (name, _)) in eq_presets().into_iter().enumerate() {
        let pid = sub(me, 100 + i as u64);
        if ui.clicked(pid) {
            cx.set_sound(with_preset(&s, name), true);
        }
        presets = presets.child(pill(ui, &th, pid, name, preset == Some(name), false));
    }

    let dim = if s.compare {
        0.45
    } else if s.eq_on {
        1.0
    } else {
        0.4
    };
    // the headphone search lives in ui memory, which forgets what goes unasked; asking each frame keeps it across tabs
    let key = sub(me, 6);
    ui.memory::<Option<super::headphone::HeadphoneTab>>(key);
    let body = match on {
        EqTab::Graph => {
            let g = graph(ui, cx, &s).opacity(dim);
            let hz_names = row()
                .justify_between()
                .margin(12.0, 0.0, 0.0, 0.0)
                .children(s.eq_shape.hz.iter().map(|&f| {
                    let name = if f >= 1000.0 {
                        format!("{}k", (f / 1000.0).round())
                    } else {
                        format!("{}", f.round())
                    };
                    words(name, TextStyle::albert(11.0, 400).color(th.ink(0.4)))
                }));
            let hint = words(
                "Drag a point up for more of that sound, down for less.",
                TextStyle::albert(12.0, 400).color(th.ink(0.4)),
            )
            .margin(16.0, 0.0, 0.0, 0.0);
            col().child(g).child(hz_names.opacity(dim)).child(hint)
        }
        EqTab::Bands => super::bands::view(ui, cx).opacity(dim),
        EqTab::Headphone => {
            let mut t = ui
                .memory::<Option<super::headphone::HeadphoneTab>>(key)
                .take()
                .unwrap_or_else(|| super::headphone::HeadphoneTab::new(cx));
            let el = super::headphone::view(ui, cx, &mut t);
            *ui.memory::<Option<super::headphone::HeadphoneTab>>(key) = Some(t);
            el
        }
        EqTab::Tuning => super::tuning::view(ui, cx),
    };
    if on != EqTab::Graph {
        cx.player.spectrum.set_listening(false);
    }

    col()
        .w_full()
        .h_full()
        .child(head)
        .child_opt(device)
        .child(presets.opacity(dim))
        .child(tabs.no_shrink())
        .child(
            col()
                .grow(1.0)
                .min_h(0.0)
                .scroll_y(sub(me, 7))
                // room for the scroll bar, so it never sits on the rows' right ends
                .pad(26.0, 14.0, 0.0, 0.0)
                .child(body),
        )
}

fn path_icon(i: PathIcon) -> &'static str {
    match i {
        PathIcon::Source => "database",
        PathIcon::File => "doc",
        PathIcon::Decoder => "gauge",
        PathIcon::SoundSet | PathIcon::Headphones => "headphones",
        PathIcon::Equalizer => "equalizer",
        PathIcon::Volume | PathIcon::Speakers => "volume",
        PathIcon::Mono => "volume-off",
        PathIcon::Silence => "cut",
        PathIcon::Spatial => "sparkle",
        PathIcon::Server => "computer",
        PathIcon::Receives => "download",
    }
}

/// The Sound path panel of Now playing.
pub fn sound_path<'a>(ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
    let th = *ui.theme();
    let me = id("sp");
    let (ink2, accent) = (th.ink(0.6), th.accent);
    let detail = cx.state.detail.clone();
    let ps = path_settings(cx.sound(), &detail);

    let channel = match &cx.state.desktop.bot {
        Some(platform::bot::BotStatus::InVoice { channel, .. }) => Some(channel.as_str()),
        _ => None,
    };
    let lead = path_lead(channel);
    let coming = cx
        .state
        .player
        .current()
        .and_then(|s| detail.better_coming.get(&s.id.0))
        .cloned();
    let names: HashMap<String, String> =
        serde_json::from_str(&cx.settings.add_on_names_raw().unwrap_or_default()).unwrap_or_default();
    let installed: HashSet<String> = sources::lossless::parse_add_ons(&cx.settings.add_ons_raw().unwrap_or_default())
        .into_iter()
        .map(|a| a.key)
        .collect();
    let label = |k: &str| sources::choose::add_on_label(k, &names, &installed);
    let groups = sound_path_groups(&detail.sound, &ps, detail.output.as_ref(), coming.as_deref(), &label);
    let verdict = sound_path_verdict(&detail.sound, &ps, detail.output.as_ref());
    let open_eq = sound_path_reason(&detail.sound, &ps, detail.output.as_ref()) == Some("the equalizer is on");

    let (close_id, eq_id) = (sub(me, 1), sub(me, 2));
    if ui.clicked(close_id) {
        cx.msg(Msg::NowPlaying(now_playing::Msg::SoundPath(false)));
    }
    if ui.clicked(eq_id) {
        cx.nav.go(Route::Equalizer);
    }

    let close = row()
        .id(close_id)
        .role(Role::Button)
        .label("Close")
        .cursor(Cursor::Pointer)
        .focusable()
        .size(34.0, 34.0)
        .no_shrink()
        .circle()
        .justify_center()
        .align_center()
        .bg(th.ink(if ui.hovered(close_id) { 0.14 } else { 0.07 }))
        .child(words("×", TextStyle::albert(20.0, 400).color(th.ink(1.0))));
    let head = row()
        .align_center()
        .child(words("Sound path", TextStyle::manrope(20.0, 800).color(th.ink(1.0)).lines(1)).grow(1.0))
        .child(close);

    let verdict_box = col()
        .margin(14.0, 0.0, 0.0, 0.0)
        .pad(14.0, 16.0, 14.0, 16.0)
        .radius(14.0)
        .bg(th.ink(0.05))
        .border(1.0, th.ink(0.08))
        .child(
            row()
                .wrap()
                .child(words("Bit-perfect: ", TextStyle::albert(16.0, 600).color(ink2)))
                .child(words(verdict, TextStyle::albert(16.0, 700).color(th.ink(1.0)))),
        )
        .child_if(open_eq, || {
            row()
                .id(eq_id)
                .role(Role::Link)
                .label("Open equalizer")
                .cursor(Cursor::Pointer)
                .focusable()
                .margin(8.0, 0.0, 0.0, 0.0)
                .child(words("Open equalizer ›", TextStyle::albert(14.0, 600).color(accent)))
        });

    let mut list = col().w_full().pad(0.0, 14.0, 24.0, 0.0);
    for (g, group) in groups.iter().enumerate() {
        let dot = div()
            .size(12.0, 12.0)
            .circle()
            .bg(if group.lit { accent } else { th.ink(0.3) });
        let mut head = row()
            .align_center()
            .gap(10.0)
            .margin(if g == 0 { 0.0 } else { 18.0 }, 0.0, 0.0, 0.0)
            .child(dot)
            .child(words(
                group.name.to_uppercase(),
                TextStyle::albert(12.5, 800).tracking(0.07).color(th.ink(0.8)).lines(1),
            ));
        if group.lit {
            head = head.child(words("Changes the sound", TextStyle::albert(12.5, 600).color(accent)));
        }
        list = list.child(head.pad(0.0, 0.0, 8.0, 0.0).hairline(Side::Bottom, th.ink(0.08)));
        for (r, rw) in group.rows.iter().enumerate() {
            let nid = sub(me, 1000 + (g * 20 + r) as u64);
            if ui.clicked(nid) {
                let v = ui.memory::<bool>(nid);
                *v = !*v;
            }
            let shown = *ui.memory::<bool>(nid);
            let mut line = row()
                .align_center()
                .gap(12.0)
                .pad(10.0, 0.0, 10.0, 3.0)
                .child(
                    div()
                        .size(6.0, 6.0)
                        .circle()
                        .bg(if rw.hot { accent } else { th.ink(0.3) })
                        .no_shrink(),
                )
                .child(icon(path_icon(rw.icon), 20.0, if rw.hot { th.ink(1.0) } else { ink2 }))
                .child(words(
                    rw.title.clone(),
                    TextStyle::albert(15.0, 700).color(th.ink(1.0)).lines(1),
                ))
                .child(
                    words(
                        rw.detail.clone(),
                        TextStyle::albert(13.0, if rw.hot { 600 } else { 400 })
                            .color(if rw.hot { accent } else { ink2 })
                            .lines(2),
                    )
                    .grow(1.0)
                    .min_w(0.0),
                );
            if rw.note.is_some() {
                line = line.child(
                    row()
                        .id(nid)
                        .role(Role::Button)
                        .label("About this step")
                        .cursor(Cursor::Pointer)
                        .focusable()
                        .size(32.0, 32.0)
                        .no_shrink()
                        .justify_center()
                        .align_center()
                        .child(icon("info", 20.0, th.ink(if shown { 1.0 } else { 0.55 }))),
                );
            }
            list = list.child(line);
            if let (true, Some(n)) = (shown, &rw.note) {
                list = list.child(
                    col()
                        .margin(0.0, 0.0, 6.0, 21.0)
                        .pad(10.0, 12.0, 10.0, 12.0)
                        .radius(12.0)
                        .bg(th.pop)
                        .child(words(n.clone(), TextStyle::albert(12.5, 400).color(ink2))),
                );
            }
        }
        if !group.idle.is_empty() {
            let mut chips = row()
                .wrap()
                .gap(6.0)
                .align_center()
                .pad(4.0, 0.0, 6.0, 21.0)
                .child(words("Left alone", TextStyle::albert(12.0, 600).color(ink2)));
            for c in &group.idle {
                chips = chips.child(
                    row()
                        .align_center()
                        .pad(4.0, 10.0, 4.0, 10.0)
                        .radius(11.0)
                        .bg(th.ink(0.07))
                        .child(words(c.clone(), TextStyle::albert(12.0, 400).color(ink2).lines(1))),
                );
            }
            list = list.child(chips);
        }
    }
    let line = div().absolute().left(5.0).top(6.0).bottom(0.0).w(2.0).bg(th.ink(0.14));
    let scroller = col()
        .w_full()
        .child(line)
        .child(list)
        .scroll_y(sub(me, 3))
        .pad(0.0, 14.0, 0.0, 0.0)
        .grow(1.0)
        .margin(16.0, 0.0, 0.0, 0.0);

    col()
        .w_full()
        .h_full()
        .child(head)
        .child(words(lead, TextStyle::albert(13.5, 400).color(ink2)).margin(4.0, 0.0, 0.0, 0.0))
        .child(verdict_box)
        .child(scroller)
}

#[cfg(test)]
mod tests {
    use super::*;
    use audio::SoundSet;
    use audio::sound_path::{AudioFormat, SoundReport};

    fn sound() -> SoundSettings {
        SoundSettings::read(&audio::fake::MemoryPrefs::default())
    }

    #[test]
    fn compare_takes_eq_and_tuning_out() {
        let mut s = sound();
        s.eq_on = true;
        s.compare = true;
        s.tune.gain_db = 3;
        let p = path_settings(&s, &PlayerDetail::default());
        assert!(!p.eq_on);
        assert!(!p.tuning);
        s.compare = false;
        let p = path_settings(&s, &PlayerDetail::default());
        assert!(p.eq_on && p.tuning);
    }

    #[test]
    fn sound_set_only_per_device() {
        let mut s = sound();
        s.per_device = false;
        assert_eq!(path_settings(&s, &PlayerDetail::default()).sound_set, None);
        s.per_device = true;
        s.sound_set = SoundSet::Speaker;
        assert_eq!(
            path_settings(&s, &PlayerDetail::default()).sound_set,
            Some(SoundSet::Speaker)
        );
    }

    #[test]
    fn lead() {
        assert_eq!(path_lead(None), "Every step from the song to your speakers, live.");
        assert_eq!(
            path_lead(Some("General")),
            "Discord · General: friends hear it there, this computer stays silent."
        );
    }

    #[test]
    fn groups_come_from_audio() {
        let f = |rate| AudioFormat {
            rate,
            bits: "32-bit float".into(),
            channels: 2,
        };
        let m = SoundReport {
            origin: Some("youtube".into()),
            codec: Some("opus".into()),
            decoded: Some(f(48_000)),
            sent: Some(f(48_000)),
            host: Some("PipeWire".into()),
            ..Default::default()
        };
        let ps = path_settings(&sound(), &PlayerDetail::default());
        let g = sound_path_groups(&m, &ps, None, None, &|_| None);
        let names: Vec<&str> = g.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["Input", "Spotifry", "Sound server", "Output"]);
    }

    #[test]
    fn snaps_to_half_db() {
        assert_eq!(mb_at(0.0, 0.0, 100.0), 1200);
        assert_eq!(mb_at(50.0, 0.0, 100.0), 0);
        assert_eq!(mb_at(1000.0, 0.0, 100.0), -1200);
    }

    #[test]
    fn views_build() {
        crate::testkit::with_fake_cx(|cx| {
            let mut ui = engine::testing::ui_only();
            let _ = compact(&mut ui, cx);
            let _ = sound_path(&mut ui, cx);
        });
    }
}
