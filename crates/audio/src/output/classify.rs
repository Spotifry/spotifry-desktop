//! Which kind of output the sound goes to (headphones or speakers), and following it as it changes.

use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::Duration;
use tokio::sync::{mpsc, watch};

/// Where the sound goes now. `spec` is the format the output runs at as the sound server writes it ("s32le 2ch 48000Hz").
#[derive(Clone, Debug, PartialEq)]
pub struct SoundOutput {
    pub headphones: bool,
    pub name: String,
    pub bluetooth: bool,
    pub spec: Option<String>,
    pub server: Option<String>,
}

const HEADPHONE_WORDS: [&str; 7] = [
    "headphone",
    "headset",
    "hands-free",
    "handsfree",
    "earbud",
    "airpods",
    "buds",
];
const BLUETOOTH_WORDS: [&str; 3] = ["bluetooth", "airpods", "hands-free"];
const NOT_HEADPHONES: [&str; 3] = ["speaker", "hifi", "car"];
/// The sound server's own notices that the default or a sink changed.
const CHANGE_LINES: [&str; 3] = ["on sink #", "on server", "on card"];
/// A volume drag sends a burst of changes; they are read once it settles.
const SETTLE: Duration = Duration::from_millis(300);
const NAME_CHECK: Duration = Duration::from_millis(400);

fn says(words: &[&str], text: &str) -> bool {
    let t = text.to_lowercase();
    words.iter().any(|w| t.contains(w))
}

/// Reads `pactl --format=json list sinks` for the sink called `default`. Headphones when its active port, form factor or icon
/// says so (a laptop's jack shows as a port of type Headphones), or when it is Bluetooth and not a speaker. None when that sink
/// isn't in the list.
pub fn sound_output_of(sinks_json: &str, default: &str) -> Option<SoundOutput> {
    let sinks: Vec<Value> = serde_json::from_str(sinks_json).ok()?;
    let sink = sinks.iter().find(|s| s["name"].as_str() == Some(default))?;
    let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_string);
    let props = &sink["properties"];
    let active = sink["active_port"].as_str().unwrap_or("");
    let port = sink["ports"]
        .as_array()
        .and_then(|ps| ps.iter().find(|p| p["name"].as_str() == Some(active)));
    let form = props["device.form_factor"].as_str().unwrap_or("").to_lowercase();
    let name = text(&props["device.description"])
        .or_else(|| text(&sink["description"]))
        .unwrap_or_default();
    let bluetooth = props["device.api"].as_str() == Some("bluez5")
        || default.starts_with("bluez_")
        || says(&BLUETOOTH_WORDS, &name);
    let port_says = |k: &str| {
        port.and_then(|p| p[k].as_str())
            .is_some_and(|t| says(&HEADPHONE_WORDS, t))
    };
    let headphones = port_says("type")
        || says(&HEADPHONE_WORDS, active)
        || port_says("description")
        || says(&HEADPHONE_WORDS, &form)
        || props["device.icon_name"]
            .as_str()
            .is_some_and(|t| says(&HEADPHONE_WORDS, t))
        || (bluetooth && !NOT_HEADPHONES.contains(&form.as_str()));
    Some(SoundOutput {
        headphones,
        name,
        bluetooth,
        spec: text(&sink["sample_specification"]),
        server: text(&sink["driver"]),
    })
}

/// The device name alone, where the system gives nothing more.
// shortcut: name words on Windows and macOS; upgrade to the endpoint form factor (Windows) and transport type (macOS) if a device is misread.
pub fn classify_by_name(name: &str) -> SoundOutput {
    let bluetooth = says(&BLUETOOTH_WORDS, name);
    SoundOutput {
        headphones: says(&HEADPHONE_WORDS, name) || (bluetooth && !says(&["speaker"], name)),
        name: name.to_string(),
        bluetooth,
        spec: None,
        server: None,
    }
}

/// A command's output when it ran and succeeded; None when it isn't installed or failed.
fn run(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).stderr(Stdio::null()).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn has_pactl() -> bool {
    cfg!(target_os = "linux") && run("pactl", &["--version"]).is_some()
}

fn read_pactl() -> Option<SoundOutput> {
    let default = run("pactl", &["get-default-sink"])?;
    let sinks = run("pactl", &["--format=json", "list", "sinks"])?;
    sound_output_of(&sinks, default.trim())
}

fn read_default_name() -> Option<SoundOutput> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let device = super::device::host().default_output_device()?;
    let name = device.description().ok()?.name().to_string();
    Some(classify_by_name(&name))
}

/// The sound system's name for the Sound path report.
pub fn server_host_name() -> Option<String> {
    let name = if cfg!(target_os = "linux") {
        match run("pactl", &["info"]) {
            Some(info)
                if info
                    .lines()
                    .any(|l| l.starts_with("Server Name") && l.contains("PipeWire")) =>
            {
                "PipeWire"
            }
            Some(_) => "PulseAudio",
            None if has_pactl() => "PulseAudio",
            None => "ALSA",
        }
    } else if cfg!(target_os = "windows") {
        "Windows audio"
    } else if cfg!(target_os = "macos") {
        "Core Audio"
    } else {
        return None;
    };
    Some(name.to_string())
}

/// Follows the system's default output. Stays None until it can be read; a read that fails keeps the last answer.
pub struct OutputWatch;

impl OutputWatch {
    pub fn spawn(rt: &tokio::runtime::Handle) -> watch::Receiver<Option<SoundOutput>> {
        let (tx, rx) = watch::channel(None);
        let publish = move |o: Option<SoundOutput>| {
            if let Some(o) = o {
                tx.send_if_modified(|v| {
                    let new = v.as_ref() != Some(&o);
                    if new {
                        *v = Some(o);
                    }
                    new
                });
            }
            !tx.is_closed()
        };
        if has_pactl() {
            let (changed, mut changes) = mpsc::channel::<()>(1);
            std::thread::spawn(move || subscribe(changed));
            rt.spawn(async move {
                loop {
                    let read = tokio::task::spawn_blocking(read_pactl).await.ok().flatten();
                    if !publish(read) || changes.recv().await.is_none() {
                        return;
                    }
                    tokio::time::sleep(SETTLE).await;
                    while changes.try_recv().is_ok() {}
                }
            });
        } else {
            rt.spawn(async move {
                loop {
                    let read = tokio::task::spawn_blocking(read_default_name).await.ok().flatten();
                    if !publish(read) {
                        return;
                    }
                    tokio::time::sleep(NAME_CHECK).await;
                }
            });
        }
        rx
    }
}

// shortcut: one `pactl subscribe` for the app's life; if it dies the output stays as last read until the next start.
fn subscribe(changed: mpsc::Sender<()>) {
    let mut cmd = Command::new("pactl");
    cmd.arg("subscribe").stdout(Stdio::piped()).stderr(Stdio::null());
    // it goes with the app: one left behind per run holds a sound server connection until the server refuses all apps
    #[cfg(target_os = "linux")]
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    let Ok(mut child) = cmd.spawn() else {
        return;
    };
    if let Some(out) = child.stdout.take() {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if CHANGE_LINES.iter().any(|w| line.contains(w)) && changed.try_send(()).is_err() && changed.is_closed() {
                break;
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sink(name: &str, port: Option<&str>, kind: Option<&str>, props: &str) -> String {
        let active = port.map_or("null".to_string(), |p| format!("\"{p}\""));
        let ports = port.map_or(String::new(), |p| {
            format!(
                r#"{{"name":"{p}","description":"{p}","type":"{}"}}"#,
                kind.unwrap_or("")
            )
        });
        format!(
            r#"{{"name":"{name}","description":"D {name}","active_port":{active},"ports":[{ports}],"properties":{{{props}}}}}"#
        )
    }
    fn out(sinks: &[String], default: &str) -> Option<SoundOutput> {
        sound_output_of(&format!("[{}]", sinks.join(",")), default)
    }
    fn so(headphones: bool, name: &str, bluetooth: bool) -> SoundOutput {
        SoundOutput {
            headphones,
            name: name.into(),
            bluetooth,
            spec: None,
            server: None,
        }
    }

    #[test]
    fn a_laptop_speaker_is_speakers() {
        let s = sink(
            "alsa.Speaker",
            Some("[Out] Speaker"),
            Some("Speaker"),
            r#""device.icon_name":"audio-speakers","device.description":"Built-in Audio""#,
        );
        assert_eq!(out(&[s], "alsa.Speaker"), Some(so(false, "Built-in Audio", false)));
    }

    #[test]
    fn the_headphone_jack_is_headphones_whether_by_port_type_or_port_name() {
        let h = |name: &str, port: &str, kind: &str| {
            out(&[sink(name, Some(port), Some(kind), "")], name).map(|o| o.headphones)
        };
        assert_eq!(h("alsa.Headphones", "[Out] Headphones", "Headphones"), Some(true));
        assert_eq!(h("alsa.analog", "analog-output-headphones", "Unknown"), Some(true));
        assert_eq!(h("alsa.analog", "analog-output-speaker", "Unknown"), Some(false));
    }

    #[test]
    fn bluetooth_is_headphones_unless_it_is_a_speaker() {
        let buds = out(
            &[sink(
                "bluez_output.AA",
                None,
                None,
                r#""device.api":"bluez5","device.form_factor":"headset""#,
            )],
            "bluez_output.AA",
        )
        .unwrap();
        assert!(buds.headphones && buds.bluetooth);
        let speaker = out(
            &[sink(
                "bluez_output.BB",
                None,
                None,
                r#""device.api":"bluez5","device.form_factor":"speaker""#,
            )],
            "bluez_output.BB",
        )
        .unwrap();
        assert!(!speaker.headphones);
    }

    #[test]
    fn only_the_default_sink_counts_and_a_missing_one_is_unknown() {
        let a = sink("alsa.Speaker", Some("[Out] Speaker"), Some("Speaker"), "");
        let b = sink("usb.Headset", None, None, r#""device.form_factor":"headset""#);
        assert_eq!(out(&[a.clone(), b], "usb.Headset").map(|o| o.headphones), Some(true));
        assert_eq!(out(&[a], "gone"), None);
        assert_eq!(sound_output_of("not json", "x"), None);
    }

    #[test]
    fn spec_and_server_come_from_the_sink() {
        let s = r#"[{"name":"x","description":"X","sample_specification":"s32le 2ch 48000Hz","driver":"PipeWire","properties":{}}]"#;
        let o = sound_output_of(s, "x").unwrap();
        assert_eq!(
            (o.name.as_str(), o.spec.as_deref(), o.server.as_deref()),
            ("X", Some("s32le 2ch 48000Hz"), Some("PipeWire"))
        );
    }

    #[test]
    fn names_tell_headphones_on_windows_and_mac() {
        assert!(classify_by_name("Headphones (WH-1000XM4 Stereo)").headphones);
        assert!(classify_by_name("External Headphones").headphones);
        assert!(classify_by_name("AirPods Pro").headphones && classify_by_name("AirPods Pro").bluetooth);
        assert!(!classify_by_name("Speakers (Realtek(R) Audio)").headphones);
    }
}
