use super::songs::song_from_row;
use super::{Db, PlaylistRow, PlaylistSongRow};
use crate::Result;
use model::{Playlist, PlaylistId, Song, SongId};
use rusqlite::{Connection, OptionalExtension, Row, params};
use std::collections::HashSet;

fn playlist_from_row(r: &Row) -> rusqlite::Result<Playlist> {
    Ok(Playlist {
        id: PlaylistId(r.get("id")?),
        name: r.get("name")?,
        created_at: r.get("createdAt")?,
        cover: r.get("cover")?,
        name_style: r.get("nameStyle")?,
        name_logo: r.get("nameLogo")?,
        logo_tint: r.get("logoTint")?,
        name_show: r.get("nameShow")?,
    })
}

fn row_from_row(r: &Row) -> rusqlite::Result<PlaylistSongRow> {
    Ok(PlaylistSongRow {
        playlist_id: PlaylistId(r.get("playlistId")?),
        song_id: SongId(r.get("songId")?),
        position: r.get("position")?,
        added_at: r.get("addedAt")?,
    })
}

const PLAYLIST_COLS: &str = "id, name, createdAt, cover, nameStyle, nameLogo, logoTint, nameShow";

impl Db {
    pub fn create_playlist(&self, name: &str, now: i64) -> Result<PlaylistId> {
        self.write(|tx| {
            tx.execute(
                "INSERT INTO playlists (name, createdAt, logoTint) VALUES (?, ?, 1)",
                params![name, now],
            )?;
            Ok(PlaylistId(tx.last_insert_rowid()))
        })
    }

    pub fn rename_playlist(&self, id: PlaylistId, name: &str) -> Result<()> {
        self.write(|tx| {
            tx.execute("UPDATE playlists SET name = ? WHERE id = ?", params![name, id.0])
                .map(|_| ())
        })
    }

    pub fn set_cover(&self, id: PlaylistId, cover: Option<&str>) -> Result<()> {
        self.write(|tx| {
            tx.execute("UPDATE playlists SET cover = ? WHERE id = ?", params![cover, id.0])
                .map(|_| ())
        })
    }

    pub fn cover_of(&self, id: PlaylistId) -> Result<Option<String>> {
        self.read(|c| {
            let v = c
                .query_row("SELECT cover FROM playlists WHERE id = ?", [id.0], |r| r.get(0))
                .optional()?;
            Ok(v.flatten())
        })
    }

    pub fn playlist(&self, id: PlaylistId) -> Result<Option<Playlist>> {
        self.read(|c| {
            c.query_row(
                &format!("SELECT {PLAYLIST_COLS} FROM playlists WHERE id = ?"),
                [id.0],
                playlist_from_row,
            )
            .optional()
        })
    }

    pub fn set_name_style(&self, id: PlaylistId, style: &str) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "UPDATE playlists SET nameStyle = ?, nameShow = 'text' WHERE id = ?",
                params![style, id.0],
            )
            .map(|_| ())
        })
    }

    pub fn set_name_logo(&self, id: PlaylistId, file: Option<&str>) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "UPDATE playlists SET nameLogo = ?1, nameShow = CASE WHEN ?1 IS NULL THEN 'text' ELSE 'own' END WHERE id = ?2",
                params![file, id.0],
            )
            .map(|_| ())
        })
    }

    pub fn set_logo_tint(&self, id: PlaylistId, tint: bool) -> Result<()> {
        self.write(|tx| {
            tx.execute("UPDATE playlists SET logoTint = ? WHERE id = ?", params![tint, id.0])
                .map(|_| ())
        })
    }

    pub fn name_logo_of(&self, id: PlaylistId) -> Result<Option<String>> {
        self.read(|c| {
            let v = c
                .query_row("SELECT nameLogo FROM playlists WHERE id = ?", [id.0], |r| r.get(0))
                .optional()?;
            Ok(v.flatten())
        })
    }

    /// The rows in `playlist_songs` go with it (cascade).
    pub fn delete_playlist(&self, id: PlaylistId) -> Result<()> {
        self.write(|tx| tx.execute("DELETE FROM playlists WHERE id=?", [id.0]).map(|_| ()))
    }

    /// Appends at the end; a song already in the playlist stays where it is.
    pub fn add_to_playlist(&self, id: PlaylistId, song_id: &str, now: i64) -> Result<()> {
        self.write(|tx| add_to_playlist_in(tx, id, song_id, now))
    }

    pub fn set_playlist_order(&self, id: PlaylistId, song_ids: &[SongId]) -> Result<()> {
        self.write(|tx| set_playlist_order_in(tx, id, song_ids))
    }

    pub fn remove_from_playlist(&self, id: PlaylistId, song_id: &str) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "DELETE FROM playlist_songs WHERE playlistId = ? AND songId = ?",
                params![id.0, song_id],
            )
            .map(|_| ())
        })
    }

    pub fn playlist_song(&self, id: PlaylistId, song_id: &str) -> Result<Option<PlaylistSongRow>> {
        self.read(|c| {
            c.query_row(
                "SELECT * FROM playlist_songs WHERE playlistId = ? AND songId = ?",
                params![id.0, song_id],
                row_from_row,
            )
            .optional()
        })
    }

    /// Undo of a removal: the song returns to its old place and those below move down one.
    pub fn put_back(&self, row: &PlaylistSongRow) -> Result<()> {
        self.write(|tx| {
            let there = tx
                .query_row(
                    "SELECT 1 FROM playlist_songs WHERE playlistId = ? AND songId = ?",
                    params![row.playlist_id.0, row.song_id.0],
                    |_| Ok(()),
                )
                .optional()?;
            if there.is_none() {
                tx.execute(
                    "UPDATE playlist_songs SET position = position + 1 WHERE playlistId = ? AND position >= ?",
                    params![row.playlist_id.0, row.position],
                )?;
                tx.execute(
                    "INSERT OR IGNORE INTO playlist_songs (playlistId, songId, position, addedAt) VALUES (?, ?, ?, ?)",
                    params![row.playlist_id.0, row.song_id.0, row.position, row.added_at],
                )?;
            }
            Ok(())
        })
    }

    pub fn song_ids_in_playlists(&self) -> Result<HashSet<SongId>> {
        self.read(|c| {
            let mut st = c.prepare("SELECT DISTINCT songId FROM playlist_songs")?;
            st.query_map([], |r| r.get(0).map(SongId))?.collect()
        })
    }

    pub fn playlists_with(&self, song_id: &str) -> Result<Vec<PlaylistId>> {
        self.read(|c| {
            let mut st = c.prepare("SELECT playlistId FROM playlist_songs WHERE songId = ?")?;
            st.query_map([song_id], |r| r.get(0).map(PlaylistId))?.collect()
        })
    }

    pub fn playlists(&self) -> Result<Vec<PlaylistRow>> {
        self.read(|c| {
            let mut st = c.prepare(
                "SELECT p.id AS id, p.name AS name, \
                 (SELECT COUNT(*) FROM playlist_songs ps WHERE ps.playlistId = p.id) AS songCount, \
                 (SELECT COUNT(*) FROM playlist_songs ps JOIN songs s ON s.id = ps.songId WHERE ps.playlistId = p.id AND s.filePath IS NOT NULL) AS savedCount, \
                 p.cover AS cover, p.nameStyle AS nameStyle, p.nameLogo AS nameLogo, p.logoTint AS logoTint, p.nameShow AS nameShow, p.createdAt AS createdAt \
                 FROM playlists p ORDER BY p.id",
            )?;
            st.query_map([], |r| {
                Ok(PlaylistRow {
                    playlist: playlist_from_row(r)?,
                    song_count: r.get("songCount")?,
                    saved_count: r.get("savedCount")?,
                })
            })?
            .collect()
        })
    }

    pub fn all_playlists(&self) -> Result<Vec<Playlist>> {
        self.read(all_playlists_in)
    }

    pub fn all_playlist_songs(&self) -> Result<Vec<PlaylistSongRow>> {
        self.read(all_playlist_songs_in)
    }

    pub fn playlist_songs(&self, id: PlaylistId) -> Result<Vec<Song>> {
        self.songs_of(
            "SELECT s.* FROM songs s JOIN playlist_songs ps ON ps.songId = s.id WHERE ps.playlistId = ? ORDER BY ps.position",
            id,
        )
    }

    pub fn playlist_songs_newest_first(&self, id: PlaylistId) -> Result<Vec<Song>> {
        self.songs_of(
            "SELECT s.* FROM songs s JOIN playlist_songs ps ON ps.songId = s.id WHERE ps.playlistId = ? ORDER BY ps.addedAt DESC, ps.position DESC",
            id,
        )
    }

    pub fn cover_rows(&self) -> Result<Vec<(PlaylistId, Song)>> {
        self.read(|c| {
            let mut st = c.prepare(
                "SELECT ps.playlistId, s.* FROM playlist_songs ps JOIN songs s ON s.id = ps.songId ORDER BY ps.playlistId, ps.position",
            )?;
            st.query_map([], |r| Ok((PlaylistId(r.get("playlistId")?), song_from_row(r)?)))?
                .collect()
        })
    }

    fn songs_of(&self, sql: &str, id: PlaylistId) -> Result<Vec<Song>> {
        self.read(|c| c.prepare(sql)?.query_map([id.0], song_from_row)?.collect())
    }
}

pub(crate) fn add_to_playlist_in(c: &Connection, id: PlaylistId, song_id: &str, now: i64) -> rusqlite::Result<()> {
    c.execute(
        "INSERT OR IGNORE INTO playlist_songs (playlistId, songId, position, addedAt) SELECT ?1, ?2, COALESCE(MAX(position), -1) + 1, ?3 FROM playlist_songs WHERE playlistId = ?1",
        params![id.0, song_id, now],
    )
    .map(|_| ())
}

pub(crate) fn set_playlist_order_in(c: &Connection, id: PlaylistId, song_ids: &[SongId]) -> rusqlite::Result<()> {
    let mut st = c.prepare("UPDATE playlist_songs SET position = ? WHERE playlistId = ? AND songId = ?")?;
    for (i, s) in song_ids.iter().enumerate() {
        st.execute(params![i as i64, id.0, s.0])?;
    }
    Ok(())
}

pub(crate) fn all_playlists_in(c: &Connection) -> rusqlite::Result<Vec<Playlist>> {
    let mut st = c.prepare(&format!("SELECT {PLAYLIST_COLS} FROM playlists ORDER BY id"))?;
    st.query_map([], playlist_from_row)?.collect()
}

pub(crate) fn all_playlist_songs_in(c: &Connection) -> rusqlite::Result<Vec<PlaylistSongRow>> {
    let mut st = c.prepare("SELECT * FROM playlist_songs ORDER BY playlistId, position")?;
    st.query_map([], row_from_row)?.collect()
}
