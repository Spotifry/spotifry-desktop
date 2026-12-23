//! What the app asks about sync between two syncs: who is paired, whether there is news, and whose rows these are.

use super::{Items, Library, STAMP, differences, sync_copy_in};
use crate::{Result, Store};
use rusqlite::Connection;
use std::collections::BTreeMap;

/// A device this one syncs with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncPeer {
    pub peer: String,
    pub name: String,
    pub last_at: Option<i64>,
}

/// The copy from the last sync, the library now, and each playlist's number of `local:` songs back then.
type Compared = (Items, Library, BTreeMap<String, u32>);

impl Store {
    /// In the order they were paired.
    pub fn sync_peers(&self) -> Result<Vec<SyncPeer>> {
        self.db.read(|c| {
            c.prepare("SELECT peer, name, lastAt FROM sync_peers ORDER BY rowid")?
                .query_map([], |r| {
                    Ok(SyncPeer {
                        peer: r.get(0)?,
                        name: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        last_at: r.get(2)?,
                    })
                })?
                .collect()
        })
    }

    /// The last finished sync, unless a file it covers was lost since, and whether this device has anything to tell or
    /// to finish.
    pub fn sync_news(&self, peer: &str) -> Result<(Option<String>, bool)> {
        let id = self.finished_sync(peer, &self.sync_peer(peer)?);
        let unfinished: bool = self.db.read(|c| {
            let sql = "SELECT EXISTS (SELECT 1 FROM sync_todo) \
                       OR EXISTS (SELECT 1 FROM sync_peers WHERE peer = ? AND pending IS NOT NULL)";
            c.query_row(sql, [peer], |r| r.get(0))
        })?;
        if id.is_none() || unfinished {
            return Ok((id, true));
        }
        self.cache_pictures()?;
        let (copy, library, local_before) = self.db.snapshot(|c| self.compared_in(c, peer))?;
        // compared after the lock is let go, so the app can use the database meanwhile
        let mut news = differences(&copy, &library, &local_before);
        news.keep.retain(|uid| !uid.starts_with("new:"));
        Ok((id, news != super::Changes::default()))
    }

    /// The same rules as for `library_in`.
    pub(super) fn compared_in(&self, c: &Connection, peer: &str) -> rusqlite::Result<Compared> {
        let local_before = c
            .prepare("SELECT uid, count FROM sync_local WHERE peer = ?")?
            .query_map([peer], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok((sync_copy_in(c, peer)?, self.library_in(c, peer)?, local_before))
    }

    /// Call before any sync with this device's key id. Rows made under another key are for pairings that are dead, so
    /// they all go, the clear marker included.
    pub fn sync_use_key(&self, id: &str) -> Result<()> {
        let mut questions = self.questions();
        let same: bool = self.db.read(|c| {
            c.query_row("SELECT EXISTS (SELECT 1 FROM sync_key WHERE id = ?)", [id], |r| {
                r.get(0)
            })
        })?;
        if same {
            return Ok(());
        }
        // these changes are already in the library's half, so they belong to this device now
        self.finish_leftovers()?;
        for p in self.all_pending()? {
            self.drop_pictures(&p);
        }
        questions.clear();
        for f in [&self.prefs, &self.trims] {
            f.update(|map| map.retain(|k, _| !k.starts_with(STAMP)))?;
        }
        self.db.write_quietly(|tx| {
            for t in [
                "sync_peers",
                "sync_copy",
                "sync_playlists",
                "sync_local",
                "sync_todo",
                "sync_cleared",
                "sync_key",
            ] {
                tx.execute(&format!("DELETE FROM {t}"), [])?;
            }
            tx.execute("INSERT INTO sync_key (id) VALUES (?)", [id]).map(|_| ())
        })?;
        self.clean_staged()
    }
}
