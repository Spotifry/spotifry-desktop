//! The library side of the listener, and the one place that knows what `SyncView` shows.

use super::{PairProblem, SyncStatus, SyncView, key_id, peer};
use crate::services::now_ms;
use platform::sync::{KeyId, PairingState, SyncHost, SyncRefused};
use serde_json::{Value, json};
use std::sync::{Mutex, MutexGuard};
use store::{Changes, Loss, Plan, Store, StoreError};
use tokio::sync::watch;

struct Facts {
    /// `asking` and `status` in it are worked out from the rest.
    view: SyncView,
    /// Whether the port is open, or why not.
    door: SyncStatus,
    /// Syncs and dones running now.
    busy: usize,
    /// Why the last sync failed.
    trouble: Option<String>,
    asking: Vec<(KeyId, Loss)>,
    /// Sync may not write: a backup is being restored.
    stopped: bool,
}

pub(super) struct Host {
    store: Store,
    facts: Mutex<Facts>,
    shown: watch::Sender<SyncView>,
    /// Two phones sync one after the other, and unpairing waits for the sync that runs.
    turn: tokio::sync::Mutex<()>,
}

/// Counts as "Syncing" until it is dropped, a panic included.
struct Busy<'a>(&'a Host);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.change(|f| f.busy -= 1);
    }
}

impl Host {
    pub fn new(store: Store) -> (Host, watch::Receiver<SyncView>) {
        let (shown, view) = watch::channel(SyncView::default());
        let facts = Facts {
            view: SyncView::default(),
            door: SyncStatus::Off,
            busy: 0,
            trouble: None,
            asking: vec![],
            stopped: false,
        };
        let host = Host {
            store,
            facts: Mutex::new(facts),
            shown,
            turn: Default::default(),
        };
        (host, view)
    }

    fn facts(&self) -> MutexGuard<'_, Facts> {
        self.facts.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn change<T>(&self, change: impl FnOnce(&mut Facts) -> T) -> T {
        let mut f = self.facts();
        let out = change(&mut f);
        f.view.asking = f.asking.first().copied();
        f.view.status = match (&f.door, &f.trouble) {
            (SyncStatus::Listening, _) if f.busy > 0 => SyncStatus::Syncing,
            (SyncStatus::Listening, Some(why)) => SyncStatus::Failed(why.clone()),
            (door, _) => door.clone(),
        };
        self.shown.send_if_modified(|shown| {
            let changed = *shown != f.view;
            if changed {
                shown.clone_from(&f.view);
            }
            changed
        });
        out
    }

    /// Runs `work` off the async threads. A panic in it is an error.
    pub async fn with_store<T: Send + 'static, E: From<StoreError> + Send + 'static>(
        &self,
        work: impl FnOnce(Store) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E> {
        let store = self.store.clone();
        match tokio::task::spawn_blocking(move || work(store)).await {
            Ok(done) => done,
            Err(_) => Err(StoreError::Io(std::io::Error::other("a crash in this app")).into()),
        }
    }

    // what the desk tells

    pub fn set_door(&self, door: SyncStatus) {
        self.change(|f| {
            if f.door != door {
                match &door {
                    SyncStatus::PortTaken => log::warn!("sync: another program uses the port"),
                    SyncStatus::Failed(why) => log::warn!("{why}"),
                    _ => {}
                }
            }
            if door == SyncStatus::Off {
                f.trouble = None;
            }
            f.door = door;
        });
    }

    /// From here on the view is about `attempt`, and nothing of an earlier one is in it.
    pub fn start_pairing(&self, attempt: u64) {
        self.change(|f| {
            f.view.attempt = attempt;
            f.view.pairing = PairingState::Closed;
            (f.view.code, f.view.problem) = (None, None);
        });
    }

    pub fn set_pairing(&self, now: PairingState) {
        self.change(|f| {
            if !matches!(now, PairingState::Showing { .. }) {
                f.view.code = None;
            }
            f.view.pairing = now;
        });
    }

    /// `now` is the pairing the code belongs to; a phone can have used it already.
    pub fn show_code(&self, code: String, now: PairingState) {
        self.change(|f| {
            f.view.code = matches!(now, PairingState::Showing { .. }).then_some(code);
            f.view.pairing = now;
        });
    }

    pub fn set_problem(&self, problem: Option<PairProblem>) {
        self.change(|f| f.view.problem = problem);
    }

    pub fn needs_port(&self) -> bool {
        let f = self.facts();
        let pairing = matches!(
            f.view.pairing,
            PairingState::Showing { .. } | PairingState::Confirm { .. }
        );
        !f.stopped && (pairing || !f.view.phones.is_empty())
    }

    pub fn is_stopped(&self) -> bool {
        self.facts().stopped
    }

    pub fn set_stopped(&self, stopped: bool) {
        self.change(|f| f.stopped = stopped);
    }

    /// No sync or restore writes while this is held.
    pub async fn turn(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.turn.lock().await
    }

    /// `None` once sync is stopped, also for a phone that waited its turn meanwhile.
    async fn take_turn(&self) -> Option<tokio::sync::MutexGuard<'_, ()>> {
        let turn = self.turn().await;
        (!self.is_stopped()).then_some(turn)
    }

    // phones

    pub fn knows(&self, phone: &KeyId) -> bool {
        self.facts().view.phones.iter().any(|(id, ..)| id == phone)
    }

    /// Makes the list the one in the database. False if that can't be read; the list stays as it was.
    pub async fn read_phones(&self) -> bool {
        let peers = self
            .with_store(|s| s.sync_peers())
            .await
            .inspect_err(|e| log::warn!("sync: couldn't read the paired phones: {e}"));
        let Ok(peers) = peers else { return false };
        self.change(|f| {
            let phones = peers.into_iter();
            f.view.phones = phones
                .filter_map(|p| Some((key_id(&p.peer)?, p.name, p.last_at)))
                .collect();
        });
        true
    }

    /// Only the times: a phone that is being unpaired is still in the database.
    async fn read_times(&self) {
        let Ok(peers) = self.with_store(|s| s.sync_peers()).await else {
            return;
        };
        self.change(|f| {
            for (id, _, last) in &mut f.view.phones {
                if let Some(p) = peers.iter().find(|p| p.peer == peer(id)) {
                    *last = p.last_at;
                }
            }
        });
    }

    pub async fn add(&self, phone: KeyId, name: String) -> store::Result<()> {
        let called = name.clone();
        self.with_store(move |s| s.sync_add_peer(&peer(&phone), &called))
            .await?;
        self.change(|f| match f.view.phones.iter_mut().find(|(id, ..)| *id == phone) {
            Some(known) => known.1 = name,
            None => f.view.phones.push((phone, name, None)),
        });
        Ok(())
    }

    /// The phone is shut out at once; its rows go when no sync runs.
    pub async fn unpair(&self, phone: KeyId) {
        self.change(|f| {
            f.view.phones.retain(|(id, ..)| *id != phone);
            f.asking.retain(|(id, _)| *id != phone);
        });
        let _turn = self.turn.lock().await;
        let gone = self.with_store(move |s| s.sync_forget_peer(&peer(&phone))).await;
        self.change(|f| f.asking.retain(|(id, _)| *id != phone));
        if let Err(e) = gone {
            log::warn!("sync: couldn't remove the phone: {e}");
            // still paired after a restart, so it must stay in the list
            self.read_phones().await;
            self.change(|f| f.trouble = Some("The phone couldn't be removed. Try again.".into()));
        }
    }

    // syncs

    pub async fn answer_question(&self, phone: KeyId, remove: bool) {
        let shown = self.change(|f| {
            let shown = f.asking.first().is_some_and(|(id, _)| *id == phone);
            if shown {
                f.asking.remove(0);
            }
            shown
        });
        if !shown {
            return;
        }
        let _turn = self.turn.lock().await;
        let answered = self.with_store(move |s| {
            s.sync_answer_here(&peer(&phone), remove);
            store::Result::Ok(())
        });
        if let Err(e) = answered.await {
            log::warn!("sync: couldn't pass on the answer: {e}");
        }
        // a sync that already ran can have asked again meanwhile
        self.change(|f| f.asking.retain(|(id, _)| *id != phone));
    }

    fn start(&self) -> Busy<'_> {
        self.change(|f| f.busy += 1);
        Busy(self)
    }

    /// After a sync or a done: `question` is what it asks the user here.
    async fn finish(&self, phone: KeyId, question: Option<Loss>, failed: Option<&StoreError>) {
        self.read_times().await;
        self.change(|f| {
            match (question, f.asking.iter_mut().find(|(id, _)| *id == phone)) {
                (Some(loss), Some(open)) => open.1 = loss,
                (Some(loss), None) if f.view.phones.iter().any(|(id, ..)| *id == phone) => f.asking.push((phone, loss)),
                _ => f.asking.retain(|(id, _)| *id != phone),
            }
            // an overtaken sync is not worth a message: the phone starts again by itself
            if !matches!(failed, Some(StoreError::Sync(_))) {
                f.trouble = failed.map(|_| "The last sync didn't finish.".into());
            }
        });
        if let Some(e) = failed {
            log::warn!("sync failed: {e}");
        }
    }
}

/// The body of `/v1/sync`: the last sync's id, what the phone has to tell, and its user's answer.
type Request = (Option<String>, Changes, Option<(String, bool)>);

fn read(mut body: Value) -> Option<Request> {
    let id = serde_json::from_value(body["syncId"].take()).ok()?;
    let answer = match body["answer"].take() {
        Value::Null => None,
        a => Some((a["token"].as_str()?.to_string(), a["remove"].as_bool()?)),
    };
    let changes = serde_json::from_value(body).ok()?;
    Some((id, changes, answer))
}

/// `Plan` as the format has it.
fn write(plan: Plan) -> serde_json::Result<Value> {
    Ok(match plan {
        Plan::Same => json!({"state": "same"}),
        Plan::Restart => json!({"state": "restart"}),
        Plan::AskHere { .. } => json!({"state": "waiting"}),
        Plan::AskPhone { token, loss } => json!({
            "state": "ask", "token": token,
            "songs": loss.songs, "playlists": loss.playlists, "notes": loss.notes,
        }),
        Plan::Apply(r) => {
            let mut lists = serde_json::to_value(Changes {
                songs: r.songs,
                ..r.copy
            })?;
            json!({
                "state": "apply", "syncId": r.sync_id, "ops": r.ops,
                "copy": {"set": lists["set"].take(), "gone": lists["gone"].take()},
                "assign": r.assign, "songs": lists["songs"].take(), "want": r.want,
            })
        }
    })
}

#[async_trait::async_trait]
impl SyncHost for Host {
    fn is_paired(&self, phone: &KeyId) -> bool {
        self.knows(phone)
    }

    async fn hello(&self, phone: KeyId) -> Value {
        let news = self.with_store(move |s| s.sync_news(&peer(&phone))).await;
        // unsure means yes: a sync finds out
        let (id, changed) = news.unwrap_or_else(|e| {
            log::warn!("sync: couldn't look for news: {e}");
            (None, true)
        });
        json!({"v": 1, "syncId": id, "changed": changed})
    }

    async fn sync(&self, phone: KeyId, body: Value) -> Result<Value, SyncRefused> {
        let _turn = self.take_turn().await.ok_or(SyncRefused::Failed)?;
        let _busy = self.start();
        let done = self.with_store(move |s| {
            let (id, changes, answer) = read(body).ok_or(StoreError::SyncMessage)?;
            let plan = s.sync_plan(&peer(&phone), id.as_deref(), changes, answer, now_ms())?;
            let question = match &plan {
                Plan::AskHere { loss } => Some(*loss),
                _ => None,
            };
            let reply = write(plan).map_err(std::io::Error::other)?;
            store::Result::Ok((reply, question))
        });
        let done = done.await;
        self.finish(phone, done.as_ref().ok().and_then(|(_, q)| *q), done.as_ref().err())
            .await;
        done.map(|(reply, _)| reply).map_err(|e| match e {
            StoreError::SyncMessage => SyncRefused::BadMessage,
            _ => SyncRefused::Failed,
        })
    }

    async fn done(&self, phone: KeyId, sync_id: String) -> bool {
        let Some(_turn) = self.take_turn().await else {
            return false;
        };
        let _busy = self.start();
        let done = self
            .with_store(move |s| s.sync_done(&peer(&phone), &sync_id, now_ms()))
            .await;
        self.finish(phone, None, done.as_ref().err()).await;
        done.is_ok()
    }

    async fn picture(&self, hash: String) -> Option<Vec<u8>> {
        self.with_store(move |s| store::Result::Ok(s.sync_picture(&hash)))
            .await
            .ok()?
    }

    async fn keep_picture(&self, hash: String, bytes: Vec<u8>) -> bool {
        let Some(_turn) = self.take_turn().await else {
            return false;
        };
        let kept = self.with_store(move |s| s.sync_keep_picture(&hash, &bytes)).await;
        kept.inspect_err(|e| log::warn!("sync: refused a picture: {e}")).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Duration;

    #[tokio::test]
    async fn phones_take_turns() {
        let store = Store::in_memory();
        store.sync_add_peer(&peer(&[2; 32]), "two").unwrap();
        let host = Arc::new(Host::new(store).0);
        let first = host.turn.lock().await;
        let (sync, done, kept) = (host.clone(), host.clone(), host.clone());
        let mut waiting = tokio::task::JoinSet::new();
        waiting.spawn(async move { sync.sync([2; 32], json!({"v": 1})).await.is_ok() });
        waiting.spawn(async move { done.done([2; 32], "x".into()).await });
        waiting.spawn(async move { kept.keep_picture("x".into(), vec![]).await });
        let early = tokio::time::timeout(Duration::from_millis(200), waiting.join_next()).await;
        assert!(early.is_err());
        drop(first);
        assert!(waiting.join_all().await.contains(&true));
    }
}
