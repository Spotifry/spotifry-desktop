use crate::{ArtistPage, Lyrics, PageContent, PageLink, Result, SearchType, Song, SongId, Stream, Suggestions, Track};
use model::RadioStation;

#[async_trait::async_trait]
pub trait Catalog: Send + Sync {
    /// Songs or Videos.
    async fn search(&self, query: &str, kind: SearchType) -> Result<Vec<Track>>;
    /// Albums, Artists or Playlists.
    async fn search_pages(&self, query: &str, kind: SearchType) -> Result<Vec<PageLink>>;
    /// Any failure gives an empty value.
    async fn suggestions(&self, query: &str) -> Suggestions;
    /// An album or playlist.
    async fn page(&self, link: &PageLink) -> Result<PageContent>;
    async fn artist(&self, link: &PageLink) -> Result<ArtistPage>;
    /// First page only.
    async fn playable_songs(&self, link: &PageLink) -> Result<usize>;
    async fn related(&self, song: &Song) -> Result<Vec<Song>>;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResolveRequest {
    pub low: bool,
    pub patient: bool,
    pub prefer: Option<String>,
}

#[async_trait::async_trait]
pub trait Streams: Send + Sync {
    async fn get(&self, song: &Song, req: ResolveRequest) -> Result<Stream>;
    /// Errors are swallowed.
    async fn prefetch(&self, song: &Song, low: bool);
    /// Spawns a prefetch for each.
    fn warm(&self, songs: Vec<Song>, low: bool);
    async fn find_better(&self, song: &Song, than: Option<&str>) -> Option<Stream>;
    fn put(&self, id: &SongId, stream: Stream);
    fn known(&self, id: &SongId) -> Option<Stream>;
    fn known_kbps(&self, id: &SongId, origin: Option<&str>) -> Option<u32>;
    fn known_origin(&self, id: &SongId) -> Option<String>;
    fn invalidate(&self, id: &SongId);
    fn clear(&self);
    /// 3 lossless, 2 JioSaavn, 1 YouTube.
    fn best_rank(&self) -> u8;
}

#[async_trait::async_trait]
pub trait LyricsLookup: Send + Sync {
    async fn get(&self, song: &Song, pick: Option<&str>) -> Result<Option<Lyrics>>;
    #[allow(clippy::wrong_self_convention)] // name fixed by the public interface
    async fn from_source(&self, song: &Song, source: &str) -> Option<Lyrics>;
    fn enabled_sources(&self) -> Vec<&'static str>;
}

#[async_trait::async_trait]
pub trait RadioLookup: Send + Sync {
    async fn search(&self, name: &str, country_code: &str, tag: &str, limit: u32) -> Result<Vec<RadioStation>>;
    async fn click(&self, uuid: &str);
}
