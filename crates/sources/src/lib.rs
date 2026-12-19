//! Everything the app fetches from the network.

pub mod api;
pub mod autoeq;
pub mod choose;
pub mod fake;
pub mod home;
pub mod http;
pub mod imports;
pub mod lookups;
pub mod lossless;
pub mod lyrics;
pub mod radio;
pub mod resolver;
pub mod smart_trim;
pub mod text;
pub mod types;
pub mod updates;
pub mod youtube;

pub use api::*;
pub use fake::FakeSources;
pub use home::{ArtistSongs, PickedArtist, lookup_artist, mood_lists, new_from};
pub use http::{BROWSER_AGENT, Http};
pub use imports::*;
pub use lookups::*;
pub use lyrics::{LYRICS_SOURCES, LyricLine, LyricWord, Lyrics, LyricsKind, lyrics_order};
pub use model::{AddOn, Quality, RadioStation, Song, SongId, Stream, Trim};
pub use smart_trim::{Segment, SmartAnswer, look_up_smart_trim, parse_segments, smart_trim_of};
pub use types::*;
pub use youtube::discover::{Charts, Fresh, HomeMixes};

use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};

use choose::ChoosingSource;
use lossless::{JioSaavn, Monochrome};
use lyrics::{ProviderBases, Providers};

/// What the listener set that sources read. `app` fills it from `store` and sends a new value on every change.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SourceSettings {
    pub jiosaavn: bool,
    pub monochrome: bool,
    pub add_ons: Vec<AddOn>,
    pub add_on_names: std::collections::HashMap<String, String>,
    pub lossless_order: Vec<String>,
    pub lyrics_off: std::collections::HashSet<String>,
    /// As saved; `lyrics_order` makes it whole.
    pub lyrics_order: Vec<String>,
    pub fanart_key: String,
    /// Always false on desktop.
    pub metered: bool,
}

#[derive(thiserror::Error, Debug, Clone, PartialEq)]
pub enum SourceError {
    /// Offline, timeout, 5xx.
    #[error("couldn't reach {0}")]
    Network(String),
    /// Exists but nothing playable: skip at once, don't retry.
    #[error("{0}")]
    NoAudio(String),
    /// 401, 403, 429, bot check.
    #[error("refused: {0}")]
    Refused(String),
    /// Not JSON, new format, over the size cap.
    #[error("unreadable answer: {0}")]
    Parse(String),
    #[error("not found")]
    NotFound,
    /// "local:" ids.
    #[error("not a network song")]
    NotNetwork,
}

pub type Result<T> = std::result::Result<T, SourceError>;

/// Where the app keeps things, and which version it is.
#[derive(Clone, Debug)]
pub struct SourcesConfig {
    /// Goes into the User-Agents.
    pub app_version: String,
    /// Where an own copy of yt-dlp may sit.
    pub data_dir: PathBuf,
    /// The autoeq index and the artist logos.
    pub cache_dir: PathBuf,
}

/// Every server address in one place; `Default` gives the real ones, tests point them at a mock.
#[derive(Clone, Debug)]
pub struct Bases {
    pub yt_music: String,
    pub yt_www: String,
    pub monochrome: String,
    pub jiosaavn: String,
    /// None looks the servers up by DNS.
    pub radio_servers: Option<Vec<String>>,
    pub lyrics: ProviderBases,
    pub autoeq: String,
    pub musicbrainz: String,
    pub logos: LogoBases,
    pub sponsorblock: String,
    pub share: String,
    pub releases_url: String,
}

impl Default for Bases {
    fn default() -> Self {
        Bases {
            yt_music: "https://music.youtube.com".into(),
            yt_www: "https://www.youtube.com".into(),
            monochrome: lossless::MONOCHROME_BASE.into(),
            jiosaavn: lossless::DEFAULT_BASE.into(),
            radio_servers: None,
            lyrics: ProviderBases::default(),
            autoeq: autoeq::AUTOEQ_BASE.into(),
            musicbrainz: "https://musicbrainz.org".into(),
            logos: LogoBases::default(),
            sponsorblock: smart_trim::SPONSORBLOCK.into(),
            share: imports::playlist_link::BASE.into(),
            releases_url: updates::RELEASES_URL.into(),
        }
    }
}

/// Everything, built once on the shared tokio runtime.
pub struct Sources {
    pub http: Http,
    pub youtube: Arc<youtube::YouTube>,
    pub streams: Arc<resolver::Resolver>,
    pub lyrics: Arc<lyrics::LyricsService>,
    pub radio: Arc<radio::RadioBrowser>,
    pub add_ons: Arc<lossless::AddOns>,
    pub autoeq: autoeq::AutoEqSource,
    pub years: MusicBrainz,
    pub logos: ArtistLogos,
    pub artist_songs: Arc<ArtistSongs>,
    pub releases: updates::Releases,
    pub bases: Bases,
}

impl Sources {
    pub fn new(
        config: SourcesConfig,
        settings: watch::Receiver<SourceSettings>,
        better: mpsc::UnboundedSender<(Song, Stream)>,
    ) -> Self {
        Self::with_bases(config, Bases::default(), settings, better)
    }

    pub fn with_bases(
        config: SourcesConfig,
        bases: Bases,
        settings: watch::Receiver<SourceSettings>,
        better: mpsc::UnboundedSender<(Song, Stream)>,
    ) -> Self {
        let http = Http::new(&config.app_version);
        let agent = http.app_agent();
        let youtube = youtube::YouTube::new(http.clone(), &bases.yt_music, &bases.yt_www, &config.data_dir);
        let monochrome = Arc::new(Monochrome::new(
            http.clone(),
            &bases.monochrome,
            Arc::new(|m| log::info!("lossless: {m}")),
        ));
        let saavn = Arc::new(JioSaavn::new(http.clone(), &bases.jiosaavn));
        let add_ons = Arc::new(lossless::AddOns::new(
            http.clone(),
            settings.clone(),
            monochrome,
            Arc::new(|m| log::info!("add-on: {m}")),
        ));
        let choosing = Arc::new(ChoosingSource::from_sources(
            youtube.clone(),
            saavn,
            settings.clone(),
            add_ons.clone(),
            better,
        ));
        let radio = Arc::new(match bases.radio_servers.clone() {
            Some(s) => radio::RadioBrowser::new(http.clone(), Arc::new(move || s.clone())),
            None => radio::RadioBrowser::with_dns(http.clone()),
        });
        let now_ms = || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as i64)
        };
        let streams = resolver::Resolver::new(choosing, radio.clone(), Arc::new(now_ms));
        let providers = Arc::new(Providers::new(http.clone(), bases.lyrics.clone()));
        let lyrics = Arc::new(lyrics::LyricsService::new(providers, youtube.clone(), settings.clone()));
        let key_settings = settings;
        let logos = ArtistLogos::new(
            http.clone(),
            config.cache_dir.join("logos"),
            &agent,
            Arc::new(move || key_settings.borrow().fanart_key.clone()),
            bases.logos.clone(),
            String::new(),
        );
        Sources {
            autoeq: autoeq::AutoEqSource::new(
                http.clone(),
                config.cache_dir.join("autoeq"),
                bases.autoeq.clone(),
                AUTOEQ_MIN_ENTRIES,
            ),
            years: MusicBrainz::new(http.clone(), &bases.musicbrainz, &agent),
            artist_songs: Arc::new(ArtistSongs::new(youtube.clone(), now_ms, None)),
            releases: updates::Releases::new(http.clone(), bases.releases_url.clone()),
            http,
            youtube,
            streams,
            lyrics,
            radio,
            add_ons,
            logos,
            bases,
        }
    }

    /// The skippable parts of a song, if the list knows it.
    pub async fn smart_trim(&self, song: &Song) -> Option<SmartAnswer> {
        look_up_smart_trim(&self.http, &self.bases.sponsorblock, song).await
    }
}

/// The real AutoEq list has thousands of results; fewer counts as damaged.
const AUTOEQ_MIN_ENTRIES: usize = 1000;
