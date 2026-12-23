use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use tokio::sync::{OwnedMutexGuard, watch};

use super::KeyId;

#[derive(Default)]
struct Line {
    newest: watch::Sender<u64>,
    turn: Arc<tokio::sync::Mutex<()>>,
}

// outlives the server, because a host call can still be running when it starts again
static LINES: LazyLock<Mutex<HashMap<KeyId, Arc<Line>>>> = LazyLock::new(Mutex::default);

/// The place of one `sync` or `done` among those of its phone.
pub(super) struct Ticket {
    line: Arc<Line>,
    number: u64,
}

impl Ticket {
    pub fn take(phone: KeyId) -> Ticket {
        let line = LINES.lock().unwrap().entry(phone).or_default().clone();
        let mut number = 0;
        line.newest.send_modify(|newest| {
            *newest += 1;
            number = *newest;
        });
        Ticket { line, number }
    }

    /// Waits until no other request of this phone has the turn. `None` as soon as a newer one has started.
    pub async fn turn(&self) -> Option<OwnedMutexGuard<()>> {
        let mut newest = self.line.newest.subscribe();
        tokio::select! {
            // in this order, so a free turn never goes to an overtaken request
            biased;
            _ = newest.wait_for(|newest| *newest != self.number) => None,
            turn = self.line.turn.clone().lock_owned() => Some(turn),
        }
    }

    pub fn is_overtaken(&self) -> bool {
        *self.line.newest.borrow() != self.number
    }
}
