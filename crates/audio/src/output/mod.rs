//! Where the sound goes: the output stage every sound passes through, the sound devices, and which kind of output is in use.

pub mod classify;
pub mod device;
pub mod discord;
pub mod stage;

pub use classify::{OutputWatch, SoundOutput, classify_by_name, server_host_name, sound_output_of};
pub use device::{Output, OutputChoice, default_device_id, has_device, output_devices};
pub use discord::HeadlessOut;
pub use stage::{Marker, MixSettings, OutputStage, StageShared};

use std::time::Duration;

// Device follow timings for the player loop, from Mochy Desktop's keep_output_alive.
/// How often the default output is checked, so plugging in headphones moves the sound over before anyone notices.
pub const DEVICE_CHECK: Duration = Duration::from_millis(400);
/// How often an unplugged picked device is looked for again; listing devices is slow on some systems.
pub const PICKED_CHECK: Duration = Duration::from_secs(10);
/// A device that hasn't asked for sound this long counts as lost (it asks every ~10 ms, paused or not).
pub const SPEAKER_SILENT: Duration = Duration::from_millis(1500);
/// Enough to tell a device that stopped asking from one asking with nothing to give.
pub const SPEAKER_IDLE: Duration = Duration::from_millis(500);
/// A new output that isn't ready yet is tried again this often...
pub const OUTPUT_RETRY: Duration = Duration::from_millis(250);
/// ...and given up on after this long.
pub const OUTPUT_GIVE_UP: Duration = Duration::from_secs(20);

/// True when the sound moved from headphones to something that isn't, so the player pauses before it plays out loud.
/// An output the watch can't tell (`None`) changes nothing.
pub fn headphones_left(was: Option<&SoundOutput>, now: Option<&SoundOutput>) -> bool {
    matches!((was, now), (Some(w), Some(n)) if w.headphones && !n.headphones)
}
