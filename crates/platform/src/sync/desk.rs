use std::sync::{Mutex, MutexGuard};

use tokio::sync::{Notify, watch};
use tokio::time::{Instant, sleep_until};

use super::KeyId;
use super::pairing::{LIFETIME, Pairing, digits};

/// What the page shows. Deliberately not `Debug`, so the digits can't reach a log.
#[derive(Clone, PartialEq)]
pub enum PairingState {
    Closed,
    Showing {
        until: std::time::Instant,
    },
    /// A phone has the code. The user compares the digits and answers.
    Confirm {
        phone: KeyId,
        name: String,
        digits: String,
    },
    /// Nobody used the code in time, it had too many wrong tries, or the user never answered.
    Expired,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Outcome {
    Waiting,
    Paired,
    Refused,
}

struct Open {
    pairing: Pairing,
    outcome: Outcome,
    /// When the code, the question or the kept outcome ends.
    until: Instant,
}

/// The one pairing that can be open, and what the page shows of it.
pub(super) struct Desk {
    id: KeyId,
    open: Mutex<Option<Open>>,
    state: watch::Sender<PairingState>,
    changed: Notify,
}

impl Desk {
    pub fn new(id: KeyId) -> Desk {
        Desk {
            id,
            open: Mutex::new(None),
            state: watch::Sender::new(PairingState::Closed),
            changed: Notify::new(),
        }
    }

    pub fn state(&self) -> watch::Receiver<PairingState> {
        self.state.subscribe()
    }

    /// The open pairing as it is now: whatever has run out is ended first.
    fn current(&self) -> MutexGuard<'_, Option<Open>> {
        let mut open = self.open.lock().unwrap();
        let now = Instant::now();
        if let Some(o) = open.as_mut().filter(|o| o.until <= now) {
            match (o.pairing.waiting(), o.outcome) {
                (Some(_), Outcome::Waiting) => {
                    self.settle(o, Outcome::Refused, PairingState::Expired);
                }
                (Some(_), _) => *open = None,
                (None, _) => {
                    *open = None;
                    self.state.send_replace(PairingState::Expired);
                }
            }
        }
        open
    }

    /// Keeps the outcome for a while, because the phone asks for it once a second.
    fn settle(&self, open: &mut Open, outcome: Outcome, state: PairingState) {
        open.outcome = outcome;
        open.until = Instant::now() + LIFETIME;
        self.state.send_replace(state);
        self.changed.notify_one();
    }

    /// Starts a pairing in place of any other, and returns its secret.
    pub fn open(&self) -> [u8; 32] {
        let now = Instant::now();
        let pairing = Pairing::new(now.into_std());
        let secret = *pairing.secret();
        let until = now + LIFETIME;
        let mut open = self.current();
        *open = Some(Open {
            pairing,
            outcome: Outcome::Waiting,
            until,
        });
        self.state.send_replace(PairingState::Showing {
            until: until.into_std(),
        });
        self.changed.notify_one();
        secret
    }

    /// Ends the code. A phone that waits for an answer is refused; one that has its answer can still read it.
    pub fn close(&self) {
        let mut open = self.current();
        match open.as_mut() {
            Some(o) if o.pairing.waiting().is_none() => *open = None,
            Some(o) if o.outcome == Outcome::Waiting => {
                return self.settle(o, Outcome::Refused, PairingState::Closed);
            }
            _ => {}
        }
        self.state.send_replace(PairingState::Closed);
    }

    /// The user's answer to `phone`. False if it isn't the one waiting.
    pub fn answer(&self, phone: &KeyId, yes: bool) -> bool {
        let mut open = self.current();
        let waiting =
            |o: &&mut Open| o.pairing.waiting().is_some_and(|(p, _)| p == *phone) && o.outcome == Outcome::Waiting;
        let Some(o) = open.as_mut().filter(waiting) else {
            return false;
        };
        let outcome = if yes { Outcome::Paired } else { Outcome::Refused };
        self.settle(o, outcome, PairingState::Closed);
        true
    }

    /// Whether a key that isn't paired may talk to `/v1/pair`: anyone's while the code shows, then only its user's.
    pub fn admits(&self, phone: &KeyId) -> bool {
        self.current()
            .as_ref()
            .is_some_and(|o| o.pairing.waiting().is_none_or(|(p, _)| p == *phone))
    }

    pub fn try_secret(&self, phone: KeyId, name: &str, secret: &[u8]) -> bool {
        let mut open = self.current();
        let Some(o) = open.as_mut() else {
            return false;
        };
        let now = Instant::now();
        if o.pairing.try_secret(phone, name, secret, now.into_std()) {
            o.until = now + LIFETIME;
            self.state.send_replace(PairingState::Confirm {
                phone,
                name: name.to_owned(),
                digits: digits(&self.id, &phone, o.pairing.secret()),
            });
            self.changed.notify_one();
            return true;
        }
        if o.pairing.waiting().is_none() && !o.pairing.is_open(now.into_std()) {
            *open = None;
            self.state.send_replace(PairingState::Expired);
        }
        false
    }

    /// What `phone` is told, or `None` if this pairing isn't its own.
    pub fn outcome(&self, phone: &KeyId) -> Option<Outcome> {
        let open = self.current();
        let o = open.as_ref()?;
        (o.pairing.waiting()?.0 == *phone).then_some(o.outcome)
    }

    /// Ends things on time while nobody asks.
    pub async fn run(&self) {
        loop {
            let until = self.current().as_ref().map(|o| o.until);
            let passed = async {
                match until {
                    Some(at) => sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = passed => {}
                () = self.changed.notified() => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use tokio::time::sleep;

    use super::*;

    const PHONE: KeyId = [7; 32];
    const OTHER: KeyId = [8; 32];

    fn desk() -> (Arc<Desk>, watch::Receiver<PairingState>) {
        let desk = Arc::new(Desk::new([1; 32]));
        let running = desk.clone();
        tokio::spawn(async move { running.run().await });
        let state = desk.state();
        (desk, state)
    }

    fn confirming(desk: &Desk) {
        let secret = desk.open();
        assert!(desk.try_secret(PHONE, "p", &secret));
    }

    async fn is_expired_after(state: &mut watch::Receiver<PairingState>, seconds: u64) {
        state.borrow_and_update();
        let start = Instant::now();
        let changed = tokio::time::timeout(Duration::from_secs(600), state.changed());
        changed.await.expect("never changed").unwrap();
        assert!(*state.borrow() == PairingState::Expired);
        let took = start.elapsed();
        let expected = Duration::from_secs(seconds);
        assert!(
            took >= expected && took < expected + Duration::from_millis(10),
            "{took:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_code_expires_by_itself() {
        let (desk, mut state) = desk();
        let secret = desk.open();
        assert!(desk.admits(&PHONE));
        is_expired_after(&mut state, 120).await;
        assert!(!desk.admits(&PHONE));
        assert!(!desk.try_secret(PHONE, "p", &secret));
        assert!(*state.borrow() == PairingState::Expired);
    }

    #[tokio::test(start_paused = true)]
    async fn a_second_code_gets_its_own_two_minutes() {
        let (desk, mut state) = desk();
        desk.open();
        sleep(Duration::from_secs(100)).await;
        desk.open();
        let end = (Instant::now() + LIFETIME).into_std();
        assert!(*state.borrow() == PairingState::Showing { until: end });
        is_expired_after(&mut state, 120).await;
    }

    #[tokio::test(start_paused = true)]
    async fn no_answer_in_two_minutes_is_a_refusal() {
        let (desk, mut state) = desk();
        let secret = desk.open();
        sleep(Duration::from_secs(110)).await;
        assert!(desk.try_secret(PHONE, "p", &secret));
        assert!(desk.outcome(&PHONE) == Some(Outcome::Waiting));
        is_expired_after(&mut state, 120).await;
        assert!(desk.outcome(&PHONE) == Some(Outcome::Refused));
        assert!(!desk.answer(&PHONE, true));
        assert!(desk.outcome(&PHONE) == Some(Outcome::Refused));
    }

    #[tokio::test(start_paused = true)]
    async fn an_outcome_is_kept_for_two_minutes_and_only_for_its_phone() {
        let (desk, state) = desk();
        for (yes, outcome) in [(true, Outcome::Paired), (false, Outcome::Refused)] {
            confirming(&desk);
            assert!(desk.answer(&PHONE, yes));
            desk.close();
            sleep(Duration::from_secs(119)).await;
            assert!(desk.outcome(&PHONE) == Some(outcome));
            assert!(desk.outcome(&OTHER).is_none());
            assert!(desk.admits(&PHONE) && !desk.admits(&OTHER));
            sleep(Duration::from_secs(1)).await;
            assert!(desk.outcome(&PHONE).is_none() && !desk.admits(&PHONE));
            assert!(*state.borrow() == PairingState::Closed);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn closing_refuses_a_waiting_phone() {
        let (desk, state) = desk();
        confirming(&desk);
        desk.close();
        assert!(*state.borrow() == PairingState::Closed);
        assert!(desk.outcome(&PHONE) == Some(Outcome::Refused));
        assert!(!desk.answer(&PHONE, true));
    }
}
