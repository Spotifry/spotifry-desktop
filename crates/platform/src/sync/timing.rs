use std::io;
use std::net::Ipv4Addr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::Notify;
use tokio::time::{Instant, sleep_until};

use super::pairing::{LIFETIME, private_addresses};

/// What the tests change: how long a client may take, and this computer's addresses.
#[derive(Clone, Copy)]
pub struct Tuning {
    pub handshake: Duration,
    /// From the handshake to the end of the first request's headers.
    pub first_request: Duration,
    /// From an answer to the end of the next request's headers.
    pub idle: Duration,
    /// Without a new byte of a request's body.
    pub stall: Duration,
    /// How long a key that never gets paired may stay connected.
    pub stranger: Duration,
    /// How often a connection's key is checked again, so a removed phone can't stay.
    pub recheck: Duration,
    /// Connections at once from one address.
    pub per_address: usize,
    pub addresses: fn() -> Vec<Ipv4Addr>,
}

impl Default for Tuning {
    fn default() -> Tuning {
        Tuning {
            handshake: Duration::from_secs(10),
            first_request: Duration::from_secs(10),
            idle: Duration::from_secs(60),
            stall: Duration::from_secs(30),
            // the code's lifetime, and as long again for the user to compare the digits
            stranger: 2 * LIFETIME,
            recheck: Duration::from_secs(5),
            per_address: 3,
            addresses: private_addresses,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Phase {
    FirstRequest,
    Body,
    /// The host is busy, which is not the client's fault.
    Working,
    Answered,
}

struct Marks {
    phase: Phase,
    since: Instant,
    read: Instant,
    written: Instant,
}

/// Knows when a connection has kept the server waiting too long.
pub(super) struct Clock {
    tuning: Tuning,
    marks: Mutex<Marks>,
    changed: Notify,
}

impl Clock {
    pub fn new(tuning: Tuning) -> Arc<Clock> {
        let now = Instant::now();
        Arc::new(Clock {
            tuning,
            marks: Mutex::new(Marks {
                phase: Phase::FirstRequest,
                since: now,
                read: now,
                written: now,
            }),
            changed: Notify::new(),
        })
    }

    pub fn enter(&self, phase: Phase) {
        let mut marks = self.marks.lock().unwrap();
        marks.phase = phase;
        marks.since = Instant::now();
        self.changed.notify_one();
    }

    fn deadline(&self) -> Option<Instant> {
        let m = self.marks.lock().unwrap();
        match m.phase {
            Phase::FirstRequest => Some(m.since + self.tuning.first_request),
            Phase::Body => Some(m.since.max(m.read) + self.tuning.stall),
            Phase::Working => None,
            // a large answer may still be going out
            Phase::Answered => Some(m.since.max(m.written) + self.tuning.idle),
        }
    }

    pub async fn ran_out(&self) {
        loop {
            let deadline = self.deadline();
            if deadline.is_some_and(|d| d <= Instant::now()) {
                return;
            }
            let passed = async {
                match deadline {
                    Some(d) => sleep_until(d).await,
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

/// A connection that tells its clock about every byte.
pub(super) struct Timed {
    pub tcp: TcpStream,
    pub clock: Arc<Clock>,
}

impl AsyncRead for Timed {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let result = Pin::new(&mut self.tcp).poll_read(cx, buf);
        if result.is_ready() {
            self.clock.marks.lock().unwrap().read = Instant::now();
        }
        result
    }
}

impl AsyncWrite for Timed {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.tcp).poll_write(cx, buf);
        if result.is_ready() {
            self.clock.marks.lock().unwrap().written = Instant::now();
        }
        result
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.tcp).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.tcp).poll_shutdown(cx)
    }
}
