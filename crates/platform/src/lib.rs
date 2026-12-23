//! Desktop glue: media controls, tray, Discord, updates, files and the single-copy check.

pub mod bot;
pub mod discord;
#[cfg(feature = "fake")]
pub mod fake;
pub mod files;
pub mod instance;
pub mod links;
pub mod log;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod media;
#[cfg(target_os = "linux")]
mod media_linux;
#[cfg(any(windows, target_os = "macos"))]
pub mod media_souvlaki;
pub mod sync;
pub mod tray;
#[cfg(target_os = "linux")]
mod tray_linux;
#[cfg(any(windows, target_os = "macos"))]
mod tray_other;
pub mod updates;

pub type BoxFut<T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send>>;

pub type Wake = std::sync::Arc<dyn Fn() + Send + Sync>;
pub type EventTx = tokio::sync::mpsc::UnboundedSender<DesktopEvent>;

#[derive(Debug, Clone, PartialEq)]
pub enum DesktopEvent {
    /// Second launch, tray "Open Spotifry", MPRIS Raise, Dock click.
    Raise { activation_token: Option<String> },
    /// Arguments of a second launch: absolute file paths or links.
    Open(Vec<String>),
    /// Media keys, MPRIS, SMTC, tray.
    Player(MediaCommand),
    /// Tray "Quit", MPRIS Quit.
    Quit,
}

/// What media keys, MPRIS, SMTC, the tray and the bot ask of the player. `platform` can't see `audio`;
/// the app maps each to an `audio::Command`. Seeks are already absolute here.
#[derive(Debug, Clone, PartialEq)]
pub enum MediaCommand {
    Toggle,
    Pause,
    Resume,
    Next,
    Previous,
    /// Milliseconds.
    Seek(u64),
    /// 0.0..=1.0
    SetVolume(f32),
    SetRepeat(model::RepeatMode),
    SetShuffle(bool),
    PlayNext(Vec<model::Song>),
    AddToQueue(Vec<model::Song>),
}

/// What the desktop parts need to know about playback; the app builds it from audio's watches.
#[derive(Debug, Clone, PartialEq)]
pub struct NowPlaying {
    pub song: Option<model::Song>,
    /// True while loading too.
    pub wants_play: bool,
    /// Sound is coming out.
    pub playing: bool,
    pub failed: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub repeat: model::RepeatMode,
    pub shuffle: bool,
    /// 0.0..=1.0
    pub volume: f32,
    pub queue_len: usize,
    /// After the playing song, in play order.
    pub up_next: Vec<model::Song>,
}

// model::RepeatMode has no Default, so this can't be derived.
impl Default for NowPlaying {
    fn default() -> Self {
        NowPlaying {
            song: None,
            wants_play: false,
            playing: false,
            failed: false,
            position_ms: 0,
            duration_ms: 0,
            repeat: model::RepeatMode::Off,
            shuffle: false,
            volume: 0.0,
            queue_len: 0,
            up_next: Vec::new(),
        }
    }
}
