//! What the app wires to the sources lane (03) and the store lane (02).

use futures_util::stream::BoxStream;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

pub const LOCAL_PREFIX: &str = "local:";

#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    /// YouTube removed or blocked it (not the connection).
    #[error("no copy of this song to play")]
    Gone,
    #[error("{0}")]
    Network(String),
    #[error("{0}")]
    Other(String),
}

#[derive(Clone, Debug, Default)]
pub struct ResolveOptions {
    /// Low quality (Save quality: Low).
    pub low: bool,
    /// Wait up to 5 s for lossless sources (next song, saving).
    pub patient: bool,
    /// "youtube", "saavn": only that source.
    pub prefer: Option<String>,
}

pub trait StreamSource: Send + Sync + 'static {
    fn resolve<'a>(
        &'a self,
        song: &'a model::Song,
        opts: ResolveOptions,
    ) -> BoxFuture<'a, Result<model::Stream, SourceError>>;
    /// A link went stale: forget it.
    fn invalidate(&self, id: &model::SongId);
    /// Look the next song up early.
    fn prefetch(&self, song: &model::Song);
    fn related<'a>(&'a self, song: &'a model::Song) -> BoxFuture<'a, Result<Vec<model::Song>, SourceError>>;
    fn find_better<'a>(&'a self, song: &'a model::Song, than: &'a str) -> BoxFuture<'a, Option<model::Stream>>;
    /// `quality_rank` of the best source switched on.
    fn best_rank(&self) -> u8;
    /// Joins a DASH FLAC playlist into one .flac file.
    fn save_dash<'a>(
        &'a self,
        stream: &'a model::Stream,
        dest: &'a Path,
        may_go: &'a (dyn Fn() -> bool + Send + Sync),
        progress: &'a (dyn Fn(f32) + Send + Sync),
    ) -> BoxFuture<'a, Result<(), SourceError>>;
    /// Largest first, then the plain one.
    fn cover_urls(&self, song: &model::Song) -> Vec<String>;
    /// `None`: lookup failed, ask next play. `Some(None)`: nothing to trim.
    fn smart_trim<'a>(&'a self, song: &'a model::Song) -> BoxFuture<'a, Option<Option<model::Trim>>>;
    /// Some only for DASH (`stream.mime == "application/dash+xml"`): the joined plain FLAC bytes.
    fn dash_bytes(&self, stream: &model::Stream) -> Option<BoxStream<'static, std::io::Result<bytes::Bytes>>>;
}

pub trait PlayerLibrary: Send + Sync + 'static {
    /// "local:" path or the saved file, if it exists.
    fn local_file(&self, song: &model::Song) -> Option<PathBuf>;
    /// Settings "not_suggested".
    fn not_suggested(&self) -> HashSet<String>;
    /// Ids heard in the last 24 h.
    fn recently_played<'a>(&'a self) -> BoxFuture<'a, HashSet<String>>;
}

/// A typed preferences file (settings.json, trims.json, smart_trims.json) as 02 keeps it.
pub trait Prefs: Send {
    fn get_bool(&self, key: &str) -> Option<bool>;
    fn get_int(&self, key: &str) -> Option<i32>;
    fn get_float(&self, key: &str) -> Option<f32>;
    fn get_string(&self, key: &str) -> Option<String>;
    fn contains(&self, key: &str) -> bool;
    fn put_bool(&mut self, key: &str, v: bool);
    fn put_int(&mut self, key: &str, v: i32);
    fn put_float(&mut self, key: &str, v: f32);
    /// `None` removes.
    fn put_string(&mut self, key: &str, v: Option<&str>);
    fn remove(&mut self, key: &str);
    /// `to` gets `from`'s value with its type, or is removed.
    fn copy_key(&mut self, from: &str, to: &str);
    /// Writes the file (atomic replace).
    fn save(&mut self);
}

/// The songs table as downloads need it (02 implements it on music.db).
pub trait SavedSongs: Send + Sync + 'static {
    fn upsert(&self, song: &model::Song);
    fn mark_saved(&self, id: &model::SongId, file: &Path, thumb: Option<&Path>, at: i64);
    fn clear_saved(&self, id: &model::SongId);
    fn get(&self, id: &model::SongId) -> Option<model::Song>;
    fn saved_ids(&self) -> HashSet<String>;
}

pub fn is_add_on_origin(origin: &str) -> bool {
    origin.starts_with("addon-")
}

/// Better sources rank higher: Monochrome and add-ons 3, JioSaavn 2, YouTube 1, unknown 0.
pub fn quality_rank(origin: Option<&str>) -> u8 {
    match origin {
        Some("monochrome") => 3,
        Some(o) if is_add_on_origin(o) => 3,
        Some("saavn") => 2,
        Some("youtube") => 1,
        _ => 0,
    }
}

/// The plain name of where a song's sound came from. `add_on_label` gives an add-on's name from its key.
pub fn origin_name(
    origin: Option<&str>,
    local: &str,
    saved: &str,
    add_on_label: &dyn Fn(&str) -> Option<String>,
) -> String {
    match origin {
        Some(o) if is_add_on_origin(o) => add_on_label(&o["addon-".len()..]).unwrap_or_else(|| "Removed add-on".into()),
        Some("monochrome") => "Monochrome".into(),
        Some("saavn") => "JioSaavn".into(),
        Some("youtube") => "YouTube".into(),
        Some("local") => local.into(),
        Some("saved") => saved.into(),
        _ => "Not known yet".into(),
    }
}

pub fn is_radio_id(id: &str) -> bool {
    id.starts_with("radio:")
}

/// Safe to use as a file name.
pub fn is_path_safe_id(id: &str) -> bool {
    !id.trim().is_empty() && !id.contains("..") && !id.chars().any(|c| matches!(c, '/' | '\\' | ':') || c < ' ')
}
