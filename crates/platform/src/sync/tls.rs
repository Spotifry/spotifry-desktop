use std::fmt;
use std::io;
use std::sync::Arc;

use rustls::client::danger::HandshakeSignatureValid;
use rustls::crypto::{CryptoProvider, ring, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::server::{NoServerSessionStorage, ParsedCertificate};
use rustls::version::{TLS12, TLS13};
use rustls::{DigitallySignedStruct, DistinguishedName, Error, ServerConfig, SignatureScheme};
use sha2::{Digest, Sha256};

use super::{Identity, KeyId};

/// How the DER of every uncompressed P-256 public key starts; the 64 bytes of the point follow.
const P256_START: [u8; 27] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce,
    0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00, 0x04,
];

/// The key id in a phone's certificate, or `None` unless it holds a P-256 key.
pub(super) fn key_id(certificate: &CertificateDer<'_>) -> Option<KeyId> {
    // read by the same parser as the signature check, so both see the same key
    let key = ParsedCertificate::try_from(certificate).ok()?.subject_public_key_info();
    let is_p256 = key.starts_with(&P256_START) && key.len() == P256_START.len() + 64;
    is_p256.then(|| Sha256::digest(&key).into())
}

pub(super) type Trusts = Box<dyn Fn(&KeyId) -> bool + Send + Sync>;

/// Lets in the keys `trusts` accepts. The certificate's names, dates and issuer mean nothing here.
struct KeyCheck {
    trusts: Trusts,
    provider: Arc<CryptoProvider>,
}

impl fmt::Debug for KeyCheck {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("KeyCheck")
    }
}

impl ClientCertVerifier for KeyCheck {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        certificate: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        match key_id(certificate) {
            Some(id) if (self.trusts)(&id) => Ok(ClientCertVerified::assertion()),
            Some(_) => Err(Error::General("this key is not paired".into())),
            None => Err(Error::General("not a P-256 certificate".into())),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        verify_tls12_signature(message, certificate, signature, algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        verify_tls13_signature(message, certificate, signature, algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

pub(super) fn config(identity: Identity, trusts: Trusts) -> io::Result<ServerConfig> {
    #[expect(
        deprecated,
        reason = "it lacks post-quantum key exchange, and the format allows only these two"
    )]
    let mut provider = ring::default_provider();
    provider.kx_groups = vec![ring::kx_group::X25519, ring::kx_group::SECP256R1];
    let provider = Arc::new(provider);
    let certificate = vec![CertificateDer::from(identity.certificate_der)];
    let key = PrivateKeyDer::Pkcs8(identity.key_der.into());
    let mut config = ServerConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&TLS13, &TLS12])
        .and_then(|config| {
            config
                .with_client_cert_verifier(Arc::new(KeyCheck { trusts, provider }))
                .with_single_cert(certificate, key)
        })
        .map_err(io::Error::other)?;
    // a resumed connection would skip the key check
    config.session_storage = Arc::new(NoServerSessionStorage {});
    config.send_tls13_tickets = 0;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(config)
}
