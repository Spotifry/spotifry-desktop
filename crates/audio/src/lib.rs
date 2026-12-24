pub mod autoeq;
pub mod beats;
pub mod decode;
pub mod dsp;
pub mod engine;
pub mod eq;
mod error;
pub mod fake;
pub mod levels;
pub mod music_folder;
pub mod output;
pub mod player;
pub mod quality;
pub mod saving;
pub mod settings;
pub mod sleep;
pub mod sound_path;
pub mod source;
pub mod stream;
/// Generated sounds and a local test server, shared by this crate's unit and integration tests.
#[doc(hidden)]
pub mod testutil;
pub mod transition;
pub mod trim;

pub use dsp::spectrum::SpectrumTap;
pub use dsp::{FineTuneSetting, SpatialSetting};
pub use eq::BandShape;
pub use error::AudioError;
pub use levels::LevelStore;
pub use music_folder::{AudioRow, MusicFolder, art, local_matches, name_parts};
pub use output::discord::{DiscordFeed, HeadlessOut};
pub use output::{OutputChoice, OutputWatch, SoundOutput, output_devices};
pub use player::listen::{FailureTracker, ListenTracker, ListenWrite, PlayCounter};
pub use player::{Command, OutputMode, PlayEvent, PlayerDeps, PlayerDetail, PlayerHandle, spawn_player};
pub use quality::{MAX_LOSSY_KBPS, quality_label};
pub use saving::bulk::{BatchDone, BulkSave};
pub use saving::{DownloadState, Downloads};
pub use settings::{SoundSet, SoundSettings};
pub use sleep::{SleepAction, SleepCommand, SleepState, SleepTimer, clock_text, fade_volume};
pub use sound_path::{
    AudioFormat, PathGroup, PathIcon, PathRow, PathSettings, SoundReport, khz, origin_of, server_format,
    sound_path_groups, sound_path_reason, sound_path_verdict,
};
pub use source::{
    BoxFuture, LOCAL_PREFIX, PlayerLibrary, Prefs, ResolveOptions, SavedSongs, SourceError, StreamSource,
    is_add_on_origin, is_path_safe_id, is_radio_id, origin_name, quality_rank,
};
pub use stream::replay::ReplayStore;
pub use transition::TransitionStyle;
pub use trim::{SmartTrims, TrimStore};
