use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use rcgen::{CertificateParams, KeyPair, PKCS_ECDSA_P256_SHA256, PublicKeyData};
use sha2::{Digest, Sha256};

use super::KeyId;

/// This computer's sync key. Deliberately not `Debug`, so the key can't reach a log.
pub struct Identity {
    pub id: KeyId,
    /// The key was made by this `open`, so pairings saved for an older one are dead.
    pub is_new: bool,
    #[cfg_attr(not(test), expect(dead_code, reason = "for the TLS listener"))]
    pub(crate) certificate_der: Vec<u8>,
    #[cfg_attr(not(test), expect(dead_code, reason = "for the TLS listener"))]
    pub(crate) key_der: Vec<u8>,
}

impl Identity {
    /// Reads the key in `file`, making one if the file is missing or damaged.
    pub fn open(file: &Path) -> io::Result<Identity> {
        // any other read error is returned: a passing fault must not unpair every phone
        let stored = match std::fs::read(file) {
            Ok(bytes) => {
                lock_down(file)?;
                let key = parse(&bytes);
                if key.is_none() {
                    std::fs::rename(file, with_suffix(file, ".broken"))?;
                }
                key
            }
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        let is_new = stored.is_none();
        let key = match stored {
            Some(key) => key,
            None => KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).map_err(io::Error::other)?,
        };
        // phones pin the public key, so the certificate can be made afresh every time
        let certificate = CertificateParams::new(vec!["spotifry-sync".into()])
            .and_then(|params| params.self_signed(&key))
            .map_err(io::Error::other)?;
        if is_new {
            write(file, &key.serialize_pem())?;
        }
        Ok(Identity {
            id: Sha256::digest(key.subject_public_key_info()).into(),
            is_new,
            certificate_der: certificate.der().to_vec(),
            key_der: key.serialize_der(),
        })
    }
}

fn parse(bytes: &[u8]) -> Option<KeyPair> {
    let key = KeyPair::from_pem(std::str::from_utf8(bytes).ok()?).ok()?;
    (key.algorithm() == &PKCS_ECDSA_P256_SHA256).then_some(key)
}

/// Takes the key away from other users, for a file restored or copied with a looser mode.
#[cfg(unix)]
fn lock_down(file: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if std::fs::metadata(file)?.permissions().mode() & 0o077 == 0 {
        return Ok(());
    }
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
fn lock_down(_: &Path) -> io::Result<()> {
    Ok(())
}

fn with_suffix(file: &Path, suffix: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

fn write(file: &Path, pem: &str) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = with_suffix(file, ".tmp");
    // the mode only applies to a file this call creates
    match std::fs::remove_file(&tmp) {
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut out = opts.open(&tmp)?;
    out.write_all(pem.as_bytes())?;
    // a crash must not leave an empty key behind, which would unpair every phone
    out.sync_all()?;
    drop(out);
    std::fs::rename(&tmp, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn certificate_and_key_belong_to_the_id() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sync.key");
        for _ in 0..2 {
            let identity = Identity::open(&file).unwrap();
            let key = KeyPair::try_from(identity.key_der.as_slice()).unwrap();
            let spki = key.subject_public_key_info();
            assert_eq!(identity.id, KeyId::from(Sha256::digest(&spki)));
            assert!(identity.certificate_der.windows(spki.len()).any(|w| w == spki));
        }
    }
}
