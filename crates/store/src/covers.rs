//! The pictures chosen as playlist covers: square JPEGs in `dir`, named in the playlist's `cover` field.

use crate::Result;
use model::PlaylistId;
use std::path::PathBuf;

#[derive(Clone)]
pub struct PlaylistCovers {
    pub dir: PathBuf,
}

impl PlaylistCovers {
    /// The file for a cover name, or `None` for the default cover or a file that is gone.
    pub fn file(&self, name: Option<&str>) -> Option<PathBuf> {
        name.map(|n| self.dir.join(n)).filter(|f| f.is_file())
    }

    /// Keeps `jpeg` (already cropped and encoded by the app) as playlist `id`'s cover and returns the name to store.
    /// A fresh name each time, so Undo can bring the old picture back.
    pub fn save(&self, id: PlaylistId, jpeg: &[u8], now: i64) -> Result<String> {
        std::fs::create_dir_all(&self.dir)?;
        let name = format!("{}-{now}.jpg", id.0);
        std::fs::write(self.dir.join(&name), jpeg)?;
        Ok(name)
    }

    pub fn delete(&self, name: Option<&str>) {
        if let Some(n) = name {
            let _ = std::fs::remove_file(self.dir.join(n));
        }
    }
}
