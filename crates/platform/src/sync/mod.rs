//! Wi-Fi sync with the phone: this computer's key, the pairing code and the listener paired phones use.

mod desk;
mod find;
mod identity;
mod name;
mod pairing;
mod routes;
mod server;
mod timing;
mod tls;
mod turns;

pub use desk::PairingState;
pub use identity::Identity;
pub use name::computer_name;
pub use pairing::{Pairing, digits, is_private, private_addresses, qr_text};
pub use server::{SyncHost, SyncRefused, SyncServer};
#[doc(hidden)]
pub use timing::Tuning;

/// SHA-256 of a device's DER SubjectPublicKeyInfo.
pub type KeyId = [u8; 32];

pub const PORT: u16 = 47821;
