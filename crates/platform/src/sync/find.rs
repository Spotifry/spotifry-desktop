use std::io;
use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use tokio::net::UdpSocket;
use tokio::time::{MissedTickBehavior, interval, sleep};

use super::pairing::{is_private, private_addresses};
use super::server::Socket;

const GROUP: Ipv4Addr = Ipv4Addr::new(239, 255, 71, 82);
const QUESTION: &[u8] = b"SPOTIFRY-SYNC 1?";
const LOOK_AGAIN: Duration = Duration::from_secs(60);

pub(super) async fn bind(port: u16) -> io::Result<UdpSocket> {
    UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)).await
}

fn join(socket: &UdpSocket) {
    for address in private_addresses() {
        match socket.join_multicast_v4(GROUP, address) {
            Err(e) if e.kind() != io::ErrorKind::AddrInUse => {
                tracing::debug!("sync: can't be found through {address}: {e}");
            }
            _ => {}
        }
    }
}

fn answer(question: &[u8], from: IpAddr, port: u16) -> Option<String> {
    (question == QUESTION && is_private(from)).then(|| format!("SPOTIFRY-SYNC 1 {port}"))
}

/// Tells phones that ask where the listener is, until the socket is closed.
pub(super) async fn run(socket: &Socket<UdpSocket>, port: u16) {
    let mut look = interval(LOOK_AGAIN);
    look.set_missed_tick_behavior(MissedTickBehavior::Delay);
    // one byte more than the question, so a longer one doesn't match
    let mut buffer = [0; QUESTION.len() + 1];
    loop {
        let received = tokio::select! {
            // again later too, for Wi-Fi that wasn't up yet
            _ = look.tick() => {
                socket.with(join);
                continue;
            }
            received = socket.poll(|s, cx| {
                let mut read = tokio::io::ReadBuf::new(&mut buffer);
                s.poll_recv_from(cx, &mut read).map_ok(|from| (read.filled().len(), from))
            }) => received,
        };
        match received {
            None => return,
            Some(Ok((length, from))) => {
                if let Some(text) = answer(&buffer[..length], from.ip(), port) {
                    socket.with(|s| _ = s.try_send_to(text.as_bytes(), from));
                }
            }
            // on Windows also an earlier answer nobody took, or a datagram over the buffer
            Some(Err(_)) => sleep(Duration::from_millis(100)).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_private_senders_get_an_answer() {
        let ask = |question, from: &str| answer(question, from.parse().unwrap(), 47821);
        assert_eq!(ask(QUESTION, "192.168.1.9").unwrap(), "SPOTIFRY-SYNC 1 47821");
        assert_eq!(ask(QUESTION, "8.8.8.8"), None);
        assert_eq!(ask(b"SPOTIFRY-SYNC 1", "192.168.1.9"), None);
    }
}
