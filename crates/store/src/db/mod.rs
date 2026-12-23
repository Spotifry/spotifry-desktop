//! `music.db`, the Room version 9 file the Kotlin app also reads.

pub(crate) mod history;
mod merge;
pub(crate) mod playlists;
mod rows;
pub mod schema;
pub(crate) mod songs;

use crate::{Result, StoreError};
use rusqlite::{Connection, OpenFlags, Transaction};
use std::path::Path;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

pub use history::{LISTEN_MS, LISTEN_SEC, ListenLog};
pub use rows::*;

pub const DB_VERSION: i64 = 9;
pub const ROOM_HASH: &str = "e39eca44a3c6a9fb9257b67c7a0af7ed";
pub const LOCAL_PREFIX: &str = "local:";

/// An id becomes a file name, so it may never reach outside the songs folder.
pub fn is_path_safe_id(id: &str) -> bool {
    !id.trim().is_empty() && !id.chars().any(|c| matches!(c, '/' | '\\' | ':') || c < ' ') && !id.contains("..")
}

#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
    changes: Arc<watch::Sender<u64>>,
}

impl Db {
    pub fn open(path: &Path) -> Result<Db> {
        if path.exists() {
            let ro = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            let v = user_version(&ro)?;
            drop(ro);
            if v > DB_VERSION {
                return Err(StoreError::NewerDatabase(v));
            }
        }
        Self::prepare(Connection::open(path)?, true)
    }

    pub fn open_in_memory() -> Db {
        Self::prepare(Connection::open_in_memory().expect("in-memory sqlite"), false).expect("new in-memory db")
    }

    fn prepare(mut conn: Connection, wal: bool) -> Result<Db> {
        conn.pragma_update(None, "foreign_keys", true)?;
        let v = user_version(&conn)?;
        if v <= 0 {
            if wal {
                conn.pragma_update(None, "journal_mode", "WAL")?;
            }
            let tx = conn.transaction()?;
            for sql in schema::CREATE_V9.iter().chain(&schema::ROOM_SETUP) {
                tx.execute_batch(sql)?;
            }
            tx.pragma_update(None, "user_version", DB_VERSION)?;
            tx.commit()?;
        } else if v < DB_VERSION {
            let tx = conn.transaction()?;
            for (_, sql) in schema::STEPS.iter().filter(|(from, _)| *from >= v) {
                for s in sql.iter() {
                    tx.execute_batch(s)?;
                }
            }
            for s in &schema::ROOM_SETUP {
                tx.execute_batch(s)?;
            }
            tx.pragma_update(None, "user_version", DB_VERSION)?;
            tx.commit()?;
        }
        conn.execute_batch(crate::sync::TABLES)?;
        Ok(Db {
            conn: Arc::new(Mutex::new(conn)),
            changes: Arc::new(watch::channel(0).0),
        })
    }

    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// Runs `f` in one transaction and tells watchers once it has committed.
    pub(crate) fn write<T>(&self, f: impl FnOnce(&Transaction) -> rusqlite::Result<T>) -> Result<T> {
        let out = self.write_quietly(f)?;
        self.changes.send_modify(|n| *n += 1);
        Ok(out)
    }

    /// For sync's own tables: watchers start a sync, so telling them here would never end.
    pub(crate) fn write_quietly<T>(&self, f: impl FnOnce(&Transaction) -> rusqlite::Result<T>) -> Result<T> {
        let mut c = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = c.transaction()?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    pub(crate) fn read<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T> {
        let c = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(f(&c)?)
    }

    /// Changes with every write, whichever connection made it: the first number counts this connection's rows, the
    /// second changes when another one commits.
    pub(crate) fn writes(&self) -> Result<(i64, i64)> {
        self.read(|c| {
            let own = c.query_row("SELECT total_changes()", [], |r| r.get(0))?;
            Ok((own, c.pragma_query_value(None, "data_version", |r| r.get(0))?))
        })
    }

    /// Like `read`, in one transaction, so no edit lands between two queries of `f`.
    pub(crate) fn snapshot<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T> {
        self.read(|c| f(&*c.unchecked_transaction()?))
    }
}

fn user_version(c: &Connection) -> rusqlite::Result<i64> {
    c.pragma_query_value(None, "user_version", |r| r.get(0))
}

#[cfg(test)]
mod tests {
    #[test]
    fn foreign_keys_are_on() {
        let db = super::Db::open_in_memory();
        let on: i64 = db
            .read(|c| c.pragma_query_value(None, "foreign_keys", |r| r.get(0)))
            .unwrap();
        assert_eq!(on, 1);
    }
}
