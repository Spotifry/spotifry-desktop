use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::time::{Duration, Instant};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::{TryRng, rngs::SysRng};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use super::{KeyId, PORT};

pub(super) const LIFETIME: Duration = Duration::from_secs(120);
const TRIES: u8 = 5;

/// The 6 digits both screens show.
pub fn digits(desktop: &KeyId, phone: &KeyId, secret: &[u8; 32]) -> String {
    let hash = Sha256::new()
        .chain_update(b"spotifry-sync-1")
        .chain_update(desktop)
        .chain_update(phone)
        .chain_update(secret)
        .finalize();
    let first = u32::from_be_bytes([hash[0], hash[1], hash[2], hash[3]]);
    format!("{:06}", first % 1_000_000)
}

/// The phone refuses the whole code if it holds any other kind of address.
fn accepted(address: &Ipv4Addr) -> bool {
    address.is_private() || address.is_link_local()
}

/// Whether a sender is on this network or this computer. Everyone else is ignored.
pub fn is_private(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(a) => accepted(&a) || a.is_loopback(),
        IpAddr::V6(a) => a.is_loopback(),
    }
}

/// The text of the QR code, or `None` with no address the phone accepts.
pub fn qr_text(addresses: &[Ipv4Addr], desktop: &KeyId, secret: &[u8; 32]) -> Option<String> {
    let hosts: Vec<String> = addresses
        .iter()
        .filter(|a| accepted(a))
        .map(Ipv4Addr::to_string)
        .collect();
    (!hosts.is_empty()).then(|| {
        format!(
            "spotifry-sync:1?h={}&p={PORT}&k={}&s={}",
            hosts.join(","),
            URL_SAFE_NO_PAD.encode(desktop),
            URL_SAFE_NO_PAD.encode(secret)
        )
    })
}

/// The addresses a phone on the same network may reach, the default route's first.
pub fn private_addresses() -> Vec<Ipv4Addr> {
    let first = default_route_address();
    let all: Vec<IpAddr> = match if_addrs::get_if_addrs() {
        Ok(all) => all.iter().filter(|i| i.is_oper_up()).map(|i| i.ip()).collect(),
        Err(e) => {
            tracing::warn!("couldn't list this computer's network addresses: {e}");
            first.map(IpAddr::V4).into_iter().collect()
        }
    };
    usable(all.into_iter(), first)
}

fn usable(all: impl Iterator<Item = IpAddr>, first: Option<Ipv4Addr>) -> Vec<Ipv4Addr> {
    let mut found: Vec<Ipv4Addr> = all
        .filter_map(|a| match a {
            IpAddr::V4(a) => Some(a),
            IpAddr::V6(_) => None,
        })
        .filter(accepted)
        .collect();
    found.sort_unstable();
    found.dedup();
    found.sort_by_key(|a| Some(*a) != first);
    found
}

fn default_route_address() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    // connecting a UDP socket sends nothing; it only picks the outgoing address
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(a) => Some(a),
        IpAddr::V6(_) => None,
    }
}

/// One open pairing. Deliberately not `Debug`, so the secret can't reach a log.
pub struct Pairing {
    secret: [u8; 32],
    opened: Instant,
    wrong: u8,
    phone: Option<(KeyId, String)>,
}

impl Pairing {
    pub fn new(now: Instant) -> Pairing {
        let mut secret = [0; 32];
        SysRng
            .try_fill_bytes(&mut secret)
            .expect("the system has no random source");
        Pairing {
            secret,
            opened: now,
            wrong: 0,
            phone: None,
        }
    }

    /// For the QR code.
    pub fn secret(&self) -> &[u8; 32] {
        &self.secret
    }

    /// Whether the right secret would still work.
    pub fn is_open(&self, now: Instant) -> bool {
        self.phone.is_none() && self.wrong < TRIES && now.saturating_duration_since(self.opened) < LIFETIME
    }

    /// True once, for the right secret, in time and before too many wrong tries.
    pub fn try_secret(&mut self, phone: KeyId, name: &str, secret: &[u8], now: Instant) -> bool {
        if !self.is_open(now) {
            return false;
        }
        if !bool::from(self.secret[..].ct_eq(secret)) {
            self.wrong += 1;
            return false;
        }
        self.phone = Some((phone, name.to_owned()));
        true
    }

    /// The phone that gave the secret.
    pub fn waiting(&self) -> Option<(KeyId, String)> {
        self.phone.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_filtered_and_the_default_route_goes_first() {
        let all = [
            "127.0.0.1",
            "192.168.1.5",
            "::1",
            "fe80::1",
            "100.100.0.1",
            "10.0.0.2",
            "10.0.0.2",
            "203.0.113.9",
        ];
        let all = || all.iter().map(|a| a.parse::<IpAddr>().unwrap());
        let (lan, other) = (Ipv4Addr::new(192, 168, 1, 5), Ipv4Addr::new(10, 0, 0, 2));
        assert_eq!(usable(all(), Some(lan)), [lan, other]);
        assert_eq!(usable(all(), None), [other, lan]);
        assert_eq!(usable(all(), Some(Ipv4Addr::new(100, 100, 0, 1))), [other, lan]);
    }
}
