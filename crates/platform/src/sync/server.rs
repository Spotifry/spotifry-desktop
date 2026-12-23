use std::convert::Infallible;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use serde_json::Value;
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::{Semaphore, watch};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep, timeout};
use tokio_rustls::TlsAcceptor;

use super::desk::{Desk, PairingState};
use super::pairing::{is_private, qr_text};
use super::routes::{Reach, is_name};
use super::timing::{Clock, Phase, Timed, Tuning};
use super::{Identity, KeyId, find, tls};

const CONNECTIONS: usize = 8;
const HEADERS: usize = 8 * 1024;

/// Why a `sync` was not carried out. Nothing was changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncRefused {
    /// The phone's message breaks a rule of the format.
    BadMessage,
    /// Something went wrong on this computer.
    Failed,
}

/// The library side of the listener. A call that has started always runs to its end.
#[async_trait::async_trait]
pub trait SyncHost: Send + Sync + 'static {
    /// Asked in every handshake, several times per request and every 5 s per connection, so it must not wait for the disk.
    fn is_paired(&self, phone: &KeyId) -> bool;
    async fn hello(&self, phone: KeyId) -> Value;
    /// `body` is a JSON object with the right `v`, and otherwise unchecked.
    async fn sync(&self, phone: KeyId, body: Value) -> Result<Value, SyncRefused>;
    async fn done(&self, phone: KeyId, sync_id: String) -> bool;
    /// `hash` is always 64 lowercase hex characters.
    async fn picture(&self, hash: String) -> Option<Vec<u8>>;
    /// The host checks that `bytes` fit `hash`.
    async fn keep_picture(&self, hash: String, bytes: Vec<u8>) -> bool;
}

/// A socket that can be closed at once, even while a task waits on it.
pub(super) struct Socket<T>(Mutex<Option<T>>);

impl<T> Socket<T> {
    fn new(socket: T) -> Arc<Socket<T>> {
        Arc::new(Socket(Mutex::new(Some(socket))))
    }

    fn close(&self) {
        self.0.lock().unwrap().take();
    }

    pub fn with(&self, work: impl FnOnce(&T)) {
        if let Some(socket) = &*self.0.lock().unwrap() {
            work(socket);
        }
    }

    /// `None` once it is closed.
    pub async fn poll<R>(&self, mut poll: impl FnMut(&T, &mut Context<'_>) -> Poll<R>) -> Option<R> {
        std::future::poll_fn(|cx| match &*self.0.lock().unwrap() {
            Some(socket) => poll(socket, cx).map(Some),
            None => Poll::Ready(None),
        })
        .await
    }
}

/// The listener paired phones sync with. Dropping it closes the port and every connection.
pub struct SyncServer {
    id: KeyId,
    reach: Arc<Reach>,
    addresses: fn() -> Vec<std::net::Ipv4Addr>,
    address: SocketAddr,
    tcp: Arc<Socket<TcpListener>>,
    udp: Option<Arc<Socket<UdpSocket>>>,
    /// Dropping the set ends them.
    _tasks: JoinSet<()>,
}

impl SyncServer {
    /// `name` is what the phone calls this computer: 1 to 200 bytes without control characters.
    pub async fn start(id: Identity, name: String, host: Arc<dyn SyncHost>, at: SocketAddr) -> io::Result<SyncServer> {
        SyncServer::start_with(id, name, host, at, Tuning::default()).await
    }

    #[doc(hidden)]
    pub async fn start_with(
        identity: Identity,
        name: String,
        host: Arc<dyn SyncHost>,
        at: SocketAddr,
        tuning: Tuning,
    ) -> io::Result<SyncServer> {
        if !is_name(&name) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the phone would refuse this name",
            ));
        }
        let id = identity.id;
        let reach = Arc::new(Reach {
            name,
            host,
            desk: Desk::new(id),
        });
        let trusts = reach.clone();
        let tls = tls::config(identity, Box::new(move |phone| trusts.trusts(phone)))?;
        let listener = TcpListener::bind(at).await?;
        let address = listener.local_addr()?;
        let tcp = Socket::new(listener);
        let udp = match find::bind(address.port()).await {
            Ok(socket) => Some(Socket::new(socket)),
            Err(e) => {
                tracing::warn!("sync: phones can't search for this computer: {e}");
                None
            }
        };
        let door = Arc::new(Door {
            reach: reach.clone(),
            tls: TlsAcceptor::from(Arc::new(tls)),
            tuning,
            guests: Mutex::default(),
        });
        let mut tasks = JoinSet::new();
        tasks.spawn(accept(tcp.clone(), door));
        let desk = reach.clone();
        tasks.spawn(async move { desk.desk.run().await });
        if let Some(udp) = udp.clone() {
            tasks.spawn(async move { find::run(&udp, address.port()).await });
        }
        Ok(SyncServer {
            id,
            reach,
            addresses: tuning.addresses,
            address,
            tcp,
            udp,
            _tasks: tasks,
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Starts a pairing in place of any other and returns the text of its QR code. `None`, with no pairing open,
    /// when this computer has no address a phone could reach.
    pub fn open_pairing(&self) -> Option<String> {
        let code = qr_text(&(self.addresses)(), &self.id, &self.reach.desk.open());
        if code.is_none() {
            self.close_pairing();
        }
        code
    }

    /// Clone the state out of `borrow()` before calling anything here: a held borrow blocks the next change for good.
    pub fn pairing(&self) -> watch::Receiver<PairingState> {
        self.reach.desk.state()
    }

    /// `phone` is the one in `Confirm`. Before a yes, the caller must have saved the phone, so that `is_paired` is true once it reads "paired".
    /// False if that phone isn't waiting for an answer; a phone saved for a yes must then be removed again.
    pub fn answer_pairing(&self, phone: KeyId, yes: bool) -> bool {
        self.reach.desk.answer(&phone, yes)
    }

    /// Ends the code. A phone still waiting for an answer is refused.
    pub fn close_pairing(&self) {
        self.reach.desk.close();
    }

    pub fn stop(self) {}
}

impl Drop for SyncServer {
    fn drop(&mut self) {
        self.close_pairing();
        // aborted tasks end a little later, and the port must be free now
        self.tcp.close();
        if let Some(udp) = &self.udp {
            udp.close();
        }
    }
}

trait Accept: Send + Sync + 'static {
    /// `None` once the port is closed.
    fn next(&self) -> impl Future<Output = Option<io::Result<(TcpStream, SocketAddr)>>> + Send;
}

impl Accept for Socket<TcpListener> {
    async fn next(&self) -> Option<io::Result<(TcpStream, SocketAddr)>> {
        self.poll(|listener, cx| listener.poll_accept(cx)).await
    }
}

async fn accept(listener: Arc<impl Accept>, door: Arc<Door>) {
    let places = Arc::new(Semaphore::new(CONNECTIONS));
    let mut connections = JoinSet::new();
    while let Ok(place) = places.clone().acquire_owned().await {
        match listener.next().await {
            Some(Ok((tcp, from))) => {
                let door = door.clone();
                connections.spawn(async move {
                    door.serve(tcp, from).await;
                    drop(place);
                });
            }
            Some(Err(e)) => {
                tracing::debug!("sync: couldn't take a connection: {e}");
                // out of file handles, for example: trying again at once would spin
                sleep(Duration::from_millis(100)).await;
            }
            None => return,
        }
        while connections.try_join_next().is_some() {}
    }
}

/// What every connection goes through before its requests are read.
struct Door {
    reach: Arc<Reach>,
    tls: TlsAcceptor,
    tuning: Tuning,
    /// The address of every open connection.
    guests: Mutex<Vec<IpAddr>>,
}

/// One connection's entry in `Door::guests`, removed when it ends.
struct Guest<'a> {
    door: &'a Door,
    address: IpAddr,
}

impl Drop for Guest<'_> {
    fn drop(&mut self) {
        let mut guests = self.door.guests.lock().unwrap();
        if let Some(i) = guests.iter().position(|a| *a == self.address) {
            guests.swap_remove(i);
        }
    }
}

impl Door {
    /// `None` if this address has all the connections it may have.
    fn welcome(&self, address: IpAddr) -> Option<Guest<'_>> {
        let mut guests = self.guests.lock().unwrap();
        if guests.iter().filter(|a| **a == address).count() >= self.tuning.per_address {
            return None;
        }
        guests.push(address);
        Some(Guest { door: self, address })
    }

    /// Ends when the phone is removed, or was not paired in time.
    async fn unwelcome(&self, phone: &KeyId) {
        let start = Instant::now();
        let mut was_paired = false;
        loop {
            if self.reach.host.is_paired(phone) {
                was_paired = true;
            } else if was_paired || start.elapsed() >= self.tuning.stranger {
                return;
            }
            sleep(self.tuning.recheck).await;
        }
    }

    async fn serve(&self, tcp: TcpStream, from: SocketAddr) {
        if !is_private(from.ip()) {
            return;
        }
        let Some(_guest) = self.welcome(from.ip()) else {
            return;
        };
        let clock = Clock::new(self.tuning);
        // answers are small and the phone waits for them
        _ = tcp.set_nodelay(true);
        let timed = Timed {
            tcp,
            clock: clock.clone(),
        };
        let stream = match timeout(self.tuning.handshake, self.tls.accept(timed)).await {
            Ok(Ok(stream)) => stream,
            Ok(Err(e)) => return tracing::debug!("sync: refused a connection: {e}"),
            Err(_) => return tracing::debug!("sync: a handshake took too long"),
        };
        let certificates = stream.get_ref().1.peer_certificates().unwrap_or_default();
        let Some(phone) = certificates.first().and_then(tls::key_id) else {
            return;
        };
        clock.enter(Phase::FirstRequest);
        let service = service_fn(|request| {
            let clock = &clock;
            async move { Ok::<_, Infallible>(self.reach.answer(phone, request, clock).await) }
        });
        let connection = http1::Builder::new()
            .max_header_size(HEADERS)
            .max_buf_size(2 * HEADERS)
            .header_read_timeout(None)
            .serve_connection(TokioIo::new(stream), service);
        tokio::select! {
            _ = connection => {}
            () = clock.ran_out() => {}
            () = self.unwelcome(&phone) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    struct NoPhones;

    #[async_trait::async_trait]
    impl SyncHost for NoPhones {
        fn is_paired(&self, _: &KeyId) -> bool {
            false
        }
        async fn hello(&self, _: KeyId) -> Value {
            Value::Null
        }
        async fn sync(&self, _: KeyId, _: Value) -> Result<Value, SyncRefused> {
            Err(SyncRefused::Failed)
        }
        async fn done(&self, _: KeyId, _: String) -> bool {
            false
        }
        async fn picture(&self, _: String) -> Option<Vec<u8>> {
            None
        }
        async fn keep_picture(&self, _: String, _: Vec<u8>) -> bool {
            false
        }
    }

    fn door() -> Arc<Door> {
        let dir = tempfile::tempdir().unwrap();
        let identity = Identity::open(&dir.path().join("sync.key")).unwrap();
        let reach = Arc::new(Reach {
            name: "my-pc".into(),
            host: Arc::new(NoPhones),
            desk: Desk::new(identity.id),
        });
        let tls = tls::config(identity, Box::new(|_| false)).unwrap();
        Arc::new(Door {
            reach,
            tls: TlsAcceptor::from(Arc::new(tls)),
            tuning: Tuning::default(),
            guests: Mutex::default(),
        })
    }

    /// What the server says to a client that doesn't speak TLS.
    async fn reply(mut client: TcpStream) -> Vec<u8> {
        client.write_all(b"GET / HTTP/1.1\r\n\r\n").await.unwrap();
        let mut got = Vec::new();
        let end = timeout(Duration::from_secs(5), client.read_to_end(&mut got)).await;
        _ = end.expect("still open");
        got
    }

    #[tokio::test]
    async fn a_public_address_is_closed_before_tls() {
        let door = door();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        for (from, answered) in [("8.8.8.8:5000", false), ("192.168.1.9:5000", true)] {
            let client = TcpStream::connect(listener.local_addr().unwrap()).await.unwrap();
            let (tcp, _) = listener.accept().await.unwrap();
            let (got, ()) = tokio::join!(reply(client), door.serve(tcp, from.parse().unwrap()));
            assert_eq!(!got.is_empty(), answered, "{from}");
        }
    }

    struct Failing {
        errors: Mutex<Vec<io::ErrorKind>>,
        listener: Arc<Socket<TcpListener>>,
    }

    impl Accept for Failing {
        async fn next(&self) -> Option<io::Result<(TcpStream, SocketAddr)>> {
            let error = self.errors.lock().unwrap().pop();
            match error {
                Some(kind) => Some(Err(kind.into())),
                None => self.listener.next().await,
            }
        }
    }

    #[tokio::test]
    async fn accept_errors_do_not_stop_the_listener() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let at = listener.local_addr().unwrap();
        let failing = Failing {
            // more than there are places
            errors: Mutex::new([io::ErrorKind::ConnectionAborted, io::ErrorKind::Other].repeat(5)),
            listener: Socket::new(listener),
        };
        let task = tokio::spawn(accept(Arc::new(failing), door()));
        let client = TcpStream::connect(at).await.unwrap();
        assert!(!reply(client).await.is_empty());
        assert!(!task.is_finished());
        task.abort();
    }
}
