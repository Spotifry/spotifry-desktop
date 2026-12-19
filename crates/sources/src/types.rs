use crate::Song;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SearchType {
    Songs,
    Videos,
    Albums,
    Artists,
    Playlists,
}

impl SearchType {
    pub fn label(self) -> &'static str {
        match self {
            SearchType::Songs => "Songs",
            SearchType::Videos => "Music videos",
            SearchType::Albums => "Albums",
            SearchType::Artists => "Artists",
            SearchType::Playlists => "Playlists",
        }
    }

    /// The label lowercased, for "No albums found".
    pub fn word(self) -> String {
        self.label().to_lowercase()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub song: Song,
    pub album: Option<String>,
    pub is_video: bool,
}

/// An album, artist or playlist. `url` keeps the Kotlin form, because `picked_artists` in settings.json stores it:
/// artist "https://www.youtube.com/channel/<UC...>", album/playlist "https://www.youtube.com/playlist?list=<id>".
#[derive(Clone, Debug, PartialEq)]
pub struct PageLink {
    pub kind: SearchType,
    pub url: String,
    pub name: String,
    pub by: String,
    pub thumbnail_url: Option<String>,
    pub songs: Option<u32>,
    pub year: Option<u16>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PageContent {
    pub name: String,
    pub by: String,
    /// "Album", "Single", "EP" or "Playlist".
    pub kind: String,
    pub year: Option<u16>,
    pub thumbnail_url: Option<String>,
    pub songs: Vec<Track>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoCard {
    pub song: Song,
    /// "12M views"
    pub views: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ArtistPage {
    pub link: PageLink,
    pub photo_url: Option<String>,
    pub songs_total: Option<u32>,
    pub top_songs: Vec<Track>,
    pub all_songs: Option<PageLink>,
    pub albums: Vec<PageLink>,
    pub singles: Vec<PageLink>,
    pub videos: Vec<VideoCard>,
    pub fans_also_like: Vec<PageLink>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Suggestions {
    pub words: Vec<String>,
    pub artist: Option<PageLink>,
    pub artist_line: String,
    pub songs: Vec<Song>,
    pub plays: HashMap<String, String>,
}

impl Suggestions {
    pub fn is_empty(&self) -> bool {
        self.words.is_empty() && self.artist.is_none() && self.songs.is_empty()
    }
}
