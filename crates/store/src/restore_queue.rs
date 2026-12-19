//! Songs a restore found on the other device, waiting to be saved here.
//! One typed key, `restore_pending`: song ids joined by `\n`.

use crate::{Db, PrefsFile, Result};
use model::{Song, SongId};
use std::sync::Arc;
use tokio::sync::watch;

const KEY: &str = "restore_pending";
const MAX_FAILS_IN_A_ROW: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreStatus {
    Idle,
    Running,
    NeedsWifi,
    Failed(u32),
}

#[derive(Clone)]
pub struct RestoreQueue {
    prefs: PrefsFile,
    status: Arc<watch::Sender<RestoreStatus>>,
}

impl RestoreQueue {
    pub fn new(p: PrefsFile) -> RestoreQueue {
        RestoreQueue {
            prefs: p,
            status: Arc::new(watch::channel(RestoreStatus::Idle).0),
        }
    }

    /// Running while `run` walks the list, then how it ended; Idle before the first run.
    pub fn status(&self) -> watch::Receiver<RestoreStatus> {
        self.status.subscribe()
    }

    pub fn ids(&self) -> Vec<SongId> {
        self.prefs
            .get_string(KEY)
            .unwrap_or_default()
            .split('\n')
            .filter(|s| !s.is_empty())
            .map(|s| SongId(s.to_string()))
            .collect()
    }

    fn write(&self, ids: &[SongId]) -> Result<()> {
        let joined = ids.iter().map(|i| i.0.as_str()).collect::<Vec<_>>().join("\n");
        self.prefs.edit().put_string(KEY, Some(&joined)).commit()
    }

    /// Keeps order, skips ids already waiting.
    pub fn add(&self, ids: &[SongId]) -> Result<()> {
        let mut all = self.ids();
        for id in ids {
            if !all.contains(id) {
                all.push(id.clone());
            }
        }
        self.write(&all)
    }

    pub fn forget(&self) {
        if let Err(e) = self.prefs.edit().remove(KEY).commit() {
            log::warn!("could not clear the restore list: {e}");
        }
    }

    fn drop_id(&self, id: &SongId) {
        let rest: Vec<SongId> = self.ids().into_iter().filter(|i| i != id).collect();
        if let Err(e) = self.write(&rest) {
            log::warn!("could not update the restore list: {e}");
        }
    }

    /// Walks the waiting ids in order; stops after 3 failures in a row.
    pub async fn run(
        &self,
        db: &Db,
        save: impl AsyncFn(Song),
        wifi_only: bool,
        metered: impl Fn() -> bool,
    ) -> RestoreStatus {
        self.status.send_replace(RestoreStatus::Running);
        let end = self.walk(db, save, wifi_only, metered).await;
        self.status.send_replace(end);
        end
    }

    async fn walk(
        &self,
        db: &Db,
        save: impl AsyncFn(Song),
        wifi_only: bool,
        metered: impl Fn() -> bool,
    ) -> RestoreStatus {
        let (mut streak, mut fails) = (0, 0);
        for id in self.ids() {
            if wifi_only && metered() {
                return RestoreStatus::NeedsWifi;
            }
            let saved = |db: &Db| matches!(db.song(&id.0), Ok(Some(s)) if s.file_path.is_some());
            match db.song(&id.0) {
                Ok(Some(song)) if song.file_path.is_none() => save(song).await,
                Ok(_) => {
                    self.drop_id(&id);
                    continue;
                }
                Err(e) => {
                    log::warn!("restore could not read {}: {e}", id.0);
                    continue;
                }
            }
            if saved(db) {
                self.drop_id(&id);
                streak = 0;
            } else {
                fails += 1;
                streak += 1;
                if streak >= MAX_FAILS_IN_A_ROW {
                    return RestoreStatus::Failed(fails);
                }
            }
        }
        if fails > 0 {
            RestoreStatus::Failed(fails)
        } else {
            RestoreStatus::Idle
        }
    }
}
