//! Wi-Fi sync with the phone: pairing, when the port is open, and what the Sync page shows.

mod host;

use crate::services::now_ms;
use host::Host;
use platform::sync::{Identity, KeyId, PORT, PairingState, SyncServer, Tuning, computer_name};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use store::{Loss, Store};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

const RETRY: Duration = Duration::from_secs(5);
/// A phone that waits for an answer asks for it once a second.
const LINGER: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, Default, PartialEq)]
pub enum SyncStatus {
    /// No phone is paired and no code is shown, so the port is closed.
    #[default]
    Off,
    Listening,
    Syncing,
    /// Another program has the port. It is tried again every 5 s while a phone is paired.
    PortTaken,
    /// A sentence for the user. After a failed sync the port is still open.
    Failed(String),
}

/// Why the last try to pair ended without a pairing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairProblem {
    /// The port couldn't be opened; `SyncView::status` says why.
    NoPort,
    /// This computer has no address on a home network, so no code can be shown.
    NoAddress,
    /// The backup made before pairing couldn't be written.
    NoBackup,
    /// The phone couldn't be saved.
    NotSaved,
}

#[derive(Clone, PartialEq)]
pub struct SyncView {
    pub status: SyncStatus,
    /// Key, name, and when it last synced in ms. In the order they were paired.
    pub phones: Vec<(KeyId, String, Option<i64>)>,
    pub pairing: PairingState,
    /// The `Pair` that `pairing`, `code` and `problem` belong to; 0 before the first.
    pub attempt: u64,
    /// The phone whose sync would remove this much here; `SyncCmd::Remove` answers. The first one asked is shown first.
    pub asking: Option<(KeyId, Loss)>,
    /// The text of the QR code, only while `pairing` is `Showing`.
    pub code: Option<String>,
    pub problem: Option<PairProblem>,
}

impl Default for SyncView {
    fn default() -> SyncView {
        SyncView {
            status: SyncStatus::Off,
            phones: vec![],
            pairing: PairingState::Closed,
            attempt: 0,
            asking: None,
            code: None,
            problem: None,
        }
    }
}

/// Without the code, the digits and the phones, so none of them can reach a log.
impl std::fmt::Debug for SyncView {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let pairing = match self.pairing {
            PairingState::Closed => "Closed",
            PairingState::Showing { .. } => "Showing",
            PairingState::Confirm { .. } => "Confirm",
            PairingState::Expired => "Expired",
        };
        f.debug_struct("SyncView")
            .field("status", &self.status)
            .field("phones", &self.phones.len())
            .field("pairing", &pairing)
            .field("asking", &self.asking.map(|(_, loss)| loss))
            .field("problem", &self.problem)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncCmd {
    /// Shows a new code. The number comes from `PhoneSync::pair`.
    Pair(u64),
    /// Whether the digits of this phone were the same.
    AnswerPairing(KeyId, bool),
    /// Ends the attempt with this number, not a later one.
    CancelPairing(u64),
    /// The answer to `SyncView::asking`. Nothing happens if another phone's question is shown by now.
    Remove(KeyId, bool),
    Unpair(KeyId),
    /// Tries to open the port now instead of at the next try.
    Retry,
}

/// Where to listen, and as whom.
#[derive(Clone)]
pub struct SyncOptions {
    pub at: SocketAddr,
    pub name: String,
    pub tuning: Tuning,
}

impl Default for SyncOptions {
    fn default() -> SyncOptions {
        SyncOptions {
            at: (Ipv4Addr::UNSPECIFIED, PORT).into(),
            name: computer_name(),
            tuning: Tuning::default(),
        }
    }
}

enum Order {
    Do(SyncCmd),
    /// Answered once nothing of sync writes any more.
    Stop(oneshot::Sender<()>),
    GoOn,
}

/// The app's end of sync. Dropping the last clone ends sync and closes the port.
#[derive(Clone)]
pub struct PhoneSync {
    orders: mpsc::UnboundedSender<Order>,
    view: watch::Receiver<SyncView>,
    options: SyncOptions,
    /// The number of the last attempt to pair.
    attempts: Arc<AtomicU64>,
    cancelled: Arc<AtomicU64>,
}

impl PhoneSync {
    pub fn start(rt: &tokio::runtime::Handle, store: Store, options: SyncOptions) -> PhoneSync {
        let (host, view) = Host::new(store);
        let (orders, inbox) = mpsc::unbounded_channel();
        let cancelled = Arc::new(AtomicU64::new(0));
        let desk = Desk {
            host: Arc::new(host),
            options: options.clone(),
            server: None,
            next: None,
            asked: false,
            read_again: None,
            attempt: 0,
            cancelled: cancelled.clone(),
        };
        rt.spawn(desk.run(inbox));
        PhoneSync {
            orders,
            view,
            options,
            attempts: Default::default(),
            cancelled,
        }
    }

    /// Asks for a new code, and returns the number `SyncView::attempt` has once the view is about it.
    pub fn pair(&self) -> u64 {
        let attempt = self.attempts.fetch_add(1, Ordering::Relaxed) + 1;
        self.send(SyncCmd::Pair(attempt));
        attempt
    }

    pub fn send(&self, c: SyncCmd) {
        if let SyncCmd::CancelPairing(attempt) = c {
            self.cancelled.fetch_max(attempt, Ordering::Relaxed);
        }
        let _ = self.orders.send(Order::Do(c));
    }

    /// Closes the port, refuses every sync that waits, and returns once the running one has finished. From then on sync
    /// writes nothing until `go_on`.
    pub async fn stop(&self) {
        let (stopped, wait) = oneshot::channel();
        let _ = self.orders.send(Order::Stop(stopped));
        let _ = wait.await;
    }

    pub fn go_on(&self) {
        let _ = self.orders.send(Order::GoOn);
    }

    pub fn view(&self) -> watch::Receiver<SyncView> {
        self.view.clone()
    }

    pub fn options(&self) -> &SyncOptions {
        &self.options
    }
}

/// The other end of a `PhoneSync` that only writes down what it is told; a test sends the views.
#[cfg(any(test, feature = "testkit"))]
pub struct FakeSync {
    pub view: watch::Sender<SyncView>,
    orders: mpsc::UnboundedReceiver<Order>,
    attempts: Arc<AtomicU64>,
}

#[cfg(any(test, feature = "testkit"))]
impl FakeSync {
    pub fn start(options: SyncOptions) -> (PhoneSync, FakeSync) {
        let (orders, inbox) = mpsc::unbounded_channel();
        let (shown, view) = watch::channel(SyncView::default());
        let sync = PhoneSync {
            orders,
            view,
            options,
            attempts: Default::default(),
            cancelled: Default::default(),
        };
        let fake = FakeSync {
            view: shown,
            orders: inbox,
            attempts: sync.attempts.clone(),
        };
        (sync, fake)
    }

    /// The number of the last attempt to pair.
    pub fn attempt(&self) -> u64 {
        self.attempts.load(Ordering::Relaxed)
    }

    /// The commands since the last call.
    pub fn sent(&mut self) -> Vec<SyncCmd> {
        std::iter::from_fn(|| self.orders.try_recv().ok())
            .filter_map(|o| match o {
                Order::Do(c) => Some(c),
                _ => None,
            })
            .collect()
    }
}

/// Carries out the commands one after another and opens and closes the port.
struct Desk {
    host: Arc<Host>,
    options: SyncOptions,
    server: Option<(SyncServer, watch::Receiver<PairingState>)>,
    /// When to close a port nobody needs any more, or to try again to open one.
    next: Option<Instant>,
    /// A phone waited for the user's answer since the last code.
    asked: bool,
    /// When to read the paired phones again after a failure.
    read_again: Option<Instant>,
    /// The attempt the server's pairing belongs to.
    attempt: u64,
    /// The last attempt that was cancelled, set before its `CancelPairing` is read: an answer being carried out looks here.
    cancelled: Arc<AtomicU64>,
}

impl Desk {
    async fn run(mut self, mut inbox: mpsc::UnboundedReceiver<Order>) {
        // before the first phone gets in: a sync compares with what these change
        let finished = self.host.with_store(|s| s.sync_finish_leftovers()).await;
        if let Err(e) = finished {
            log::warn!("sync: couldn't finish the last sync, the next one tries again: {e}");
        }
        self.read_phones().await;
        loop {
            self.tidy().await;
            tokio::select! {
                order = inbox.recv() => match order {
                    Some(Order::Do(c)) => {
                        if !self.host.is_stopped() {
                            self.carry_out(c).await;
                        }
                    }
                    Some(Order::Stop(stopped)) => {
                        self.stop().await;
                        let _ = stopped.send(());
                    }
                    Some(Order::GoOn) => self.host.set_stopped(false),
                    None => return,
                },
                () = pairing_changed(&mut self.server) => {}
                () = passed(self.next) => {}
                () = passed(self.read_again) => self.read_phones().await,
            }
        }
    }

    async fn read_phones(&mut self) {
        let read = self.host.read_phones().await;
        self.read_again = (!read).then(|| Instant::now() + RETRY);
    }

    /// Shows the pairing as it is now, and makes the port fit: open while a phone is paired or being paired.
    async fn tidy(&mut self) {
        if let Some((_, pairing)) = &mut self.server {
            let now = pairing.borrow_and_update().clone();
            let asking = matches!(now, PairingState::Confirm { .. });
            self.host.set_pairing(now);
            self.asked = asking || (self.asked && !self.host.needs_port());
        }
        let needed = self.host.needs_port();
        let due = self.next.is_none_or(|at| at <= Instant::now());
        match (self.server.is_some(), needed) {
            (true, true) => self.next = None,
            (true, false) if self.next.is_none() && self.asked => self.next = Some(Instant::now() + LINGER),
            (true, false) if due => {
                self.server = None;
                self.next = None;
                self.host.set_door(SyncStatus::Off);
            }
            (false, true) if due => self.open(false).await,
            (false, false) => self.next = None,
            _ => {}
        }
    }

    async fn stop(&mut self) {
        // before the wait for the turn, so whoever gets it after us is refused
        self.host.set_stopped(true);
        self.server = None;
        self.next = None;
        self.host.set_pairing(PairingState::Closed);
        self.host.set_door(SyncStatus::Off);
        drop(self.host.turn().await);
    }

    async fn open(&mut self, to_pair: bool) {
        let status = match self.listen(to_pair).await {
            Ok(None) => SyncStatus::Off,
            Ok(Some(server)) => {
                let pairing = server.pairing();
                self.server = Some((server, pairing));
                self.next = None;
                SyncStatus::Listening
            }
            Err(e) => {
                self.next = Some(Instant::now() + RETRY);
                match e.downcast_ref::<std::io::Error>().map(|e| e.kind()) {
                    Some(std::io::ErrorKind::AddrInUse) => SyncStatus::PortTaken,
                    _ => SyncStatus::Failed(format!("Sync couldn't start: {e}")),
                }
            }
        };
        self.host.set_door(status);
    }

    /// `None` when no phone is left to listen for.
    async fn listen(&mut self, to_pair: bool) -> anyhow::Result<Option<SyncServer>> {
        let identity = self
            .host
            .with_store(|s| {
                let identity = Identity::open(&s.paths.sync_key())?;
                s.sync_use_key(&peer(&identity.id))?;
                anyhow::Ok(identity)
            })
            .await?;
        // the key can be a new one, which ends every pairing
        self.read_phones().await;
        if !to_pair && !self.host.needs_port() {
            return Ok(None);
        }
        let SyncOptions { at, name, tuning } = self.options.clone();
        Ok(Some(
            SyncServer::start_with(identity, name, self.host.clone(), at, tuning).await?,
        ))
    }

    async fn carry_out(&mut self, c: SyncCmd) {
        match c {
            SyncCmd::Pair(attempt) => self.pair(attempt).await,
            SyncCmd::AnswerPairing(phone, yes) => self.answer_pairing(phone, yes).await,
            SyncCmd::CancelPairing(attempt) if attempt != self.attempt => {}
            SyncCmd::CancelPairing(_) => {
                match &self.server {
                    Some((server, _)) => server.close_pairing(),
                    None => self.host.set_pairing(PairingState::Closed),
                }
                self.host.set_problem(None);
                self.forget_failure();
            }
            SyncCmd::Remove(phone, yes) => self.host.answer_question(phone, yes).await,
            SyncCmd::Unpair(phone) => {
                self.host.unpair(phone).await;
                self.forget_failure();
            }
            SyncCmd::Retry => self.next = None,
        }
    }

    /// A port that couldn't be opened no longer matters once nothing needs it.
    fn forget_failure(&self) {
        if self.server.is_none() && !self.host.needs_port() {
            self.host.set_door(SyncStatus::Off);
        }
    }

    async fn pair(&mut self, attempt: u64) {
        self.attempt = attempt;
        self.host.start_pairing(attempt);
        self.asked = false;
        self.next = None;
        if self.server.is_none() {
            self.open(true).await;
        }
        let Some((server, pairing)) = &self.server else {
            self.host.set_pairing(PairingState::Closed);
            return self.host.set_problem(Some(PairProblem::NoPort));
        };
        match server.open_pairing() {
            Some(code) => {
                let now = pairing.borrow().clone();
                self.host.show_code(code, now)
            }
            None => self.host.set_problem(Some(PairProblem::NoAddress)),
        }
    }

    async fn answer_pairing(&self, phone: KeyId, yes: bool) {
        let Some((server, pairing)) = &self.server else { return };
        // cloned first: a borrow held across a call into the server blocks it for good
        let now = pairing.borrow().clone();
        let PairingState::Confirm {
            phone: asking, name, ..
        } = now
        else {
            return;
        };
        if asking != phone {
            return;
        }
        if !yes {
            server.answer_pairing(phone, false);
            return;
        }
        // a sync that lands while the tables are read one by one would leave half of it in the backup
        let turn = self.host.turn().await;
        let saved = self.host.with_store(|s| save_backup(&s)).await;
        drop(turn);
        if let Err(e) = saved {
            log::warn!("sync: no pairing, because the backup couldn't be saved: {e}");
            self.host.set_problem(Some(PairProblem::NoBackup));
            server.answer_pairing(phone, false);
            return;
        }
        if self.cancelled.load(Ordering::Relaxed) >= self.attempt {
            server.answer_pairing(phone, false);
            return;
        }
        let is_new = !self.host.knows(&phone);
        if let Err(e) = self.host.add(phone, name).await {
            log::warn!("sync: couldn't save the phone: {e}");
            self.host.set_problem(Some(PairProblem::NotSaved));
            server.answer_pairing(phone, false);
            return;
        }
        if !server.answer_pairing(phone, true) && is_new {
            self.host.unpair(phone).await;
        }
    }
}

async fn pairing_changed(server: &mut Option<(SyncServer, watch::Receiver<PairingState>)>) {
    if let Some((_, pairing)) = server
        && pairing.changed().await.is_ok()
    {
        return;
    }
    std::future::pending().await
}

async fn passed(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// How the store names a phone: its key id in lowercase hex.
fn peer(id: &KeyId) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

fn key_id(peer: &str) -> Option<KeyId> {
    let byte = |i: usize| u8::from_str_radix(peer.get(2 * i..2 * i + 2)?, 16).ok();
    let id: Vec<u8> = (0..32).map_while(byte).collect();
    id.try_into().ok()
}

fn save_backup(store: &Store) -> store::Result<()> {
    let folder = store.paths.root.join("sync-backups");
    std::fs::create_dir_all(&folder)?;
    let name = store::backup_file_name(jiff::Zoned::now().date());
    let file = free_name(&folder, &name);
    store.backups(env!("CARGO_PKG_VERSION")).save_to(&file, now_ms())?;
    Ok(())
}

/// `name`, or with "-2", "-3" and so on before ".zip": an earlier backup is never replaced.
fn free_name(folder: &Path, name: &str) -> PathBuf {
    let numbered = (2..).map(|n| name.replace(".zip", &format!("-{n}.zip")));
    std::iter::once(name.to_string())
        .chain(numbered)
        .map(|n| folder.join(n))
        .find(|p| !p.exists())
        .expect("the numbers don't end")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_id_survives_the_store() {
        let id: KeyId = std::array::from_fn(|i| i as u8 * 7);
        assert_eq!(key_id(&peer(&id)), Some(id));
        assert_eq!(key_id("a1a1"), None);
        assert_eq!(key_id(&"é".repeat(32)), None);
    }

    /// A desk whose page shows the digits of a phone.
    async fn asked() -> (Desk, Store, KeyId, watch::Receiver<SyncView>) {
        use rcgen::{CertificateParams, KeyPair, PKCS_ECDSA_P256_SHA256};
        let store = Store::in_memory();
        let (host, view) = Host::new(store.clone());
        let mut desk = Desk {
            host: Arc::new(host),
            options: crate::testkit::sync_options(),
            server: None,
            next: None,
            asked: false,
            read_again: None,
            attempt: 0,
            cancelled: Default::default(),
        };
        desk.pair(1).await;
        let code = view.borrow().code.clone().unwrap();
        let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).unwrap();
        let certificate = CertificateParams::new(vec!["phone".into()])
            .unwrap()
            .self_signed(&key)
            .unwrap();
        let pem = certificate.pem() + &key.serialize_pem();
        let client = reqwest::Client::builder()
            .use_rustls_tls()
            .identity(reqwest::Identity::from_pem(pem.as_bytes()).unwrap())
            .danger_accept_invalid_certs(true)
            .no_proxy()
            .build()
            .unwrap();
        let secret = code.split_once("&s=").unwrap().1;
        let hello = serde_json::json!({"v": 1, "secret": secret, "name": "Pixel"});
        let url = format!("https://{}/v1/pair", desk.options.at);
        assert_eq!(client.post(url).json(&hello).send().await.unwrap().status(), 200);
        let now = desk.server.as_ref().unwrap().1.borrow().clone();
        let PairingState::Confirm { phone, .. } = now else {
            panic!("no digits")
        };
        (desk, store, phone, view)
    }

    #[tokio::test]
    async fn the_backup_before_a_pairing_waits_for_a_running_sync() {
        let (desk, store, phone, _) = asked().await;
        let folder = store.paths.root.join("sync-backups");
        let running = desk.host.turn().await;
        let mut answer = std::pin::pin!(desk.answer_pairing(phone, true));
        let early = tokio::time::timeout(std::time::Duration::from_millis(300), &mut answer).await;
        assert!(early.is_err() && !folder.exists());
        drop(running);
        answer.await;
        assert!(folder.exists() && desk.host.knows(&phone));
    }

    /// The phone stops waiting while the backup is written, so nothing may be left of it.
    #[tokio::test]
    async fn a_phone_that_no_longer_waits_is_not_kept() {
        let (desk, store, phone, _) = asked().await;
        let gives_up = async { desk.server.as_ref().unwrap().0.close_pairing() };
        tokio::join!(biased; desk.answer_pairing(phone, true), gives_up);
        assert!(!desk.host.knows(&phone));
        assert_eq!(store.sync_peers().unwrap(), []);
    }

    /// The first page is left during the backup, and a second one pairs before that is carried out.
    #[tokio::test]
    async fn a_new_attempt_waits_for_the_old_one_to_end() {
        let (desk, _store, phone, mut view) = asked().await;
        let (host, options) = (desk.host.clone(), desk.options.clone());
        let (orders, inbox) = mpsc::unbounded_channel();
        let sync = PhoneSync {
            orders,
            view: view.clone(),
            options,
            attempts: Arc::new(AtomicU64::new(1)),
            cancelled: desk.cancelled.clone(),
        };
        let backup = host.turn().await;
        tokio::spawn(desk.run(inbox));
        sync.send(SyncCmd::AnswerPairing(phone, true));
        sync.send(SyncCmd::CancelPairing(1));
        assert_eq!(sync.pair(), 2);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(view.borrow().attempt == 1 && matches!(view.borrow().pairing, PairingState::Confirm { .. }));
        drop(backup);
        let new = view.wait_for(|v| v.attempt == 2 && v.code.is_some());
        let new = tokio::time::timeout(Duration::from_secs(5), new)
            .await
            .unwrap()
            .unwrap()
            .clone();
        assert!(matches!(new.pairing, PairingState::Showing { .. }));
        assert!(!host.knows(&phone), "the cancel came before it was saved");
        // the old page's cancel, late
        sync.send(SyncCmd::CancelPairing(1));
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(*view.borrow() == new);
        sync.send(SyncCmd::CancelPairing(2));
        let closed = view.wait_for(|v| v.pairing == PairingState::Closed);
        assert!(tokio::time::timeout(Duration::from_secs(5), closed).await.is_ok());
    }

    #[tokio::test]
    async fn phones_that_could_not_be_read_after_the_key_are_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(store::DataPaths::at(dir.path().to_path_buf())).unwrap();
        let mut desk = Desk {
            host: Arc::new(Host::new(store.clone()).0),
            options: crate::testkit::sync_options(),
            server: None,
            next: None,
            asked: false,
            read_again: None,
            attempt: 0,
            cancelled: Default::default(),
        };
        drop(desk.listen(true).await.unwrap());
        assert!(desk.read_again.is_none());
        let sql = rusqlite::Connection::open(store.paths.music_db()).unwrap();
        sql.execute("INSERT INTO sync_peers (peer, name) VALUES ('a1', x'00')", [])
            .unwrap();
        drop(desk.listen(true).await.unwrap());
        assert!(desk.read_again.is_some());
    }

    #[test]
    fn nothing_secret_is_printed() {
        let view = SyncView {
            phones: vec![([1; 32], "Anna's Pixel".into(), None)],
            pairing: PairingState::Confirm {
                phone: [1; 32],
                name: "Anna's Pixel".into(),
                digits: "123456".into(),
            },
            code: Some("spotifry-secret".into()),
            ..SyncView::default()
        };
        let printed = format!("{view:?}");
        assert!(printed.contains("Confirm"));
        for secret in ["123456", "secret", "Anna"] {
            assert!(!printed.contains(secret), "{printed}");
        }
    }
}
