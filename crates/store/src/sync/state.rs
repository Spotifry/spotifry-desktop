//! What the app asks about sync between two syncs: who is paired, whether there is news, and whose rows these are.

use super::items::{PictureStates, file_state};
use super::{Items, Library, STAMP, differences, sync_copy_in};
use crate::{Result, Store};
use rusqlite::Connection;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// A device this one syncs with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncPeer {
    pub peer: String,
    pub name: String,
    pub last_at: Option<i64>,
}

/// The copy from the last sync, the library now, and each playlist's number of `local:` songs back then.
type Compared = (Items, Library, BTreeMap<String, u32>);

/// What each phone's last check that found nothing had seen.
pub(crate) type NoNews = Arc<Mutex<BTreeMap<String, Quiet>>>;

/// While all of this is as it was, a check would find nothing again.
pub(crate) struct Quiet {
    counters: Counters,
    /// Looked at directly, as no counter knows about a changed file.
    pictures: PictureStates,
    id: String,
}

/// The database's writes, then the changes to the settings and the trims.
type Counters = ((i64, i64), u64, u64);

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
        // read before the library, so a change made meanwhile counts as new next time
        let counters = (
            self.db.writes()?,
            *self.prefs.changes().borrow(),
            *self.trims.changes().borrow(),
        );
        let no_news = || self.no_news.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(quiet) = no_news().get(peer)
            && quiet.counters == counters
            && quiet.pictures.iter().all(|(file, state)| file_state(file) == *state)
        {
            return Ok((Some(quiet.id.clone()), false));
        }
        let id = self.finished_sync(peer, &self.sync_peer(peer)?);
        let unfinished: bool = self.db.read(|c| {
            let sql = "SELECT EXISTS (SELECT 1 FROM sync_todo) \
                       OR EXISTS (SELECT 1 FROM sync_peers WHERE peer = ? AND pending IS NOT NULL)";
            c.query_row(sql, [peer], |r| r.get(0))
        })?;
        let id = match id {
            Some(id) if !unfinished => id,
            id => return Ok((id, true)),
        };
        let pictures = self.cache_pictures()?;
        let (copy, library, local_before) = self.db.snapshot(|c| self.compared_in(c, peer))?;
        // compared after the lock is let go, so the app can use the database meanwhile
        let mut news = differences(&copy, &library, &local_before);
        news.keep.retain(|uid| !uid.starts_with("new:"));
        let changed = news != super::Changes::default();
        if !changed {
            let quiet = Quiet {
                counters,
                pictures,
                id: id.clone(),
            };
            no_news().insert(peer.to_string(), quiet);
        }
        Ok((Some(id), changed))
    }

    /// The same rules as for `library_in`.
    pub(super) fn compared_in(&self, c: &Connection, peer: &str) -> rusqlite::Result<Compared> {
        let local_before = c
            .prepare("SELECT uid, count FROM sync_local WHERE peer = ?")?
            .query_map([peer], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let copy = sync_copy_in(c, peer)?;
        let library = self.library_in(c, peer, &copy)?;
        Ok((copy, library, local_before))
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

#[cfg(test)]
mod tests {
    use crate::Store;

    #[test]
    fn an_idle_check_does_not_read_the_library() {
        let s = Store::in_memory();
        s.sync_add_peer("p", "Pixel").unwrap();
        s.start_over("p").unwrap();
        s.db.write_quietly(|tx| tx.execute("UPDATE sync_peers SET syncId = 'one'", []).map(|_| ()))
            .unwrap();
        assert_eq!(s.sync_news("p").unwrap(), (Some("one".into()), false));
        // from here on reading the library fails
        s.db.read(|c| c.execute_batch("DROP TABLE plays")).unwrap();
        assert!(s.sync_library("p").is_err());
        let counted = s.db.writes().unwrap();
        s.no_news.lock().unwrap().get_mut("p").unwrap().counters.0 = counted;
        assert_eq!(s.sync_news("p").unwrap(), (Some("one".into()), false));
        s.trims.edit().put_string("x", Some("1,2")).commit().unwrap();
        assert!(s.sync_news("p").is_err());
    }
}
