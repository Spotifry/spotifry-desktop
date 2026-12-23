use super::{Db, LOCAL_PREFIX};
use crate::Result;
use model::{Song, SongId};
use rusqlite::{Connection, Row, params, params_from_iter};
use std::path::{Path, PathBuf};

/// Reads by column name: `SELECT *` order differs in files upgraded from older versions.
pub(super) fn song_from_row(r: &Row) -> rusqlite::Result<Song> {
    let path = |name: &str| r.get::<_, Option<String>>(name).map(|p| p.map(PathBuf::from));
    Ok(Song {
        id: SongId(r.get("id")?),
        title: r.get("title")?,
        artist: r.get("artist")?,
        // a damaged row must not take the whole list with it
        duration_sec: u32::try_from(r.get::<_, i64>("durationSec")?).unwrap_or(0),
        thumbnail_url: r.get("thumbnailUrl")?,
        saved_at: r.get("savedAt")?,
        file_path: path("filePath")?,
        thumb_path: path("thumbPath")?,
        album: None,
    })
}

impl Db {
    /// Adds the song or refreshes its names; never touches the saved columns.
    pub fn upsert_song(&self, s: &Song) -> Result<()> {
        self.write(|tx| {
            let args = params![s.id.0, s.title, s.artist, s.duration_sec, s.thumbnail_url];
            tx.execute(
                "INSERT OR IGNORE INTO songs (id,title,artist,durationSec,thumbnailUrl,savedAt,filePath,thumbPath) VALUES (?1,?2,?3,?4,?5,NULL,NULL,NULL)",
                args,
            )?;
            tx.execute(
                "UPDATE songs SET title=?2, artist=?3, durationSec=?4, thumbnailUrl=?5 WHERE id=?1",
                args,
            )?;
            Ok(())
        })
    }

    pub fn song(&self, id: &str) -> Result<Option<Song>> {
        self.read(|c| {
            let mut st = c.prepare("SELECT * FROM songs WHERE id = ?")?;
            let mut rows = st.query_map([id], song_from_row)?;
            rows.next().transpose()
        })
    }

    pub fn saved_songs(&self) -> Result<Vec<Song>> {
        self.read(|c| {
            let mut st = c.prepare("SELECT * FROM songs WHERE filePath IS NOT NULL ORDER BY savedAt DESC")?;
            st.query_map([], song_from_row)?.collect()
        })
    }

    pub fn saved_count(&self) -> Result<u32> {
        self.read(|c| {
            c.query_row("SELECT COUNT(*) FROM songs WHERE filePath IS NOT NULL", [], |r| {
                r.get(0)
            })
        })
    }

    pub fn saved_ids(&self) -> Result<Vec<SongId>> {
        self.read(|c| {
            let mut st = c.prepare("SELECT id FROM songs WHERE filePath IS NOT NULL")?;
            st.query_map([], |r| r.get(0).map(SongId))?.collect()
        })
    }

    /// Looks up in chunks of 500 so the variable limit of older SQLite builds is never hit.
    pub fn songs_by_ids(&self, ids: &[SongId]) -> Result<Vec<Song>> {
        self.read(|c| songs_by_ids_in(c, ids))
    }

    pub fn all_songs(&self) -> Result<Vec<Song>> {
        self.read(all_songs_in)
    }

    pub fn mark_saved(&self, id: &str, file: &Path, thumb: Option<&Path>, saved_at: i64) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "UPDATE songs SET filePath=?, thumbPath=?, savedAt=? WHERE id=?",
                params![file.to_string_lossy(), thumb.map(|t| t.to_string_lossy()), saved_at, id],
            )
            .map(|_| ())
        })
    }

    pub fn clear_saved(&self, id: &str) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "UPDATE songs SET filePath=NULL, thumbPath=NULL, savedAt=NULL WHERE id=?",
                [id],
            )
            .map(|_| ())
        })
    }

    /// The file to play: a `local:` id is its own path, otherwise the saved copy; only if the file exists.
    pub fn local_file(&self, s: &Song) -> Result<Option<PathBuf>> {
        let path = match s.id.0.strip_prefix(LOCAL_PREFIX) {
            Some(rest) => Some(PathBuf::from(rest)),
            None => self.song(&s.id.0)?.and_then(|r| r.file_path),
        };
        Ok(path.filter(|p| p.is_file()))
    }
}

pub(crate) fn all_songs_in(c: &Connection) -> rusqlite::Result<Vec<Song>> {
    let mut st = c.prepare("SELECT * FROM songs")?;
    st.query_map([], song_from_row)?.collect()
}

pub(crate) fn songs_by_ids_in(c: &Connection, ids: &[SongId]) -> rusqlite::Result<Vec<Song>> {
    let mut out = Vec::with_capacity(ids.len());
    for chunk in ids.chunks(500) {
        let marks = vec!["?"; chunk.len()].join(",");
        let mut st = c.prepare(&format!("SELECT * FROM songs WHERE id IN ({marks})"))?;
        for s in st.query_map(params_from_iter(chunk.iter().map(|i| &i.0)), song_from_row)? {
            out.push(s?);
        }
    }
    Ok(out)
}
