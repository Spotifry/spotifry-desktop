//! Playlists brought in from other places.

pub mod playlist_link;
pub mod runner;
pub mod share;
pub mod spotify;

pub use playlist_link::is_playlist_link;

pub use runner::{ImportSink, ImportSource, ImportState, PlaylistImport};
pub use spotify::{
    SpotifyPlaylist, SpotifyTrack, fetch_spotify, match_track, parse_spotify_embed, parse_spotify_page, pick_match,
    spotify_playlist_id,
};
