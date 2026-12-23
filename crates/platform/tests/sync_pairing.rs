use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use platform::sync::{Identity, KeyId, Pairing, digits, private_addresses, qr_text};
use rcgen::{KeyPair, PKCS_ECDSA_P256_SHA256, PKCS_ECDSA_P384_SHA384, PublicKeyData};
use sha2::{Digest, Sha256};

fn key_file() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sync.key");
    (dir, file)
}

fn stored_key(file: &PathBuf) -> KeyPair {
    KeyPair::from_pem(&std::fs::read_to_string(file).unwrap()).unwrap()
}

#[cfg(unix)]
fn mode(file: &PathBuf) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(file).unwrap().permissions().mode() & 0o777
}

#[test]
fn key_is_p256_and_stays() {
    let (_dir, file) = key_file();
    let first = Identity::open(&file).unwrap();
    let again = Identity::open(&file).unwrap();
    assert!(first.is_new);
    assert!(!again.is_new);
    assert_eq!(first.id, again.id);
    let key = stored_key(&file);
    assert_eq!(key.algorithm(), &PKCS_ECDSA_P256_SHA256);
    assert_eq!(first.id, KeyId::from(Sha256::digest(key.subject_public_key_info())));
    #[cfg(unix)]
    assert_eq!(mode(&file), 0o600);
}

#[cfg(unix)]
#[test]
fn an_existing_key_others_can_read_is_locked_again() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, file) = key_file();
    let id = Identity::open(&file).unwrap().id;
    for loose in [0o644, 0o660, 0o604] {
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(loose)).unwrap();
        assert_eq!(Identity::open(&file).unwrap().id, id);
        assert_eq!(mode(&file), 0o600);
    }
}

#[test]
fn key_is_made_in_a_missing_folder() {
    let (dir, _) = key_file();
    let file = dir.path().join("new/sync.key");
    assert!(Identity::open(&file).unwrap().is_new);
    assert!(file.exists());
}

#[cfg(unix)]
#[test]
fn a_leftover_temp_file_does_not_loosen_the_mode() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, file) = key_file();
    let tmp = dir.path().join("sync.key.tmp");
    std::fs::write(&tmp, "old").unwrap();
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644)).unwrap();
    Identity::open(&file).unwrap();
    assert_eq!(mode(&file), 0o600);
}

#[test]
fn a_damaged_key_is_set_aside_and_replaced() {
    let p384 = KeyPair::generate_for(&PKCS_ECDSA_P384_SHA384).unwrap().serialize_pem();
    for bad in [&b""[..], b"not a key", &[0xff, 0xfe], p384.as_bytes()] {
        let (dir, file) = key_file();
        std::fs::write(&file, bad).unwrap();
        let identity = Identity::open(&file).unwrap();
        assert!(identity.is_new);
        assert_eq!(std::fs::read(dir.path().join("sync.key.broken")).unwrap(), bad);
        assert_eq!(stored_key(&file).algorithm(), &PKCS_ECDSA_P256_SHA256);
        assert_eq!(Identity::open(&file).unwrap().id, identity.id);
    }
}

#[test]
fn an_unreadable_key_is_an_error_and_is_left_alone() {
    let (dir, file) = key_file();
    // a folder in the file's place fails to read with something other than "not found", even as root
    std::fs::create_dir(&file).unwrap();
    assert!(Identity::open(&file).is_err());
    assert!(file.is_dir());
    assert!(!dir.path().join("sync.key.broken").exists());
}

#[cfg(unix)]
#[test]
fn a_key_without_read_permission_is_not_replaced() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, file) = key_file();
    let id = Identity::open(&file).unwrap().id;
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&file).is_ok() {
        return; // root reads it anyway
    }
    assert!(Identity::open(&file).is_err());
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(Identity::open(&file).unwrap().id, id);
}

#[test]
fn a_damaged_key_that_cannot_be_set_aside_is_an_error() {
    let (dir, file) = key_file();
    std::fs::write(&file, "not a key").unwrap();
    std::fs::create_dir_all(dir.path().join("sync.key.broken/in-the-way")).unwrap();
    assert!(Identity::open(&file).is_err());
    assert_eq!(std::fs::read(&file).unwrap(), b"not a key");
}

fn sample() -> serde_json::Value {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../store/tests/fixtures/sync/pairing.json");
    serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
}

fn hex(value: &serde_json::Value) -> [u8; 32] {
    let text = value.as_str().unwrap();
    std::array::from_fn(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
}

#[test]
fn digits_are_fixed() {
    let j = sample();
    let got = digits(&hex(&j["desktop"]), &hex(&j["phone"]), &hex(&j["secret"]));
    assert_eq!(got, j["digits"].as_str().unwrap());
    // from `openssl dgst -sha256`; the number is below 10000, so it needs padding
    let mut secret = [0; 32];
    secret[0] = 41;
    assert_eq!(digits(&[1; 32], &[2; 32], &secret), "005333");
}

#[test]
fn qr_text_reads_back() {
    let j = sample();
    let addresses = [Ipv4Addr::new(192, 168, 1, 20), Ipv4Addr::new(10, 0, 0, 5)];
    let text = qr_text(&addresses, &hex(&j["desktop"]), &hex(&j["secret"])).unwrap();
    assert_eq!(text, j["code"].as_str().unwrap());
    let field = |name: &str| {
        let query = text.strip_prefix("spotifry-sync:1?").unwrap();
        query.split('&').find_map(|p| p.strip_prefix(name)).unwrap()
    };
    assert_eq!(URL_SAFE_NO_PAD.decode(field("k=")).unwrap(), hex(&j["desktop"]));
    assert_eq!(URL_SAFE_NO_PAD.decode(field("s=")).unwrap(), hex(&j["secret"]));
}

fn hosts(addresses: &[[u8; 4]]) -> Option<String> {
    let addresses: Vec<Ipv4Addr> = addresses.iter().map(|a| Ipv4Addr::from(*a)).collect();
    let text = qr_text(&addresses, &[0; 32], &[0; 32])?;
    let rest = text.split_once("h=").unwrap().1;
    Some(rest.split_once('&').unwrap().0.to_owned())
}

#[test]
fn qr_text_holds_only_addresses_the_phone_accepts() {
    let got = hosts(&[
        [127, 0, 0, 1],
        [10, 0, 0, 1],
        [100, 64, 0, 1],
        [8, 8, 8, 8],
        [172, 15, 0, 1],
        [172, 16, 0, 1],
        [172, 31, 255, 255],
        [172, 32, 0, 1],
        [192, 168, 0, 1],
        [169, 254, 1, 1],
        [0, 0, 0, 0],
    ]);
    assert_eq!(
        got.unwrap(),
        "10.0.0.1,172.16.0.1,172.31.255.255,192.168.0.1,169.254.1.1"
    );
}

#[test]
fn no_usable_address_means_no_code() {
    assert_eq!(hosts(&[[8, 8, 8, 8], [127, 0, 0, 1]]), None);
    assert_eq!(hosts(&[]), None);
}

#[test]
fn private_addresses_are_all_accepted_by_the_phone() {
    for a in private_addresses() {
        assert!(a.is_private() || a.is_link_local(), "{a}");
    }
}

const PHONE: KeyId = [7; 32];

fn after(start: Instant, seconds: u64) -> Instant {
    start + Duration::from_secs(seconds)
}

#[test]
fn secret_works_once() {
    let start = Instant::now();
    let mut pairing = Pairing::new(start);
    let secret = *pairing.secret();
    assert!(pairing.waiting().is_none());
    assert!(pairing.try_secret(PHONE, "  Pixel 8 ", &secret, start));
    assert_eq!(pairing.waiting(), Some((PHONE, "  Pixel 8 ".to_owned())));
    assert!(!pairing.try_secret(PHONE, "Pixel 8", &secret, start));
    assert!(!pairing.try_secret([8; 32], "other", &secret, start));
    assert_eq!(pairing.waiting(), Some((PHONE, "  Pixel 8 ".to_owned())));
}

#[test]
fn each_pairing_has_its_own_secret() {
    let now = Instant::now();
    let (a, b) = (Pairing::new(now), Pairing::new(now));
    assert_ne!(a.secret(), b.secret());
    assert_ne!(a.secret(), &[0; 32]);
}

#[test]
fn dies_after_two_minutes() {
    let start = Instant::now();
    let mut pairing = Pairing::new(start);
    let secret = *pairing.secret();
    assert!(!pairing.try_secret(PHONE, "p", &secret, after(start, 120)));
    assert!(!pairing.try_secret(PHONE, "p", &secret, after(start, 121)));
    assert!(pairing.waiting().is_none());
    let mut pairing = Pairing::new(start);
    let secret = *pairing.secret();
    let last = after(start, 120) - Duration::from_millis(1);
    assert!(pairing.try_secret(PHONE, "p", &secret, last));
}

#[test]
fn dies_after_five_wrong_tries() {
    let now = Instant::now();
    for (wrong, works) in [(4, true), (5, false)] {
        let mut pairing = Pairing::new(now);
        let secret = *pairing.secret();
        let mut bad = secret;
        bad[31] ^= 1;
        let mut long = secret.to_vec();
        long.push(0);
        let tries: [&[u8]; 5] = [&bad, &secret[..31], &long, b"", &bad];
        for attempt in &tries[..wrong] {
            assert!(!pairing.try_secret(PHONE, "p", attempt, now));
        }
        assert_eq!(pairing.try_secret(PHONE, "p", &secret, now), works, "{wrong} wrong");
    }
}
