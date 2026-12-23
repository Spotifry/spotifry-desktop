//! History, play counts, listens, notes, years and related songs.

use super::songs::song_from_row;
use super::{Db, HistoryEntry, Listen, ListenRow, ListenWrite, PlayCount, Related, SongNote, SongYear};
use crate::Result;
use model::{Song, SongId};
use rusqlite::{Connection, Row, params, params_from_iter};
use std::collections::HashMap;
use std::sync::mpsc;

/// A song counts as listened to after this long.
pub const LISTEN_MS: u64 = 30_000;
pub const LISTEN_SEC: u32 = 30;

const HISTORY_KEEP: i64 = 20;

fn listen_row(r: &Row) -> rusqlite::Result<ListenRow> {
    let song = match r.get::<_, Option<String>>("id")? {
        Some(_) => Some(song_from_row(r)?),
        None => None,
    };
    Ok(ListenRow {
        started_at: r.get("startedAt")?,
        song_id: SongId(r.get("songId")?),
        seconds_heard: r.get("secondsHeard")?,
        skipped: r.get("skipped")?,
        song,
    })
}

impl Db {
    // history, plays

    pub fn record_played(&self, s: &Song, now: i64) -> Result<()> {
        self.upsert_song(s)?;
        self.write(|tx| {
            tx.execute(
                "INSERT OR REPLACE INTO history (songId, playedAt) VALUES (?, ?)",
                params![s.id.0, now],
            )?;
            trim_history_in(tx)
        })
    }

    pub fn recent(&self) -> Result<Vec<Song>> {
        self.read(|c| {
            c.prepare("SELECT s.* FROM songs s JOIN history h ON h.songId = s.id ORDER BY h.playedAt DESC")?
                .query_map([], song_from_row)?
                .collect()
        })
    }

    pub fn all_history(&self) -> Result<Vec<HistoryEntry>> {
        self.read(all_history_in)
    }

    pub fn count_play(&self, song_id: &str, at: i64) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "INSERT OR IGNORE INTO plays (songId, count, lastPlayedAt) VALUES (?, 0, ?)",
                params![song_id, at],
            )?;
            tx.execute(
                "UPDATE plays SET count = count + 1, lastPlayedAt = ? WHERE songId = ?",
                params![at, song_id],
            )
            .map(|_| ())
        })
    }

    pub fn play_counts(&self, ids: &[SongId]) -> Result<HashMap<SongId, u32>> {
        self.read(|c| {
            let mut out = HashMap::new();
            for chunk in ids.chunks(500) {
                let marks = vec!["?"; chunk.len()].join(",");
                let mut st = c.prepare(&format!(
                    "SELECT songId, count FROM plays WHERE songId IN ({marks}) AND count > 0"
                ))?;
                for row in st.query_map(params_from_iter(chunk.iter().map(|i| &i.0)), |r| {
                    Ok((SongId(r.get(0)?), r.get(1)?))
                })? {
                    let (id, n) = row?;
                    out.insert(id, n);
                }
            }
            Ok(out)
        })
    }

    pub fn played_since(&self, since: i64) -> Result<Vec<SongId>> {
        self.read(|c| {
            c.prepare("SELECT songId FROM plays WHERE lastPlayedAt >= ?")?
                .query_map([since], |r| r.get(0).map(SongId))?
                .collect()
        })
    }

    /// The songs played most, each with its play count.
    pub fn most_played(&self, limit: u32) -> Result<Vec<(Song, u32)>> {
        self.read(|c| {
            c.prepare(
                "SELECT s.*, p.count AS playCount FROM songs s JOIN plays p ON p.songId = s.id ORDER BY p.count DESC, p.lastPlayedAt DESC LIMIT ?",
            )?
            .query_map([limit], |r| Ok((song_from_row(r)?, r.get("playCount")?)))?
            .collect()
        })
    }

    pub fn all_plays(&self) -> Result<Vec<PlayCount>> {
        self.read(all_plays_in)
    }

    /// Clears history, play counts and listens together.
    pub fn clear_listening(&self) -> Result<()> {
        self.write(|tx| {
            for t in ["history", "plays", "listens"] {
                tx.execute(&format!("DELETE FROM {t}"), [])?;
            }
            // a new marker tells sync about the clear, even when the same songs are played again
            tx.execute("DELETE FROM sync_cleared", [])?;
            tx.execute(
                "INSERT INTO sync_cleared VALUES (lower(hex(randomblob(16))), CAST(unixepoch('subsec') * 1000 AS INTEGER))",
                [],
            )?;
            Ok(())
        })
    }

    // listens

    pub fn insert_listen(&self, l: &Listen) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "INSERT OR IGNORE INTO listens (startedAt, songId, secondsHeard, skipped) VALUES (?,?,?,?)",
                params![l.started_at, l.song_id.0, l.seconds_heard, l.skipped],
            )
            .map(|_| ())
        })
    }

    /// Update only: after Clear, the rest of a playing song is not brought back.
    pub fn update_listen(&self, started_at: i64, seconds: u32, skipped: bool) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "UPDATE listens SET secondsHeard = ?, skipped = ? WHERE startedAt = ?",
                params![seconds, skipped, started_at],
            )
            .map(|_| ())
        })
    }

    pub fn listen_play_counts(&self) -> Result<Vec<(SongId, u32)>> {
        self.read(|c| {
            c.prepare(
                "SELECT l.songId, COUNT(*) FROM listens l JOIN songs s ON s.id = l.songId WHERE l.secondsHeard >= 30 GROUP BY l.songId",
            )?
            .query_map([], |r| Ok((SongId(r.get(0)?), r.get(1)?)))?
            .collect()
        })
    }

    pub fn all_listens(&self) -> Result<Vec<ListenRow>> {
        self.listen_rows("", [])
    }

    pub fn listens_since(&self, since: i64) -> Result<Vec<ListenRow>> {
        self.listen_rows("WHERE l.startedAt >= ?", [since])
    }

    fn listen_rows<P: rusqlite::Params>(&self, filter: &str, p: P) -> Result<Vec<ListenRow>> {
        self.read(|c| {
            c.prepare(&format!(
                "SELECT l.startedAt, l.songId, l.secondsHeard, l.skipped, s.* FROM listens l LEFT JOIN songs s ON s.id = l.songId {filter} ORDER BY l.startedAt"
            ))?
            .query_map(p, listen_row)?
            .collect()
        })
    }

    pub fn plain_listens(&self) -> Result<Vec<Listen>> {
        self.read(plain_listens_in)
    }

    pub fn any_listens(&self) -> Result<bool> {
        self.read(|c| c.query_row("SELECT EXISTS(SELECT 1 FROM listens)", [], |r| r.get(0)))
    }

    pub fn listen_count(&self) -> Result<u64> {
        self.read(|c| c.query_row("SELECT COUNT(*) FROM listens", [], |r| r.get::<_, i64>(0)))
            .map(|n| n as u64)
    }

    // notes, years, related

    pub fn put_note(&self, n: &SongNote) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "INSERT OR REPLACE INTO song_notes (songId, text, editedAt) VALUES (?,?,?)",
                params![n.song_id.0, n.text, n.edited_at],
            )
            .map(|_| ())
        })
    }

    pub fn delete_note(&self, song_id: &str) -> Result<()> {
        self.write(|tx| {
            tx.execute("DELETE FROM song_notes WHERE songId = ?", [song_id])
                .map(|_| ())
        })
    }

    pub fn note(&self, song_id: &str) -> Result<Option<String>> {
        self.read(|c| {
            let mut st = c.prepare("SELECT text FROM song_notes WHERE songId = ?")?;
            st.query_map([song_id], |r| r.get(0))?.next().transpose()
        })
    }

    pub fn all_notes(&self) -> Result<Vec<SongNote>> {
        self.read(all_notes_in)
    }

    pub fn put_year(&self, y: &SongYear) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "INSERT OR REPLACE INTO song_years (songId, year, checkedAt) VALUES (?,?,?)",
                params![y.song_id.0, y.year, y.checked_at],
            )
            .map(|_| ())
        })
    }

    pub fn all_years(&self) -> Result<Vec<SongYear>> {
        self.read(|c| {
            c.prepare("SELECT songId, year, checkedAt FROM song_years")?
                .query_map([], |r| {
                    Ok(SongYear {
                        song_id: SongId(r.get(0)?),
                        year: r.get(1)?,
                        checked_at: r.get(2)?,
                    })
                })?
                .collect()
        })
    }

    pub fn related_for(&self, seed_id: &str) -> Result<Vec<Related>> {
        self.read(|c| {
            c.prepare("SELECT seedId, songId, position, fetchedAt FROM related WHERE seedId = ? ORDER BY position")?
                .query_map([seed_id], |r| {
                    Ok(Related {
                        seed_id: SongId(r.get(0)?),
                        song_id: SongId(r.get(1)?),
                        position: r.get(2)?,
                        fetched_at: r.get(3)?,
                    })
                })?
                .collect()
        })
    }

    pub fn replace_related(&self, seed_id: &str, rows: &[Related]) -> Result<()> {
        self.write(|tx| {
            tx.execute("DELETE FROM related WHERE seedId = ?", [seed_id])?;
            for r in rows {
                tx.execute(
                    "INSERT OR REPLACE INTO related (seedId, songId, position, fetchedAt) VALUES (?,?,?,?)",
                    params![r.seed_id.0, r.song_id.0, r.position, r.fetched_at],
                )?;
            }
            Ok(())
        })
    }
}

/// Writes listens on its own thread so the player never waits on the disk.
#[derive(Clone)]
pub struct ListenLog {
    tx: mpsc::Sender<ListenWrite>,
}

impl ListenLog {
    pub fn start(db: Db) -> ListenLog {
        let (tx, rx) = mpsc::channel::<ListenWrite>();
        let spawned = std::thread::Builder::new().name("listen-log".into()).spawn(move || {
            for w in rx {
                let done = match w {
                    ListenWrite::New(l) => db.insert_listen(&l),
                    ListenWrite::Heard {
                        started_at,
                        seconds,
                        skipped,
                    } => db.update_listen(started_at, seconds, skipped),
                };
                if let Err(e) = done {
                    log::warn!("ListenLog: couldn't write: {e}");
                }
            }
        });
        if let Err(e) = spawned {
            log::warn!("ListenLog: couldn't start: {e}");
        }
        ListenLog { tx }
    }

    pub fn write(&self, w: ListenWrite) {
        let _ = self.tx.send(w);
    }
}

/// Keeps the newest rows.
pub(crate) fn trim_history_in(c: &Connection) -> rusqlite::Result<()> {
    c.execute(
        "DELETE FROM history WHERE songId NOT IN (SELECT songId FROM history ORDER BY playedAt DESC LIMIT ?)",
        [HISTORY_KEEP],
    )
    .map(|_| ())
}

pub(crate) fn all_history_in(c: &Connection) -> rusqlite::Result<Vec<HistoryEntry>> {
    c.prepare("SELECT songId, playedAt FROM history")?
        .query_map([], |r| {
            Ok(HistoryEntry {
                song_id: SongId(r.get(0)?),
                played_at: r.get(1)?,
            })
        })?
        .collect()
}

/// `None` for a damaged count. Android stores these as 32-bit numbers.
pub(crate) fn usable_count(n: i64) -> Option<u32> {
    i32::try_from(n).ok()?.try_into().ok()
}

/// Leaves out rows with a damaged count.
pub(crate) fn all_plays_in(c: &Connection) -> rusqlite::Result<Vec<PlayCount>> {
    c.prepare("SELECT songId, count, lastPlayedAt FROM plays")?
        .query_map([], |r| {
            let Some(count) = usable_count(r.get(1)?) else {
                return Ok(None);
            };
            Ok(Some(PlayCount {
                song_id: SongId(r.get(0)?),
                count,
                last_played_at: r.get(2)?,
            }))
        })?
        .filter_map(|row| row.transpose())
        .collect()
}

/// Leaves out rows with a damaged length.
pub(crate) fn plain_listens_in(c: &Connection) -> rusqlite::Result<Vec<Listen>> {
    c.prepare("SELECT startedAt, songId, secondsHeard, skipped FROM listens ORDER BY startedAt")?
        .query_map([], |r| {
            let Some(seconds_heard) = usable_count(r.get(2)?) else {
                return Ok(None);
            };
            Ok(Some(Listen {
                started_at: r.get(0)?,
                song_id: SongId(r.get(1)?),
                seconds_heard,
                skipped: r.get(3)?,
            }))
        })?
        .filter_map(|row| row.transpose())
        .collect()
}

pub(crate) fn all_notes_in(c: &Connection) -> rusqlite::Result<Vec<SongNote>> {
    c.prepare("SELECT songId, text, editedAt FROM song_notes")?
        .query_map([], |r| {
            Ok(SongNote {
                song_id: SongId(r.get(0)?),
                text: r.get(1)?,
                edited_at: r.get(2)?,
            })
        })?
        .collect()
}
