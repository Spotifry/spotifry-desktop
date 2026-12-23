//! Wi-Fi sync with the phone: this computer's key and the pairing code.

mod identity;
mod pairing;

pub use identity::Identity;
pub use pairing::{Pairing, digits, private_addresses, qr_text};

/// SHA-256 of a device's DER SubjectPublicKeyInfo.
pub type KeyId = [u8; 32];

pub const PORT: u16 = 47821;
