use crate::{Db, Result, Settings};

pub const MIN_ARTISTS: usize = 3;

pub const STARTER_ARTISTS: [&str; 15] = [
    "Taylor Swift",
    "Tulus",
    "Coldplay",
    "YOASOBI",
    "Billie Eilish",
    "Raisa",
    "Radiohead",
    "Bad Bunny",
    "Hindia",
    "Dua Lipa",
    "The Weeknd",
    "Nadin Amizah",
    "Ed Sheeran",
    "Bruno Mars",
    "Queen",
];

/// Nothing played, saved or made yet, and the welcome was never shown.
pub fn is_fresh_install(settings: &Settings, db: &Db) -> Result<bool> {
    Ok(
        !settings.first_launch_seen()
            && db.recent()?.is_empty()
            && db.saved_count()? == 0
            && db.playlists()?.is_empty(),
    )
}
