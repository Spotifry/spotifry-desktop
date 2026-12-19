//! The one live player card in the chat: posted, kept up to date by editing it, retired when a new one is posted,
//! ended when the bot leaves.

use super::{BotError, BotPlayer, Card, moved_card, player_card, stopped_card};
use crate::{BoxFut, NowPlaying};
use model::SongId;
use std::sync::{Arc, Mutex as StdMutex, RwLock};
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

/// Where the cards go: the real one is Discord, tests use their own.
pub trait ChatOut: Send + Sync {
    /// Posts `card` in a channel; the new message's id.
    fn post(&self, channel: &str, card: &Card) -> BoxFut<Result<String, BotError>>;
    /// `Ok(false)` when the message is gone (someone deleted it).
    fn edit(&self, channel: &str, message: &str, card: &Card) -> BoxFut<Result<bool, BotError>>;
}

type Info = Arc<dyn Fn() -> Option<(String, u32)> + Send + Sync>;
type AddedBy = Arc<dyn Fn(&SongId) -> Option<String> + Send + Sync>;

#[derive(Default)]
struct Held {
    /// (channel, message) of the card in the chat.
    card: Option<(String, String)>,
    /// The channel of a card someone deleted: the next change posts a new one there.
    lost_in: Option<String>,
}

struct Inner {
    out: Arc<dyn ChatOut>,
    player: Arc<dyn BotPlayer>,
    info: Info,
    added_by: AddedBy,
    held: Mutex<Held>,
    // a copy of the message id, read without waiting: a button press asks while a post may be under way
    live_id: RwLock<Option<String>>,
    live_flag: RwLock<bool>,
}

pub struct CardKeeper {
    inner: Arc<Inner>,
    tick: Duration,
    watching: StdMutex<Option<JoinHandle<()>>>,
}

/// What the card shows that changes at once: the song, playing or paused, the next three.
fn shown(n: &NowPlaying) -> (Option<SongId>, bool, Vec<SongId>) {
    (
        n.song.as_ref().map(|s| s.id.clone()),
        n.playing || n.wants_play,
        n.up_next.iter().take(3).map(|s| s.id.clone()).collect(),
    )
}

impl Inner {
    fn now(&self) -> Card {
        let (channel, n) = (self.info)().unwrap_or(("voice".into(), 0));
        player_card(&self.player.now(), &channel, n as usize, &*self.added_by)
    }

    fn publish(&self, h: &Held) {
        *self.live_id.write().unwrap() = h.card.as_ref().map(|c| c.1.clone());
        *self.live_flag.write().unwrap() = h.card.is_some() || h.lost_in.is_some();
    }

    async fn refresh(&self) {
        let mut h = self.held.lock().await;
        match h.card.clone() {
            None => {
                if let Some(ch) = h.lost_in.take()
                    && let Ok(id) = self.out.post(&ch, &self.now()).await
                {
                    h.card = Some((ch, id));
                }
            }
            Some((ch, id)) => {
                // an edit that errors is not a deleted card: try again at the next change
                if let Ok(false) = self.out.edit(&ch, &id, &self.now()).await {
                    h.card = None;
                    h.lost_in = Some(ch);
                }
            }
        }
        self.publish(&h);
    }
}

impl CardKeeper {
    pub fn new(
        out: Arc<dyn ChatOut>,
        player: Arc<dyn BotPlayer>,
        info: Info,
        added_by: AddedBy,
        tick: Duration,
    ) -> Self {
        CardKeeper {
            inner: Arc::new(Inner {
                out,
                player,
                info,
                added_by,
                held: Mutex::new(Held::default()),
                live_id: RwLock::new(None),
                live_flag: RwLock::new(false),
            }),
            tick,
            watching: StdMutex::new(None),
        }
    }

    /// A card is live now, or one someone deleted comes back at the next change.
    pub fn live(&self) -> bool {
        *self.inner.live_flag.read().unwrap()
    }

    pub fn is_live(&self, message_id: &str) -> bool {
        self.inner.live_id.read().unwrap().as_deref() == Some(message_id)
    }

    /// A new card in `channel`; the old one, if any, says the player moved down. False when it can't be posted there.
    pub async fn show_in(&self, channel: &str) -> bool {
        let i = &self.inner;
        let mut h = i.held.lock().await;
        let id = match i.out.post(channel, &i.now()).await {
            Ok(id) => id,
            Err(e) => {
                eprintln!("discord bot: card not posted: {e}");
                return false;
            }
        };
        if let Some((ch, old)) = h.card.take() {
            let _ = i.out.edit(&ch, &old, &moved_card()).await;
        }
        h.card = Some((channel.into(), id));
        h.lost_in = None;
        i.publish(&h);
        let mut w = self.watching.lock().unwrap();
        if w.is_none() {
            *w = Some(self.watch());
        }
        true
    }

    /// The bot left: the card says what played last and loses its buttons; nothing edits it after.
    pub async fn stop(&self) {
        if let Some(w) = self.watching.lock().unwrap().take() {
            w.abort();
        }
        let i = &self.inner;
        let mut h = i.held.lock().await;
        h.lost_in = None;
        if let Some((ch, id)) = h.card.take() {
            let title = i.player.now().song.map(|s| s.title);
            if let Err(e) = i.out.edit(&ch, &id, &stopped_card(title.as_deref())).await {
                eprintln!("discord bot: card not edited: {e}");
            }
        }
        i.publish(&h);
    }

    fn watch(&self) -> JoinHandle<()> {
        let i = self.inner.clone();
        let tick = self.tick;
        // what the card shows now, taken before the watcher starts: a change in between still counts
        let mut rx = i.player.changes();
        let mut last = shown(&rx.borrow_and_update());
        tokio::spawn(async move {
            let mut timer = tokio::time::interval_at(tokio::time::Instant::now() + tick, tick);
            loop {
                tokio::select! {
                    r = rx.changed() => {
                        if r.is_err() { return; }
                        let now = shown(&rx.borrow_and_update());
                        if now != last {
                            last = now;
                            i.refresh().await;
                        }
                    }
                    _ = timer.tick() => {
                        if i.player.now().playing {
                            i.refresh().await;
                        }
                    }
                }
            }
        })
    }
}
