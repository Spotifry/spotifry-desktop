//! What the sound goes through: the rows and the verdict of the Sound path panel.

use crate::autoeq::AUTOEQ_PREFIX;
use crate::output::SoundOutput;
use crate::quality::quality_label;
use crate::settings::SoundSet;
use crate::source::{LOCAL_PREFIX, origin_name};
use model::Trim;

#[derive(Debug, Clone, PartialEq)]
pub struct AudioFormat {
    pub rate: u32,
    /// "32-bit float", "16-bit", "24-bit"
    pub bits: String,
    pub channels: usize,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SoundReport {
    pub origin: Option<String>,
    pub codec: Option<String>,
    pub bitrate_bps: Option<f64>,
    pub decoded: Option<AudioFormat>,
    pub sent: Option<AudioFormat>,
    /// The sound system the output goes through ("PipeWire", "Core Audio", ...).
    pub host: Option<String>,
    /// The song was on a slow server and went on from YouTube.
    pub fell_back: bool,
}

/// What the listener turned on, as the panel needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct PathSettings {
    pub eq_on: bool,
    pub eq_name: Option<String>,
    pub leveling: bool,
    pub fade_seconds: u32,
    pub speed: f32,
    pub pitch: i32,
    pub trim: Option<Trim>,
    pub mono: bool,
    pub skip_silence: bool,
    pub spatial: bool,
    pub sound_set: Option<SoundSet>,
    /// Anything in the Tuning tab is changed.
    pub tuning: bool,
}

impl Default for PathSettings {
    fn default() -> Self {
        Self {
            eq_on: false,
            eq_name: None,
            leveling: false,
            fade_seconds: 0,
            speed: 1.0,
            pitch: 0,
            trim: None,
            mono: false,
            skip_silence: false,
            spatial: false,
            sound_set: None,
            tuning: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathIcon {
    Source,
    File,
    Decoder,
    SoundSet,
    Equalizer,
    Volume,
    Mono,
    Silence,
    Spatial,
    Server,
    Speakers,
    Headphones,
    Receives,
}

/// `note` is what the (i) opens; `hot`: this row changes the sound.
#[derive(Debug, Clone, PartialEq)]
pub struct PathRow {
    pub icon: PathIcon,
    pub title: String,
    pub detail: String,
    pub hot: bool,
    pub note: Option<String>,
}

/// `lit`: something in it changes the sound. `idle`: steps that are there but left alone, shown small.
#[derive(Debug, Clone, PartialEq)]
pub struct PathGroup {
    pub name: String,
    pub lit: bool,
    pub rows: Vec<PathRow>,
    pub idle: Vec<String>,
}

const DASH: &str = "—";

fn row(icon: PathIcon, title: impl Into<String>, detail: impl Into<String>, hot: bool, note: Option<&str>) -> PathRow {
    PathRow {
        icon,
        title: title.into(),
        detail: detail.into(),
        hot,
        note: note.map(Into::into),
    }
}

/// Where a song's sound comes from: a file on this computer, a saved copy, else the service `stream_origin` names.
pub fn origin_of(id: &str, local: bool, stream_origin: Option<&str>) -> Option<String> {
    if id.starts_with(LOCAL_PREFIX) {
        Some("local".into())
    } else if local {
        Some("saved".into())
    } else {
        stream_origin.map(Into::into)
    }
}

/// The server's own way of writing a format, "s32le 2ch 48000Hz", as its rate and bits.
pub fn server_format(spec: Option<&str>) -> Option<(u32, String)> {
    let parts: Vec<&str> = spec?.split(' ').collect();
    let rate = parts.iter().find_map(|p| p.strip_suffix("Hz")?.parse::<u32>().ok())?;
    let f = parts[0].to_lowercase();
    let bits = [
        ("float32", "32-bit float"),
        ("s16", "16-bit"),
        ("s24", "24-bit"),
        ("s32", "32-bit"),
        ("u8", "8-bit"),
    ]
    .into_iter()
    .find(|(p, _)| f.starts_with(p))?
    .1;
    Some((rate, bits.into()))
}

/// 48000 becomes "48 kHz", 44100 "44.1 kHz".
pub fn khz(hz: u32) -> String {
    if hz.is_multiple_of(1000) {
        format!("{} kHz", hz / 1000)
    } else {
        let s = format!("{:.1}", hz as f64 / 1000.0);
        format!("{} kHz", s.trim_end_matches('0').trim_end_matches('.'))
    }
}

fn clock(ms: u32) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

fn codec_name(codec: Option<&str>) -> String {
    match codec.map(str::to_lowercase).as_deref() {
        None => DASH.into(),
        Some("opus") => "Opus".into(),
        Some("aac") => "AAC".into(),
        Some("flac") => "FLAC".into(),
        Some("alac") => "ALAC".into(),
        Some("mp3") => "MP3".into(),
        Some("vorbis") => "Vorbis".into(),
        Some(_) => codec.unwrap_or_default().to_uppercase(),
    }
}

fn trim_text(t: Option<&Trim>) -> Option<String> {
    let t = t.filter(|t| t.start_ms > 0 || t.end_ms.is_some())?;
    let parts: Vec<String> = [
        (t.start_ms > 0).then(|| format!("Starts at {}", clock(t.start_ms))),
        t.end_ms.map(|e| format!("ends at {}", clock(e))),
    ]
    .into_iter()
    .flatten()
    .collect();
    Some(parts.join(" · "))
}

fn speed_text(speed: f32, pitch: i32) -> String {
    let mut n = format!("{speed:.2}").trim_end_matches('0').to_string();
    if n.ends_with('.') {
        n.push('0');
    }
    let s = format!("{n}×");
    if pitch == 0 {
        return s;
    }
    let sign = if pitch > 0 { "+" } else { "−" };
    let steps = if pitch.abs() == 1 { "step" } else { "steps" };
    format!("{s} · {sign}{} {steps}", pitch.abs())
}

/// True when the sound server runs at another rate than what is sent, so it resamples. None when either isn't known.
fn rate_changed(m: &SoundReport, out: Option<&SoundOutput>) -> Option<bool> {
    let sent = m.sent.as_ref()?.rate;
    let runs = server_format(out?.spec.as_deref())?.0;
    Some(sent != runs)
}

/// The integer depth of "24-bit" for the quality label; a float format has none to tell.
fn int_bits(bits: &str) -> Option<u32> {
    if bits.contains("float") {
        None
    } else {
        bits.split('-').next()?.parse().ok()
    }
}

/// The rows of the Sound path panel: only what the player and the sound server really report.
pub fn sound_path_groups(
    m: &SoundReport,
    s: &PathSettings,
    out: Option<&SoundOutput>,
    coming: Option<&str>,
    add_on_label: &dyn Fn(&str) -> Option<String>,
) -> Vec<PathGroup> {
    let d = m.decoded.as_ref();
    let source_name = |o: Option<&str>| origin_name(o, "A file on this computer", "Saved", add_on_label);
    let lossless = matches!(
        m.codec.as_deref().map(str::to_lowercase).as_deref(),
        Some("flac" | "alac")
    );
    let file = [
        d.map(|d| khz(d.rate)),
        d.and_then(|d| match d.channels {
            0 => None,
            1 => Some("Mono".into()),
            2 => Some("Stereo".into()),
            n => Some(format!("{n} channels")),
        }),
        if lossless {
            quality_label(
                m.codec.as_deref(),
                None,
                d.map(|d| d.rate),
                d.and_then(|d| int_bits(&d.bits)),
            )
        } else {
            m.bitrate_bps
                .filter(|b| *b > 0.0)
                .map(|b| format!("{} kbps", ((b + 500.0) / 1000.0) as u32))
        },
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");

    let mut input = vec![row(
        PathIcon::Source,
        "Source",
        source_name(m.origin.as_deref())
            + if m.fell_back {
                "\nThe better copy was too slow, so it went on from here"
            } else {
                ""
            },
        false,
        Some(
            "Where the song comes from: YouTube, Monochrome, one of your add-ons, JioSaavn, or a file on this computer.",
        ),
    )];
    if let Some(c) = coming {
        input.push(row(
            PathIcon::Source,
            "Next play",
            format!("{} copy, downloading in the background", source_name(Some(c))),
            false,
            Some("A better copy than this one is fetched while you listen. The next time the song plays, it comes from that copy, with no waiting."),
        ));
    }
    input.push(row(
        PathIcon::File,
        codec_name(m.codec.as_deref()),
        if m.codec.is_none() {
            "Nothing playing yet".to_string()
        } else if file.is_empty() {
            DASH.into()
        } else {
            file
        },
        false,
        Some("The file as it arrives, before anything touches it."),
    ));
    input.push(row(
        PathIcon::Decoder,
        "Decoder",
        format!(
            "Built into Spotifry{}",
            d.map(|d| format!("\nGives out {}", d.bits)).unwrap_or_default()
        ),
        false,
        Some("The part of the player that turns the file into raw sound."),
    ));

    let trim = trim_text(s.trim.as_ref());
    let mut changing = Vec::new();
    if let Some(set) = s.sound_set {
        changing.push(row(
            PathIcon::SoundSet,
            "Sound set",
            if set == SoundSet::Speaker { "Speakers" } else { "Headphones" },
            false,
            Some("Headphones and speakers each keep their own equalizer. Spotifry switches by itself when you change the output."),
        ));
    }
    let eq_detail = if !s.eq_on {
        "Off".to_string()
    } else {
        s.eq_name
            .as_deref()
            .map(|n| n.strip_prefix(AUTOEQ_PREFIX).unwrap_or(n).to_string())
            .unwrap_or_else(|| "Your own mix".into())
    };
    changing.push(row(PathIcon::Equalizer, "Equalizer", eq_detail, s.eq_on, None));
    changing.push(row(
        PathIcon::Volume,
        "Same volume for every song",
        if s.leveling { "On" } else { "Off" },
        s.leveling,
        Some("Quiet songs are raised and loud ones lowered so you never reach for the volume."),
    ));
    if s.fade_seconds > 0 {
        changing.push(row(
            PathIcon::Volume,
            "Fade between songs",
            format!("{} s", s.fade_seconds),
            true,
            None,
        ));
    }
    if s.speed != 1.0 || s.pitch != 0 {
        changing.push(row(
            PathIcon::Equalizer,
            "Speed and pitch",
            speed_text(s.speed, s.pitch),
            true,
            None,
        ));
    }
    if let Some(t) = &trim {
        changing.push(row(
            PathIcon::Decoder,
            "Start and end of the song",
            t.clone(),
            true,
            None,
        ));
    }
    if s.mono {
        changing.push(row(PathIcon::Mono, "Mono", "On", true, None));
    }
    if s.skip_silence {
        changing.push(row(PathIcon::Silence, "Skip silence", "On", true, None));
    }
    if s.spatial {
        changing.push(row(PathIcon::Spatial, "Spatial sound", "On", true, None));
    }
    if s.tuning {
        changing.push(row(
            PathIcon::Equalizer,
            "Sound tuning",
            "On",
            true,
            Some("Balance, width, gain, filters or night mode from the Equalizer & tuning page."),
        ));
    }
    // steps left alone are listed small, so the ones that change the sound stand out
    let idle = [
        (s.fade_seconds == 0).then_some("Fade · Off"),
        (s.speed == 1.0 && s.pitch == 0).then_some("Speed · 1.0×"),
        trim.is_none().then_some("Whole song"),
    ]
    .into_iter()
    .flatten()
    .map(String::from)
    .collect();
    let spotifry = PathGroup {
        name: "Spotifry".into(),
        lit: changing.iter().any(|r| r.hot),
        rows: changing,
        idle,
    };

    let changed = rate_changed(m, out);
    let runs = out.and_then(|o| server_format(o.spec.as_deref()));
    let sent = m
        .sent
        .as_ref()
        .map(|f| format!("{} · {}", khz(f.rate), f.bits))
        .unwrap_or_else(|| DASH.into());
    let runs_text = runs
        .as_ref()
        .map(|(r, b)| format!("{} · {b}", khz(*r)))
        .unwrap_or_else(|| DASH.into());
    let tail = match changed {
        Some(true) => "\nRate changed by the computer",
        Some(false) => "\nNo change",
        None => "",
    };
    let server_title = m
        .host
        .clone()
        .or_else(|| out.and_then(|o| o.server.clone()))
        .unwrap_or_else(|| "Sound server".into());
    let server = PathGroup {
        name: "Sound server".into(),
        lit: changed == Some(true),
        rows: vec![row(
            PathIcon::Server,
            server_title,
            format!("{sent} → {runs_text}{tail}"),
            changed == Some(true),
            Some(
                "Every app's sound is mixed here before it reaches your speakers. It only changes the sound when the rates differ; if it does, the computer did it, not Spotifry.",
            ),
        )],
        idle: vec![],
    };

    let output_rows = match out {
        None => vec![row(
            PathIcon::Speakers,
            "Output",
            "Can't tell on this computer",
            false,
            None,
        )],
        Some(o) => vec![
            row(
                if o.headphones {
                    PathIcon::Headphones
                } else {
                    PathIcon::Speakers
                },
                o.name.clone(),
                format!(
                    "{}{}",
                    if o.headphones { "Headphones" } else { "Speakers" },
                    if o.bluetooth { " · Bluetooth" } else { "" }
                ),
                false,
                None,
            ),
            row(
                PathIcon::Receives,
                "Receives",
                runs.map(|(r, b)| format!("{b} · {}", khz(r)))
                    .unwrap_or_else(|| DASH.into()),
                false,
                Some("What the speakers or headphones are given. It can differ from what plays."),
            ),
        ],
    };
    let group = |name: &str, rows| PathGroup {
        name: name.into(),
        lit: false,
        rows,
        idle: vec![],
    };
    vec![group("Input", input), spotifry, server, group("Output", output_rows)]
}

/// The first thing that keeps the sound from arriving exactly as decoded, or None when nothing in Spotifry or the server changes it.
pub fn sound_path_reason(m: &SoundReport, s: &PathSettings, out: Option<&SoundOutput>) -> Option<&'static str> {
    Some(if out.is_some_and(|o| o.bluetooth) {
        "Bluetooth sends compressed sound"
    } else if s.eq_on {
        "the equalizer is on"
    } else if s.leveling {
        "same volume for every song is on"
    } else if s.fade_seconds > 0 {
        "fade between songs is on"
    } else if s.speed != 1.0 || s.pitch != 0 {
        "speed or pitch is changed"
    } else if s.mono {
        "mono is on"
    } else if s.skip_silence {
        "skip silence is on"
    } else if s.spatial {
        "spatial sound is on"
    } else if s.tuning {
        "sound tuning is on"
    } else if rate_changed(m, out) == Some(true) {
        "the sound server changes the sample rate"
    } else {
        return None;
    })
}

/// One line on top: whether the sound reaches the output as decoded. Through a mixing server it is never certain.
pub fn sound_path_verdict(m: &SoundReport, s: &PathSettings, out: Option<&SoundOutput>) -> String {
    match sound_path_reason(m, s, out) {
        Some(r) => format!("No, {r}"),
        None => "Not guaranteed, the sound goes through the sound server's mixer".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(rate: u32, bits: &str, channels: usize) -> AudioFormat {
        AudioFormat {
            rate,
            bits: bits.into(),
            channels,
        }
    }

    fn opus() -> SoundReport {
        SoundReport {
            origin: Some("youtube".into()),
            codec: Some("opus".into()),
            bitrate_bps: Some(160_000.0),
            decoded: Some(fmt(48_000, "32-bit float", 2)),
            sent: Some(fmt(48_000, "32-bit float", 2)),
            host: Some("PipeWire".into()),
            fell_back: false,
        }
    }

    fn speakers() -> SoundOutput {
        SoundOutput {
            headphones: false,
            name: "Built-in Audio Speaker".into(),
            bluetooth: false,
            spec: Some("s32le 2ch 48000Hz".into()),
            server: Some("PipeWire".into()),
        }
    }

    #[test]
    fn formats_read_in_plain_words() {
        assert_eq!(
            server_format(Some("s32le 2ch 48000Hz")),
            Some((48_000, "32-bit".into()))
        );
        assert_eq!(
            server_format(Some("float32le 2ch 44100Hz")),
            Some((44_100, "32-bit float".into()))
        );
        assert_eq!(server_format(None), None);
        assert_eq!(server_format(Some("garbage")), None);
        assert_eq!(khz(44_100), "44.1 kHz");
        assert_eq!(khz(48_000), "48 kHz");
    }

    #[test]
    fn where_the_song_comes_from() {
        assert_eq!(origin_of("local:/m/a.flac", true, None).as_deref(), Some("local"));
        assert_eq!(origin_of("yt1", true, Some("youtube")).as_deref(), Some("saved"));
        assert_eq!(origin_of("yt1", false, Some("saavn")).as_deref(), Some("saavn"));
    }

    #[test]
    fn the_verdict_names_the_first_thing_in_the_way() {
        let (opus, speakers) = (opus(), speakers());
        let plain = sound_path_verdict(&opus, &PathSettings::default(), Some(&speakers));
        assert_eq!(plain, "Not guaranteed, the sound goes through the sound server's mixer");
        let eq = PathSettings {
            eq_on: true,
            leveling: true,
            ..Default::default()
        };
        assert_eq!(
            sound_path_verdict(&opus, &eq, Some(&speakers)),
            "No, the equalizer is on"
        );
        let eq = PathSettings {
            eq_on: true,
            ..Default::default()
        };
        let bt = SoundOutput {
            bluetooth: true,
            ..speakers.clone()
        };
        assert_eq!(
            sound_path_verdict(&opus, &eq, Some(&bt)),
            "No, Bluetooth sends compressed sound"
        );
        let other_rate = SoundOutput {
            spec: Some("s32le 2ch 44100Hz".into()),
            ..speakers.clone()
        };
        assert_eq!(
            sound_path_verdict(&opus, &PathSettings::default(), Some(&other_rate)),
            "No, the sound server changes the sample rate"
        );
        // trimming only cuts the ends
        let trimmed = PathSettings {
            trim: Some(Trim {
                start_ms: 5_000,
                end_ms: None,
            }),
            ..Default::default()
        };
        assert_eq!(sound_path_verdict(&opus, &trimmed, Some(&speakers)), plain);
        let tuned = PathSettings {
            tuning: true,
            ..Default::default()
        };
        assert_eq!(
            sound_path_verdict(&opus, &tuned, Some(&speakers)),
            "No, sound tuning is on"
        );
        assert_eq!(
            sound_path_groups(&opus, &tuned, Some(&speakers), None, &|_| None)[1]
                .rows
                .last()
                .unwrap()
                .title,
            "Sound tuning"
        );
    }

    #[test]
    fn the_rows_show_only_what_is_known_and_on() {
        let (opus, speakers) = (opus(), speakers());
        let s = PathSettings {
            eq_on: true,
            eq_name: Some("Bass boost".into()),
            sound_set: Some(SoundSet::Speaker),
            ..Default::default()
        };
        let g = sound_path_groups(&opus, &s, Some(&speakers), None, &|_| None);
        assert_eq!(
            g.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(),
            ["Input", "Spotifry", "Sound server", "Output"]
        );
        assert_eq!(g[0].rows[1].detail, "48 kHz · Stereo · 160 kbps");
        assert_eq!(g[0].rows[2].title, "Decoder");
        assert_eq!(g[0].rows[2].detail, "Built into Spotifry\nGives out 32-bit float");
        assert_eq!(
            g[1].rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(),
            ["Sound set", "Equalizer", "Same volume for every song"]
        );
        assert!(g[1].lit);
        assert_eq!(g[1].rows[1].detail, "Bass boost");
        assert_eq!(g[1].idle, ["Fade · Off", "Speed · 1.0×", "Whole song"]);
        assert_eq!(g[2].rows[0].title, "PipeWire");
        assert_eq!(
            g[2].rows[0].detail,
            "48 kHz · 32-bit float → 48 kHz · 32-bit\nNo change"
        );
        assert!(!g[2].lit);
        assert_eq!(g[3].rows[1].detail, "32-bit · 48 kHz");
        let none = sound_path_groups(&opus, &PathSettings::default(), None, None, &|_| None);
        assert_eq!(none[3].rows[0].detail, "Can't tell on this computer");
        assert_eq!(none[2].rows[0].detail, "48 kHz · 32-bit float → —");
    }

    #[test]
    fn extra_rows_use_the_plain_wording() {
        let s = PathSettings {
            fade_seconds: 3,
            speed: 1.25,
            pitch: -1,
            trim: Some(Trim {
                start_ms: 5_000,
                end_ms: Some(185_000),
            }),
            ..Default::default()
        };
        let g = sound_path_groups(&opus(), &s, None, Some("monochrome"), &|_| None);
        assert_eq!(g[0].rows[1].detail, "Monochrome copy, downloading in the background");
        let r: Vec<_> = g[1]
            .rows
            .iter()
            .map(|r| (r.title.as_str(), r.detail.as_str()))
            .collect();
        assert!(r.contains(&("Fade between songs", "3 s")));
        assert!(r.contains(&("Speed and pitch", "1.25× · −1 step")));
        assert!(r.contains(&("Start and end of the song", "Starts at 0:05 · ends at 3:05")));
        assert_eq!(speed_text(1.0, 2), "1.0× · +2 steps");
        let fell = SoundReport {
            fell_back: true,
            ..opus()
        };
        let g = sound_path_groups(&fell, &PathSettings::default(), None, None, &|_| None);
        assert!(
            g[0].rows[0]
                .detail
                .ends_with("\nThe better copy was too slow, so it went on from here")
        );
    }
}
