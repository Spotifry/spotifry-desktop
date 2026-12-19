//! Merging a backup into this library: never overwrites newer data, and doing it twice changes nothing.

use super::Db;
use crate::{BackupFile, Result};
use model::PlaylistId;
use rusqlite::params;
use std::collections::{BTreeMap, VecDeque};

const HISTORY_KEEP: i64 = 20;

impl Db {
    /// One transaction. Returns this library's id for each of the backup's playlists, in order,
    /// and whether the merge made it.
    pub fn merge_backup(&self, b: &BackupFile) -> Result<Vec<(PlaylistId, bool)>> {
        self.write(|tx| {
            for s in &b.songs {
                tx.execute(
                    "INSERT OR IGNORE INTO songs (id,title,artist,durationSec,thumbnailUrl,savedAt,filePath,thumbPath) VALUES (?,?,?,?,?,NULL,NULL,NULL)",
                    params![s.id.0, s.title, s.artist, s.duration_sec, s.thumbnail_url],
                )?;
            }
            // the nth playlist of a name is the nth one here, so two with the same name stay two
            let mut here: BTreeMap<String, VecDeque<i64>> = BTreeMap::new();
            {
                let mut st = tx.prepare("SELECT name, id FROM playlists ORDER BY id")?;
                for r in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
                    let (n, id) = r?;
                    here.entry(n).or_default().push_back(id);
                }
            }
            let mut ids = Vec::new();
            for p in &b.playlists {
                let found = here.get_mut(&p.name).and_then(VecDeque::pop_front);
                let id = match found {
                    Some(id) => id,
                    None => {
                        tx.execute(
                            "INSERT INTO playlists (name, createdAt, nameStyle, logoTint, nameShow) VALUES (?,?,?,?,?)",
                            params![p.name, p.created_at, p.name_style, p.logo_tint, p.name_show],
                        )?;
                        tx.last_insert_rowid()
                    }
                };
                for s in &p.songs {
                    tx.execute(
                        "INSERT OR IGNORE INTO playlist_songs (playlistId, songId, position, addedAt) SELECT ?1, ?2, COALESCE(MAX(position), -1) + 1, ?3 FROM playlist_songs WHERE playlistId = ?1",
                        params![id, s.song_id, s.added_at],
                    )?;
                }
                ids.push((PlaylistId(id), found.is_none()));
            }
            for h in &b.history {
                tx.execute(
                    "INSERT OR IGNORE INTO history (songId, playedAt) VALUES (?,?)",
                    params![h.song_id.0, h.played_at],
                )?;
                tx.execute(
                    "UPDATE history SET playedAt = MAX(playedAt, ?) WHERE songId = ?",
                    params![h.played_at, h.song_id.0],
                )?;
            }
            tx.execute(
                "DELETE FROM history WHERE songId NOT IN (SELECT songId FROM history ORDER BY playedAt DESC LIMIT ?)",
                [HISTORY_KEEP],
            )?;
            // the larger count, not the sum: both devices may hold the same plays
            for p in &b.plays {
                tx.execute(
                    "INSERT OR IGNORE INTO plays (songId, count, lastPlayedAt) VALUES (?,?,?)",
                    params![p.song_id.0, p.count, p.last_played_at],
                )?;
                tx.execute(
                    "UPDATE plays SET count = MAX(count, ?), lastPlayedAt = MAX(lastPlayedAt, ?) WHERE songId = ?",
                    params![p.count, p.last_played_at, p.song_id.0],
                )?;
            }
            for l in &b.listens {
                tx.execute(
                    "INSERT OR IGNORE INTO listens (startedAt, songId, secondsHeard, skipped) VALUES (?,?,?,?)",
                    params![l.started_at, l.song_id.0, l.seconds_heard, l.skipped],
                )?;
            }
            // the note written last wins, here or in the backup
            for n in &b.notes {
                tx.execute(
                    "INSERT OR IGNORE INTO song_notes (songId, text, editedAt) VALUES (?,?,?)",
                    params![n.song_id.0, n.text, n.edited_at],
                )?;
                tx.execute(
                    "UPDATE song_notes SET text = ?, editedAt = ? WHERE songId = ? AND editedAt < ?",
                    params![n.text, n.edited_at, n.song_id.0, n.edited_at],
                )?;
            }
            Ok(ids)
        })
    }

    /// False when the playlist already has a cover: that one stays.
    pub fn set_cover_if_none(&self, id: PlaylistId, cover: &str) -> Result<bool> {
        self.claim("cover", id, cover)
    }

    /// False when the playlist already has a name logo: that one stays.
    pub fn set_name_logo_if_none(&self, id: PlaylistId, file: &str) -> Result<bool> {
        self.claim("nameLogo", id, file)
    }

    fn claim(&self, col: &str, id: PlaylistId, file: &str) -> Result<bool> {
        self.write(|tx| {
            tx.execute(
                &format!("UPDATE playlists SET {col} = ? WHERE id = ? AND {col} IS NULL"),
                params![file, id.0],
            )
            .map(|n| n > 0)
        })
    }
}
