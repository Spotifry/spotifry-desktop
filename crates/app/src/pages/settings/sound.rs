//! Sound & playback: device, quality, volume, crossfade, headphones, window.

use super::SettingsPage;
use crate::pages::kit::{ItemOpts, Job, action, item, section, seg_row, signed, slide_row, toggle_row};
use crate::{AppCx, Route};
use audio::dsp::SilenceRules;
use audio::{OutputChoice, SoundSettings, SpatialSetting, TransitionStyle};
use engine::{El, TextStyle, Ui, col, div, id, row, sub, text};

pub const FADE_LABELS: [&str; 5] = ["Off", "2 s", "5 s", "8 s", "12 s"];
const FADES: [u32; 5] = [0, 2, 5, 8, 12];

/// What the page keeps between frames: the lossless pane and the words rows borrow.
#[derive(Default)]
pub struct SoundState {
    lossless_open: bool,
    words: [String; 6],
    devices_open: bool,
    devices: Vec<OutputChoice>,
    devices_job: Option<Job<Vec<OutputChoice>>>,
}

impl SoundState {
    pub fn lossless_open(&self) -> bool {
        self.lossless_open
    }

    pub fn open_lossless(&mut self) {
        self.lossless_open = true;
    }
}

pub fn silence_note(db: i32) -> String {
    let w = if db <= -60 {
        "only true silence"
    } else if db >= -35 {
        "soft singing may go too"
    } else {
        "real gaps"
    };
    format!("{} dB · {w}", signed(db))
}

pub fn cut_note(cut: i32) -> String {
    format!("{cut}% · a new value is heard from the next song")
}

pub fn silence_reset_note() -> String {
    format!(
        "Back to {} dB and {}%",
        signed(SilenceRules::DEFAULT_DB),
        SilenceRules::DEFAULT_CUT_PERCENT
    )
}

/// A fade that isn't one of the five reads as Off.
pub fn fade_index(seconds: u32) -> usize {
    FADES.iter().position(|f| *f == seconds).unwrap_or(0)
}

pub fn pick_fade(cx: &mut AppCx, i: usize) {
    let mut s = cx.sound().clone();
    s.fade_seconds = FADES[i];
    cx.set_sound(s, true);
}

pub fn spatial_index(s: &SpatialSetting) -> Option<usize> {
    SpatialSetting::PRESETS.iter().position(|(_, p)| p == s)
}

pub fn shadow_text(hz: i32) -> String {
    format!("{hz} Hz")
}

pub fn cross_text(db: i32) -> String {
    format!("{} dB", signed(-db))
}

pub fn amount_text(n: i32) -> String {
    format!("{n}%")
}

pub fn lossless_line(monochrome: bool, add_ons: &[model::AddOn]) -> String {
    if !sources::lossless::lossless_on(monochrome, add_ons) {
        return "Off".into();
    }
    let n = add_ons.iter().filter(|a| a.on).count();
    let ons = format!("{n} add-on{}", if n == 1 { "" } else { "s" });
    match (monochrome, n) {
        (true, 0) => "On · Monochrome".into(),
        (true, _) => format!("On · Monochrome and {ons}"),
        (false, _) => format!("On · {ons}"),
    }
}

/// Under "Play through": the saved pick, or the default and what it is now.
pub fn device_line(picked: Option<&str>, devices: &[OutputChoice], now: Option<&str>) -> String {
    let saved = picked.map(|id| devices.iter().find(|d| d.id == id).map(|d| d.name.as_str()));
    match (saved, now) {
        (None, Some(n)) => format!("System default · {n}"),
        (None, None) => "System default".into(),
        (Some(Some(n)), _) => n.into(),
        // the list isn't read yet, or the device is unplugged and the default plays
        (Some(None), Some(n)) => n.into(),
        (Some(None), None) => "Picked device".into(),
    }
}

pub fn eq_line(on: bool, preset: Option<&str>) -> String {
    match (on, preset) {
        (false, _) => "Off".into(),
        (true, p) => format!("On · {}", p.unwrap_or("Custom")),
    }
}

/// Changes one sound value; `save` is false while a slider is dragged.
fn edit(cx: &mut AppCx, save: bool, f: impl FnOnce(&mut SoundSettings)) {
    let mut s = cx.sound().clone();
    f(&mut s);
    cx.set_sound(s, save);
}

/// Applies a slider's change, saving once the drag ends.
fn slid(cx: &mut AppCx, r: (Option<f32>, bool), f: impl FnOnce(&mut SoundSettings, i32)) {
    match r {
        (Some(v), done) => edit(cx, done, |s| f(s, v as i32)),
        (None, true) => edit(cx, true, |_| {}),
        _ => {}
    }
}

fn indent(el: El<'_>) -> El<'_> {
    col().margin(0.0, 0.0, 0.0, 22.0).child(el)
}

pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx, page: &'a mut SettingsPage) -> El<'a> {
    let th = *ui.theme();
    let me = id("sound");
    let s = cx.sound().clone();
    let add_ons = sources::lossless::parse_add_ons(&cx.settings.add_ons_raw().unwrap_or_default());
    let st = &mut page.sound;

    if st.lossless_open {
        let mut back = false;
        let el = super::lossless::view(ui, cx, &mut back);
        st.lossless_open = !back;
        return el;
    }

    let preset = s
        .eq_preset
        .as_deref()
        .map(|p| p.strip_prefix(audio::autoeq::AUTOEQ_PREFIX).unwrap_or(p));
    if let Some(d) = st.devices_job.as_mut().and_then(Job::take) {
        st.devices = d;
        st.devices_job = None;
    }
    let picked = cx.settings.output_device();
    let now_on = cx.state.detail.output.as_ref().map(|o| o.name.clone());
    st.words = [
        lossless_line(cx.settings.monochrome(), &add_ons),
        silence_note(s.silence_db),
        cut_note(s.silence_cut),
        silence_reset_note(),
        eq_line(s.eq_on, preset),
        device_line(picked.as_deref(), &st.devices, now_on.as_deref()),
    ];
    let w = &st.words;
    let n = |i: u64| sub(me, i);
    let clickable = ItemOpts {
        clickable: true,
        ..Default::default()
    };

    // Quality
    let (r_quality, pick) = seg_row(
        ui,
        n(1),
        "Save quality",
        Some("Songs you save to this computer"),
        &["High", "Low"],
        Some(cx.settings.save_low() as usize),
    );
    if let Some(i) = pick {
        cx.settings.set_save_low(i == 1);
    }
    let open = row()
        .gap(6.0)
        .align_center()
        .child(text("Open", TextStyle::albert(14.0, 400).color(th.ink(0.55)).lines(1)))
        .child(text("›", TextStyle::albert(18.0, 400).color(th.ink(0.45))));
    let (r_lossless, go) = item(ui, n(2), "Lossless", Some(&w[0]), clickable, Some(open));
    let lossless_open = go;
    let (r_jio, on) = toggle_row(
        ui,
        n(3),
        "JioSaavn 320 kbps",
        Some("Unofficial, may not work outside India."),
        cx.settings.jiosaavn(),
    );
    if let Some(v) = on {
        cx.settings.set_jiosaavn(v);
    }

    // Device
    let mut device = vec![];
    let (r, go) = item(ui, n(5), "Play through", Some(&w[5]), clickable, None);
    if go {
        st.devices_open = !st.devices_open;
        // read again on every open, so a device plugged in since shows up
        if st.devices_open {
            st.devices_job = Some(Job::spawn(cx, async {
                tokio::task::spawn_blocking(audio::output_devices)
                    .await
                    .unwrap_or_default()
            }));
        }
    }
    device.push(r);
    if st.devices_open {
        let tick = |on: bool| if on { action("✓", false) } else { div() };
        let opts = ItemOpts {
            clickable: true,
            indent: true,
            ..Default::default()
        };
        let mut chose = None;
        let (r, c) = item(ui, n(6), "System default", None, opts, Some(tick(picked.is_none())));
        c.then(|| chose = Some(None));
        device.push(r);
        for (i, d) in st.devices.iter().enumerate() {
            let on = picked.as_deref() == Some(d.id.as_str());
            let (r, c) = item(ui, n(100 + i as u64), &d.name, None, opts, Some(tick(on)));
            c.then(|| chose = Some(Some(d.id.clone())));
            device.push(r);
        }
        if let Some(id) = chose {
            cx.settings.set_output_device(id.as_deref());
            cx.send(audio::Command::SetOutputDevice(id));
        }
    }

    // Volume
    let mut volume = vec![];
    let (r, on) = toggle_row(
        ui,
        n(10),
        "Same loudness for every song",
        Some("Quiet songs up, loud ones down."),
        s.same_loudness,
    );
    on.inspect(|v| edit(cx, true, |s| s.same_loudness = *v));
    volume.push(r);
    let (r, on) = toggle_row(
        ui,
        n(11),
        "Skip silence",
        Some("Jumps over long silences."),
        s.skip_silence,
    );
    on.inspect(|v| edit(cx, true, |s| s.skip_silence = *v));
    volume.push(r);
    if s.skip_silence {
        let (r, v, done) = slide_row(
            ui,
            n(12),
            "How quiet counts as silence",
            Some(&w[1]),
            format!("{} dB", signed(s.silence_db)),
            s.silence_db as f32,
            SilenceRules::MIN_DB as f32,
            SilenceRules::MAX_DB as f32,
            1.0,
        );
        slid(cx, (v, done), |s, v| s.silence_db = v);
        volume.push(indent(r));
        let (r, v, done) = slide_row(
            ui,
            n(13),
            "How much of the silence is cut",
            Some(&w[2]),
            format!("{}%", s.silence_cut),
            s.silence_cut as f32,
            SilenceRules::MIN_CUT_PERCENT as f32,
            100.0,
            1.0,
        );
        slid(cx, (v, done), |s, v| s.silence_cut = v);
        volume.push(indent(r));
        let (r, reset) = item(
            ui,
            n(14),
            "Reset",
            Some(&w[3]),
            ItemOpts {
                clickable: true,
                indent: true,
                ..Default::default()
            },
            Some(action("Reset", false)),
        );
        if reset {
            edit(cx, true, |s| {
                s.silence_db = SilenceRules::DEFAULT_DB;
                s.silence_cut = SilenceRules::DEFAULT_CUT_PERCENT;
            });
        }
        volume.push(r);
    }
    let (r, on) = toggle_row(
        ui,
        n(15),
        "Smart trim",
        Some("Skips talking at the start and end of music videos."),
        s.smart_trim,
    );
    on.inspect(|v| edit(cx, true, |s| s.smart_trim = *v));
    volume.push(r);

    // Between songs
    let mut between = vec![];
    let (r, pick) = seg_row(
        ui,
        n(20),
        "Crossfade",
        Some("The end of a song fades out and the next fades in."),
        &FADE_LABELS,
        Some(fade_index(s.fade_seconds)),
    );
    pick.inspect(|i| pick_fade(cx, *i));
    between.push(r);
    if s.fade_seconds > 0 {
        let styles: Vec<&str> = (0..4).map(|i| TransitionStyle::of(i).label()).collect();
        let at = (0..4).position(|i| TransitionStyle::of(i) == s.transition);
        let (r, pick) = seg_row(
            ui,
            n(21),
            "Transition style",
            Some("How one song runs into the next. Auto picks for each pair."),
            &styles,
            at,
        );
        pick.inspect(|i| edit(cx, true, |s| s.transition = TransitionStyle::of(*i as i32)));
        between.push(r);
    }

    // Headphones
    let mut phones = vec![];
    let (r, on) = toggle_row(
        ui,
        n(30),
        "Mono audio",
        Some("Left and right mixed into one. For one earbud or hearing in one ear."),
        s.mono,
    );
    on.inspect(|v| edit(cx, true, |s| s.mono = *v));
    phones.push(r);
    let (r, on) = toggle_row(
        ui,
        n(31),
        "Spatial audio",
        Some("For headphones: a little of each side reaches the other ear, like speakers."),
        s.spatial_on,
    );
    on.inspect(|v| edit(cx, true, |s| s.spatial_on = *v));
    phones.push(r);
    if s.spatial_on {
        let names: Vec<&str> = SpatialSetting::PRESETS.iter().map(|(n, _)| *n).collect();
        let (r, pick) = seg_row(ui, n(32), "Strength", None, &names, spatial_index(&s.spatial));
        pick.inspect(|i| edit(cx, true, |s| s.spatial = SpatialSetting::PRESETS[*i].1));
        phones.push(indent(r));
        let sp = s.spatial;
        let (r, v, done) = slide_row(
            ui,
            n(33),
            "Head shadow",
            Some("Where the far ear starts to lose treble"),
            shadow_text(sp.shadow_hz),
            sp.shadow_hz as f32,
            300.0,
            1500.0,
            50.0,
        );
        slid(cx, (v, done), |s, v| s.spatial.shadow_hz = v);
        phones.push(indent(r));
        let (r, v, done) = slide_row(
            ui,
            n(34),
            "Crossfeed",
            Some("How much reaches the other ear"),
            cross_text(sp.cross_db),
            sp.cross_db as f32,
            3.0,
            12.0,
            1.0,
        );
        slid(cx, (v, done), |s, v| s.spatial.cross_db = v);
        phones.push(indent(r));
        let (r, v, done) = slide_row(
            ui,
            n(35),
            "Amount",
            None,
            amount_text(sp.amount),
            sp.amount as f32,
            0.0,
            100.0,
            1.0,
        );
        slid(cx, (v, done), |s, v| s.spatial.amount = v);
        phones.push(indent(r));
    }
    let open = row()
        .gap(6.0)
        .align_center()
        .child(text("Open", TextStyle::albert(14.0, 400).color(th.ink(0.55)).lines(1)))
        .child(text("›", TextStyle::albert(18.0, 400).color(th.ink(0.45))));
    let (r, go) = item(ui, n(36), "Equalizer", Some(&w[4]), clickable, Some(open));
    if go {
        cx.nav.go(Route::Equalizer);
    }
    phones.push(r);

    // Window
    let mut window = vec![];
    let (r, on) = toggle_row(
        ui,
        n(40),
        "Keep playing in the tray",
        Some("Closing the window hides it and the music goes on. Use Quit below to stop."),
        cx.settings.keep_in_tray(),
    );
    if let Some(v) = on {
        cx.settings.set_keep_in_tray(v);
    }
    window.push(r);
    let (r, quit) = item(
        ui,
        n(41),
        "Quit Spotifry",
        Some("Stops the music and closes the app."),
        ItemOpts {
            danger: true,
            clickable: true,
            ..Default::default()
        },
        Some(div()),
    );
    if quit {
        cx.quit();
    }
    window.push(r);

    // a click on Lossless opens it from the next frame
    st.lossless_open |= lossless_open;

    col()
        .child(section(Some("Device"), device))
        .child(section(Some("Quality"), vec![r_quality, r_lossless, r_jio]))
        .child(section(Some("Volume"), volume))
        .child(section(Some("Between songs"), between))
        .child(section(Some("Headphones"), phones))
        .child(section(Some("Window"), window))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;

    fn add_on(name: &str, on: bool) -> model::AddOn {
        model::AddOn {
            key: name.into(),
            base: format!("https://{name}.example"),
            name: name.into(),
            version: String::new(),
            on,
            wifi_only: false,
        }
    }
    fn on(n: &str) -> model::AddOn {
        add_on(n, true)
    }
    fn off(n: &str) -> model::AddOn {
        add_on(n, false)
    }

    #[test]
    fn silence_notes() {
        assert_eq!(silence_note(-50), "−50 dB · real gaps");
        assert_eq!(silence_note(-60), "−60 dB · only true silence");
        assert_eq!(silence_note(-35), "−35 dB · soft singing may go too");
    }

    #[test]
    fn cut_and_reset_notes() {
        assert_eq!(cut_note(80), "80% · a new value is heard from the next song");
        assert_eq!(silence_reset_note(), "Back to −50 dB and 80%");
    }

    #[test]
    fn fades() {
        assert_eq!(FADE_LABELS, ["Off", "2 s", "5 s", "8 s", "12 s"]);
        assert_eq!(fade_index(5), 2);
        assert_eq!(fade_index(7), 0);
    }

    #[test]
    fn crossfade_writes_int() {
        testkit::with_fake_cx(|cx| {
            pick_fade(cx, 3);
            assert_eq!(cx.store.prefs.get("fade_seconds"), Some(store::PrefValue::Int(8)));
        });
    }

    #[test]
    fn spatial_preset() {
        assert_eq!(
            spatial_index(&SpatialSetting {
                shadow_hz: 700,
                cross_db: 6,
                amount: 100
            }),
            Some(1)
        );
        assert_eq!(
            spatial_index(&SpatialSetting {
                shadow_hz: 701,
                cross_db: 6,
                amount: 100
            }),
            None
        );
    }

    #[test]
    fn spatial_values() {
        assert_eq!(shadow_text(800), "800 Hz");
        assert_eq!(cross_text(7), "−7 dB");
        assert_eq!(amount_text(60), "60%");
    }

    #[test]
    fn lossless_lines() {
        assert_eq!(lossless_line(true, &[on("A")]), "On · Monochrome and 1 add-on");
        assert_eq!(lossless_line(false, &[on("A"), on("B")]), "On · 2 add-ons");
        assert_eq!(lossless_line(true, &[]), "On · Monochrome");
        assert_eq!(lossless_line(false, &[off("A")]), "Off");
    }

    #[test]
    fn device_lines() {
        let list = [OutputChoice {
            id: "alsa:hw1".into(),
            name: "USB DAC".into(),
        }];
        assert_eq!(device_line(None, &list, Some("Speakers")), "System default · Speakers");
        assert_eq!(device_line(Some("alsa:hw1"), &list, Some("Speakers")), "USB DAC");
        assert_eq!(device_line(Some("gone"), &list, Some("Speakers")), "Speakers");
        assert_eq!(device_line(Some("gone"), &[], None), "Picked device");
    }

    #[test]
    fn eq_lines() {
        assert_eq!(eq_line(true, Some("Normal")), "On · Normal");
        assert_eq!(eq_line(true, None), "On · Custom");
        assert_eq!(eq_line(false, Some("Rock")), "Off");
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
