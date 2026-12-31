//! Typed view over the settings file. No cached copies: every getter reads the file,
//! every setter writes at once. Sound keys belong to `audio::SoundSettings`; this crate
//! only keeps them in the file and in backups.

mod profile;
pub use profile::PickedArtist;
mod sources;

use crate::{PrefValue, PrefsEdit, PrefsFile, default_music_dir};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use tokio::sync::watch;

/// Keys that make up one saved sound set (also stored per device as `set_headphones_*` / `set_speaker_*`).
pub(crate) const SOUND_KEYS: [&str; 20] = [
    "eq_on",
    "eq_preset",
    "eq_bands",
    "eq_levels",
    "eq_shape",
    "eq_base",
    "eq_before",
    "same_loudness",
    "mono",
    "spatial_on",
    "spatial_hz",
    "spatial_db",
    "spatial_amount",
    "tune_balance",
    "tune_width",
    "tune_gain",
    "tune_limiter",
    "tune_high_pass",
    "tune_low_pass",
    "tune_night",
];

const DEFAULT_ACCENT_ARGB: i32 = 0xFFFF_8A3Du32 as i32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accent {
    Ember,
    Blue,
    Golden,
    Chili,
    Custom,
    /// follows the playing song's cover
    Cover,
}

impl Accent {
    fn name(self) -> &'static str {
        match self {
            Accent::Ember => "EMBER",
            Accent::Blue => "BLUE",
            Accent::Golden => "GOLDEN",
            Accent::Chili => "CHILI",
            Accent::Custom => "CUSTOM",
            Accent::Cover => "COVER",
        }
    }

    /// Anything unknown (the phone's PHONE) reads as Ember.
    fn parse(s: &str) -> Accent {
        [
            Accent::Blue,
            Accent::Golden,
            Accent::Chili,
            Accent::Custom,
            Accent::Cover,
        ]
        .into_iter()
        .find(|a| a.name() == s)
        .unwrap_or(Accent::Ember)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameId {
    None,
    Sunset,
    Double,
    Gold,
    Halo,
    Headphones,
    Notes,
    Vinyl,
    Waves,
    Fire,
    Night,
}

impl FrameId {
    pub const ALL: [FrameId; 11] = [
        FrameId::None,
        FrameId::Sunset,
        FrameId::Double,
        FrameId::Gold,
        FrameId::Halo,
        FrameId::Headphones,
        FrameId::Notes,
        FrameId::Vinyl,
        FrameId::Waves,
        FrameId::Fire,
        FrameId::Night,
    ];

    pub fn id(self) -> &'static str {
        match self {
            FrameId::None => "none",
            FrameId::Sunset => "sunset",
            FrameId::Double => "double",
            FrameId::Gold => "gold",
            FrameId::Halo => "halo",
            FrameId::Headphones => "headphones",
            FrameId::Notes => "notes",
            FrameId::Vinyl => "vinyl",
            FrameId::Waves => "waves",
            FrameId::Fire => "fire",
            FrameId::Night => "night",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            FrameId::None => "None",
            FrameId::Sunset => "Sunset",
            FrameId::Double => "Double",
            FrameId::Gold => "Gold",
            FrameId::Halo => "Halo",
            FrameId::Headphones => "Headphones",
            FrameId::Notes => "Notes",
            FrameId::Vinyl => "Vinyl",
            FrameId::Waves => "Waves",
            FrameId::Fire => "Fire",
            FrameId::Night => "Night",
        }
    }

    /// Unknown id gives `None`.
    pub fn from_id(id: &str) -> FrameId {
        Self::ALL.into_iter().find(|f| f.id() == id).unwrap_or(FrameId::None)
    }
}

#[derive(Clone)]
pub struct Settings {
    pub(crate) prefs: PrefsFile,
}

fn commit(e: PrefsEdit) {
    if let Err(err) = e.commit() {
        log::warn!("could not save settings: {err}");
    }
}

macro_rules! flag {
    ($get:ident, $set:ident, $key:literal, $default:expr) => {
        pub fn $get(&self) -> bool {
            self.prefs.get_bool($key, $default)
        }
        pub fn $set(&self, on: bool) {
            commit(self.prefs.edit().put_bool($key, on));
        }
    };
}

impl Settings {
    pub fn new(prefs: PrefsFile) -> Settings {
        Settings { prefs }
    }

    pub fn changes(&self) -> watch::Receiver<u64> {
        self.prefs.changes()
    }

    /// For lists: reads and writes in one go, so a sync's change at the same moment isn't undone.
    fn update(&self, change: impl FnOnce(&mut BTreeMap<String, PrefValue>)) {
        if let Err(err) = self.prefs.update(change) {
            log::warn!("could not save settings: {err}");
        }
    }

    // playback
    flag!(data_saver, set_data_saver, "data_saver", false);
    flag!(save_low, set_save_low, "save_low", false);
    flag!(keep_screen_on, set_keep_screen_on, "keep_screen_on", false);

    // look
    pub fn accent(&self) -> (Accent, u32) {
        let a = self
            .prefs
            .get_string("accent")
            .map_or(Accent::Ember, |s| Accent::parse(&s));
        (a, self.prefs.get_int("accent_color", DEFAULT_ACCENT_ARGB) as u32)
    }
    pub fn set_accent(&self, a: Accent, argb: u32) {
        commit(
            self.prefs
                .edit()
                .put_string("accent", Some(a.name()))
                .put_int("accent_color", argb as i32),
        );
    }
    flag!(performance, set_performance, "performance_mode", false);
    flag!(reduce_motion, set_reduce_motion, "desktop_reduce_motion", false);

    // library and storage
    pub fn cache_mb(&self) -> i32 {
        self.prefs.get_int("cache_mb", 1024)
    }
    pub fn set_cache_mb(&self, mb: i32) {
        commit(self.prefs.edit().put_int("cache_mb", mb));
    }
    flag!(hide_non_music, set_hide_non_music, "hide_non_music", true);
    flag!(year_lookup, set_year_lookup, "year_lookup", true);

    pub fn not_suggested(&self) -> BTreeSet<String> {
        self.prefs
            .get_set("not_suggested")
            .unwrap_or_default()
            .into_iter()
            .collect()
    }
    pub fn set_not_suggested(&self, song_id: &str, no: bool) {
        self.update(|map| {
            let mut songs = match map.remove("not_suggested") {
                Some(PrefValue::Set(songs)) => songs,
                _ => Vec::new(),
            };
            songs.retain(|s| s != song_id);
            songs.extend(no.then(|| song_id.to_string()));
            map.insert("not_suggested".into(), PrefValue::Set(songs));
        });
    }
    pub fn first_launch_seen(&self) -> bool {
        self.prefs.get_bool("first_launch_seen", false)
    }
    pub fn mark_first_launch_seen(&self) {
        // the New Year thanks is for people who updated, not for a new install
        commit(
            self.prefs
                .edit()
                .put_bool("first_launch_seen", true)
                .put_bool("desktop_new_year_shown", true),
        );
    }
    flag!(new_year_shown, set_new_year_shown, "desktop_new_year_shown", false);
    pub fn recap_shown_year(&self) -> i32 {
        self.prefs.get_int("recap_shown_year", 0)
    }
    pub fn set_recap_shown_year(&self, y: i32) {
        commit(self.prefs.edit().put_int("recap_shown_year", y));
    }
    pub fn badges_seen(&self) -> Option<String> {
        self.prefs.get_string("badges_seen")
    }
    pub fn set_badges_seen(&self, v: &str) {
        commit(self.prefs.edit().put_string("badges_seen", Some(v)));
    }

    // desktop only
    /// `Some` only while the picture file still exists.
    pub fn home_picture(&self) -> Option<PathBuf> {
        self.prefs
            .get_string("desktop_home_picture")
            .map(PathBuf::from)
            .filter(|p| p.exists())
    }
    pub fn set_home_picture(&self, p: Option<&Path>) {
        let s = p.map(|p| p.to_string_lossy());
        commit(self.prefs.edit().put_string("desktop_home_picture", s.as_deref()));
    }
    flag!(keep_in_tray, set_keep_in_tray, "desktop_keep_in_tray", false);
    /// The sound device picked in Settings, as audio's device id; `None` follows the system's default.
    pub fn output_device(&self) -> Option<String> {
        self.prefs.get_string("desktop_output_device")
    }
    pub fn set_output_device(&self, id: Option<&str>) {
        commit(self.prefs.edit().put_string("desktop_output_device", id));
    }
    flag!(
        discord_presence,
        set_discord_presence,
        "desktop_discord_presence",
        false
    );
    flag!(discord_bot, set_discord_bot, "desktop_discord_bot", false);
    pub fn music_folder(&self) -> PathBuf {
        self.prefs
            .get_string("desktop_music_folder")
            .map_or_else(default_music_dir, PathBuf::from)
    }
    pub fn set_music_folder(&self, dir: &Path) {
        commit(
            self.prefs
                .edit()
                .put_string("desktop_music_folder", Some(&dir.to_string_lossy())),
        );
    }
    flag!(side_panel, set_side_panel, "desktop_side_panel", true);
    flag!(playlist_grid, set_playlist_grid, "desktop_playlist_grid", false);
    flag!(mini_wide, set_mini_wide, "desktop_mini_wide", false);
    flag!(mini_skin, set_mini_skin, "desktop_mini_skin", false);
    /// The kept Winamp skin the mini player last wore.
    pub fn mini_skin_name(&self) -> Option<String> {
        self.prefs.get_string("desktop_mini_skin_name")
    }
    pub fn set_mini_skin_name(&self, name: Option<&str>) {
        commit(self.prefs.edit().put_string("desktop_mini_skin_name", name));
    }
    flag!(mini_eq, set_mini_eq, "desktop_mini_eq", false);
    flag!(mini_pl, set_mini_pl, "desktop_mini_pl", false);
    /// The grid's tile width in px, kept as set; the page clamps it.
    pub fn grid_tile(&self) -> i32 {
        self.prefs.get_int("desktop_grid_tile", 180)
    }
    pub fn set_grid_tile(&self, w: i32) {
        commit(self.prefs.edit().put_int("desktop_grid_tile", w));
    }
    /// Home's section order and hidden sections, as `pages::home_layout` writes them; `None` is the default.
    pub fn home_layout(&self) -> Option<String> {
        self.prefs.get_string("desktop_home_layout")
    }
    pub fn set_home_layout(&self, text: Option<&str>) {
        commit(self.prefs.edit().put_string("desktop_home_layout", text));
    }
    pub fn space_tip_shown(&self) -> bool {
        self.prefs.get_bool("desktop_space_tip_shown", false)
    }
    pub fn set_space_tip_shown(&self) {
        commit(self.prefs.edit().put_bool("desktop_space_tip_shown", true));
    }
    pub fn settings_group(&self) -> Option<String> {
        self.prefs.get_string("desktop_settings_group")
    }
    pub fn set_settings_group(&self, g: &str) {
        commit(self.prefs.edit().put_string("desktop_settings_group", Some(g)));
    }
    pub fn update_checked(&self) -> i64 {
        self.prefs.get_long("desktop_update_checked", 0)
    }
    pub fn set_update_checked(&self, ms: i64) {
        commit(self.prefs.edit().put_long("desktop_update_checked", ms));
    }
    pub fn volume(&self) -> i32 {
        self.prefs.get_int("desktop_volume", 100).clamp(0, 100)
    }
    pub fn set_volume(&self, v: i32) {
        commit(self.prefs.edit().put_int("desktop_volume", v.clamp(0, 100)));
    }
}

/// Keys that stay on this device and never travel in a backup.
pub fn about_this_device(key: &str) -> bool {
    key.starts_with("desktop_")
        || key.starts_with("playlist_order_")
        || key.starts_with(crate::sync::STAMP)
        || matches!(
            key,
            "first_launch_seen"
                | "update_last_check"
                | "update_later"
                | "for_you"
                | "fanart_key"
                | "user_photo"
                | "user_banner"
                | "badges_seen"
        )
}

/// The stored type of every key a backup may carry.
pub fn setting_types() -> BTreeMap<String, &'static str> {
    let groups: [(&str, &[&str]); 5] = [
        (
            "boolean",
            &[
                "jiosaavn",
                "monochrome",
                "data_saver",
                "save_low",
                "keep_screen_on",
                "same_loudness",
                "skip_silence",
                "smart_trim",
                "eq_on",
                "mono",
                "spatial_on",
                "pure_black",
                "sound_per_device",
                "tune_limiter",
            ],
        ),
        (
            "int",
            &[
                "pitch",
                "fade_seconds",
                "transition",
                "silence_db",
                "silence_cut",
                "accent_color",
                "spatial_hz",
                "spatial_db",
                "spatial_amount",
                "tune_balance",
                "tune_width",
                "tune_gain",
                "tune_high_pass",
                "tune_low_pass",
                "tune_night",
            ],
        ),
        ("float", &["speed"]),
        (
            "string",
            &[
                "picked_artists",
                "user_name",
                "user_bio",
                "user_frame",
                "theme",
                "eq_preset",
                "eq_levels",
                "eq_bands",
                "eq_before",
                "eq_shape",
                "eq_base",
                "sound_set",
                "accent",
                "artist_names",
                "add_ons",
                "add_on_names",
                "lossless_order",
                "recent_searches",
            ],
        ),
        ("set", &["not_suggested"]),
    ];
    let mut types: BTreeMap<String, &'static str> = BTreeMap::new();
    for (t, keys) in groups {
        for k in keys {
            types.insert((*k).to_string(), t);
        }
    }
    for prefix in ["set_headphones_", "set_speaker_"] {
        for k in SOUND_KEYS {
            if let Some(t) = types.get(k).copied() {
                types.insert(format!("{prefix}{k}"), t);
            }
        }
    }
    types
}
