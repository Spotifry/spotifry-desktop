use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use tokio::sync::OwnedMutexGuard;

use super::KeyId;

#[derive(Default)]
struct Line {
    newest: AtomicU64,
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
        let number = line.newest.fetch_add(1, Ordering::SeqCst) + 1;
        Ticket { line, number }
    }

    /// Waits until no other request of this phone is in the host. `None` if a newer one has started by then.
    pub async fn turn(&self) -> Option<OwnedMutexGuard<()>> {
        if self.is_overtaken() {
            return None;
        }
        let turn = self.line.turn.clone().lock_owned().await;
        (!self.is_overtaken()).then_some(turn)
    }

    fn is_overtaken(&self) -> bool {
        self.line.newest.load(Ordering::SeqCst) != self.number
    }
}
