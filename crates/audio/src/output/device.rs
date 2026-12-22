// Adapted from Mochy Desktop (GPL-3.0), native/src/audio/output.rs; see licenses/Mochy-Desktop-NOTICE.txt
//! The sound devices: listing them, and opening one at its own rate with the output stage feeding it.

use super::stage::{OutputStage, StageShared};
use crate::AudioError;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};

/// Stereo frames rendered per piece when the device doesn't take stereo, so the callback never allocates.
const SCRATCH_FRAMES: usize = 4096;

/// A device someone can pick: its id as text so it keeps in the settings, and its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputChoice {
    pub id: String,
    pub name: String,
}

/// An open sound output; the sound stops when it's dropped.
pub struct Output {
    stream: cpal::Stream,
    resting: bool,
    rate: u32,
    device_id: Option<String>,
    device_name: Option<String>,
    host_name: String,
}

/// One sound system for the whole run: with a sound server each new one is a new connection to it, and the default
/// device is checked every second.
pub(crate) fn host() -> Arc<cpal::Host> {
    let mut kept = HOST.lock().unwrap_or_else(PoisonError::into_inner);
    kept.get_or_insert_with(|| Arc::new(cpal::default_host())).clone()
}

static HOST: Mutex<Option<Arc<cpal::Host>>> = Mutex::new(None);

/// A connection to a sound server dies for good, e.g. across a sleep: the next `host()` makes a new one.
fn forget_host() {
    *HOST.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

/// A sound server left to itself holds about 2 s of sound, so pause and play lag that long: ask it for 25 ms pieces
/// (twice that queued). The other systems already keep theirs short.
fn short_buffer(host: &cpal::Host, mut c: cpal::StreamConfig) -> cpal::StreamConfig {
    if host.id().name() == "PulseAudio" {
        c.buffer_size = cpal::BufferSize::Fixed(c.sample_rate / 40);
    }
    c
}

impl Output {
    /// The picked device when it's plugged in, otherwise the system's default, at the device's own rate so the system never
    /// switches the hardware's rate under other apps. `make` builds the stage for that rate.
    pub fn open(preferred: Option<&str>, make: impl FnOnce(u32) -> OutputStage) -> Result<Output, AudioError> {
        Output::open_on_host(&host(), preferred, make).inspect_err(|_| forget_host())
    }

    fn open_on_host(
        host: &cpal::Host,
        preferred: Option<&str>,
        make: impl FnOnce(u32) -> OutputStage,
    ) -> Result<Output, AudioError> {
        let picked = preferred
            .and_then(|p| p.parse::<cpal::DeviceId>().ok())
            .and_then(|id| host.device_by_id(&id));
        let device = picked
            .or_else(|| host.default_output_device())
            .ok_or(AudioError::NoOutput)?;
        let config = device
            .default_output_config()
            .map_err(|e| refused(&device, "config", e))?;
        let rate = config.sample_rate();
        // the stage is held so a refused device hands it back for the retry; only the callback locks it after that
        let stage = Arc::new(Mutex::new(make(rate)));
        let first = match open_on(host, &device, short_buffer(host, config.config()), &stage) {
            Ok(o) => return Ok(o),
            Err(e) => e,
        };
        // Windows' follow-the-default device can refuse while a Bluetooth output is still settling, and the same endpoint
        // opened directly often works
        let direct = default_device_id()
            .and_then(|id| id.parse::<cpal::DeviceId>().ok())
            .and_then(|id| host.device_by_id(&id));
        let Some(direct) = direct else { return Err(first) };
        match direct.default_output_config() {
            Ok(c) if c.sample_rate() == rate => {
                open_on(host, &direct, short_buffer(host, c.config()), &stage).map_err(|_| first)
            }
            _ => Err(first),
        }
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Pauses the stream while nothing plays, so the system (and its "playing sound" marks) sees the app as quiet; false
    /// starts it again. Errors are ignored: a stream that won't start is noticed as a silent device and reopened.
    pub fn set_resting(&mut self, rest: bool) {
        if rest != self.resting {
            self.resting = rest;
            let _ = if rest { self.stream.pause() } else { self.stream.play() };
        }
    }

    pub fn resting(&self) -> bool {
        self.resting
    }

    pub fn device_id(&self) -> Option<&str> {
        self.device_id.as_deref()
    }

    pub fn device_name(&self) -> Option<&str> {
        self.device_name.as_deref()
    }

    pub fn host_name(&self) -> &str {
        &self.host_name
    }
}

/// What went wrong goes to the log with the device's name; the message people see stays plain.
fn refused(device: &cpal::Device, step: &str, error: impl std::fmt::Display) -> AudioError {
    let name = device
        .description()
        .map(|d| d.name().to_string())
        .unwrap_or_else(|_| "?".into());
    eprintln!("sound output {name}: {step} failed: {error}");
    AudioError::OutputFailed
}

fn open_on(
    host: &cpal::Host,
    device: &cpal::Device,
    config: cpal::StreamConfig,
    stage: &Arc<Mutex<OutputStage>>,
) -> Result<Output, AudioError> {
    let channels = (config.channels as usize).max(1);
    let shared: Arc<StageShared> = stage.lock().unwrap_or_else(|e| e.into_inner()).shared().clone();
    let held = Arc::clone(stage);
    let mut scratch = vec![0f32; SCRATCH_FRAMES * 2];
    let callback = move |out: &mut [f32], _: &cpal::OutputCallbackInfo| {
        let Ok(mut stage) = held.try_lock() else {
            out.fill(0.0);
            return;
        };
        if channels == 2 {
            stage.render(out);
            return;
        }
        // a mono device gets the middle of the two, more than two channels get left, right and silence
        for piece in out.chunks_mut(SCRATCH_FRAMES * channels) {
            let frames = piece.len() / channels;
            let stereo = &mut scratch[..frames * 2];
            stage.render(stereo);
            for (frame, lr) in piece.chunks_exact_mut(channels).zip(stereo.as_chunks::<2>().0.iter()) {
                if channels == 1 {
                    frame[0] = 0.5 * (lr[0] + lr[1]);
                } else {
                    frame[0] = lr[0];
                    frame[1] = lr[1];
                    frame[2..].fill(0.0);
                }
            }
        }
    };
    // a device unplugged or switched off ends the stream, and the player opens it again
    let errors = move |_: cpal::Error| shared.lost.store(true, Ordering::Release);
    let stream = device
        .build_output_stream::<f32, _, _>(config, callback, errors, None)
        .map_err(|e| refused(device, "open", e))?;
    stream.play().map_err(|e| refused(device, "start", e))?;
    Ok(Output {
        stream,
        resting: false,
        rate: config.sample_rate,
        device_id: device.id().ok().map(|d| d.to_string()),
        device_name: device.description().ok().map(|d| d.name().to_string()),
        host_name: host.id().name().to_string(),
    })
}

/// Every output device the system has now; slow on some Linux setups, so never ask from a frame.
pub fn output_devices() -> Vec<OutputChoice> {
    let Ok(found) = host().output_devices() else {
        return Vec::new();
    };
    let mut seen = std::collections::HashSet::new();
    found
        .filter_map(|d| {
            let id = d.id().ok()?.to_string();
            if !listed(&id) {
                return None;
            }
            let name = d
                .description()
                .ok()
                .map(|n| n.name().to_string())
                .unwrap_or_else(|| id.clone());
            seen.insert(name.clone()).then_some(OutputChoice { id, name })
        })
        .collect()
}

/// Only real outputs: with no sound server the raw ALSA list also holds add-ons ("null" throws the sound away, so songs
/// race by), the same card again under other names (surround, hw), and the servers themselves.
fn listed(id: &str) -> bool {
    let Some(alsa) = id.strip_prefix("alsa:") else {
        return true;
    };
    alsa == "default"
        || alsa.contains("CARD=")
            && ![
                "surround",
                "usbstream",
                "hw:",
                "plughw:",
                "front:",
                "dmix",
                "dsnoop",
                "iec958",
            ]
            .iter()
            .any(|p| alsa.starts_with(p))
}

/// The system's current default output, to compare with the one in use.
pub fn default_device_id() -> Option<String> {
    host()
        .default_output_device()
        .and_then(|d| d.id().ok())
        .map(|id| id.to_string())
}

/// True when the picked device is plugged in, so a player on the default one can move back to it.
pub fn has_device(id: &str) -> bool {
    id.parse::<cpal::DeviceId>()
        .ok()
        .is_some_and(|id| host().device_by_id(&id).is_some())
}

#[cfg(test)]
mod tests {
    use super::listed;

    #[test]
    fn only_real_outputs_are_listed() {
        for id in [
            "pulseaudio:alsa_output.pci-0000_03_00.6.HiFi__Speaker__sink",
            "alsa:default",
            "alsa:hdmi:CARD=Generic,DEV=0",
            "alsa:sysdefault:CARD=Generic_1",
        ] {
            assert!(listed(id), "{id}");
        }
        for id in [
            "alsa:null",
            "alsa:lavrate",
            "alsa:pipewire",
            "alsa:pulse",
            "alsa:upmix",
            "alsa:surround51:CARD=Generic_1,DEV=0",
            "alsa:front:CARD=Generic_1,DEV=0",
            "alsa:hw:CARD=1,DEV=0",
            "alsa:plughw:CARD=1,DEV=0",
            "alsa:usbstream:CARD=acp6x",
        ] {
            assert!(!listed(id), "{id}");
        }
    }
}
