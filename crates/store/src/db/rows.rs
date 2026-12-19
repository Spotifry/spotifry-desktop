use model::{Playlist, PlaylistId, Song, SongId};

#[derive(Debug, Clone, PartialEq)]
pub struct PlaylistRow {
    pub playlist: Playlist,
    pub song_count: u32,
    pub saved_count: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlaylistSongRow {
    pub playlist_id: PlaylistId,
    pub song_id: SongId,
    pub position: i32,
    pub added_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HistoryEntry {
    pub song_id: SongId,
    pub played_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlayCount {
    pub song_id: SongId,
    pub count: u32,
    pub last_played_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Listen {
    pub started_at: i64,
    pub song_id: SongId,
    pub seconds_heard: u32,
    pub skipped: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListenRow {
    pub started_at: i64,
    pub song_id: SongId,
    pub seconds_heard: u32,
    pub skipped: bool,
    pub song: Option<Song>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SongNote {
    pub song_id: SongId,
    pub text: String,
    pub edited_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SongYear {
    pub song_id: SongId,
    pub year: Option<i32>,
    pub checked_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Related {
    pub seed_id: SongId,
    pub song_id: SongId,
    pub position: i32,
    pub fetched_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ListenWrite {
    New(Listen),
    Heard {
        started_at: i64,
        seconds: u32,
        skipped: bool,
    },
}
