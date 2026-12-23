use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use platform::sync::{Identity, KeyId, PairingState, SyncHost, SyncRefused, SyncServer, Tuning, digits, is_private};
use rcgen::{CertificateParams, KeyPair, PKCS_ECDSA_P256_SHA256, PKCS_ECDSA_P384_SHA384, PublicKeyData};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{ResolvesClientCert, Resumption};
use rustls::crypto::{CryptoProvider, SupportedKxGroup, ring, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::sign::CertifiedKey;
use rustls::version::{TLS12, TLS13};
use rustls::{
    ClientConfig, DigitallySignedStruct, HandshakeKind, ProtocolVersion, SignatureScheme, SupportedProtocolVersion,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::Semaphore;
use tokio::time::{sleep, timeout};
use tokio_rustls::{TlsConnector, client::TlsStream};

const MB: usize = 1024 * 1024;
const BOTH: &[&SupportedProtocolVersion] = &[&TLS13, &TLS12];
const ANY_GROUP: &[&dyn SupportedKxGroup] = &[ring::kx_group::X25519, ring::kx_group::SECP256R1];

/// A sync whose body has `hold` waits until the test adds a permit to `go`.
struct Host {
    paired: Mutex<HashSet<KeyId>>,
    calls: Mutex<Vec<String>>,
    pictures: Mutex<HashMap<String, Vec<u8>>>,
    go: Semaphore,
}

impl Host {
    fn log(&self, line: String) {
        self.calls.lock().unwrap().push(line);
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    async fn called(&self, line: &str) {
        let seen = async {
            while !self.calls().iter().any(|c| c == line) {
                sleep(Duration::from_millis(5)).await;
            }
        };
        timeout(Duration::from_secs(5), seen).await.expect(line);
    }
}

#[async_trait::async_trait]
impl SyncHost for Host {
    fn is_paired(&self, phone: &KeyId) -> bool {
        self.paired.lock().unwrap().contains(phone)
    }

    async fn hello(&self, _: KeyId) -> Value {
        self.log("hello".into());
        json!({"v": 1, "syncId": null, "changed": true})
    }

    async fn sync(&self, _: KeyId, body: Value) -> Result<Value, SyncRefused> {
        let tag = body["tag"].as_str().unwrap_or_default().to_owned();
        self.log(format!("start {tag}"));
        match tag.as_str() {
            "refuse" => return Err(SyncRefused::BadMessage),
            "fail" => return Err(SyncRefused::Failed),
            "panic" => panic!("on purpose"),
            _ => {}
        }
        if body["hold"] == true {
            self.go.acquire().await.unwrap().forget();
        }
        self.log(format!("end {tag}"));
        Ok(json!({"state": "same"}))
    }

    async fn done(&self, _: KeyId, sync_id: String) -> bool {
        self.log(format!("done {sync_id}"));
        sync_id != "unknown"
    }

    async fn picture(&self, hash: String) -> Option<Vec<u8>> {
        self.log("picture".into());
        self.pictures.lock().unwrap().get(&hash).cloned()
    }

    async fn keep_picture(&self, hash: String, bytes: Vec<u8>) -> bool {
        self.log(format!("keep {}", bytes.len()));
        self.pictures.lock().unwrap().insert(hash, bytes);
        true
    }
}

struct Desktop {
    server: SyncServer,
    host: Arc<Host>,
    id: KeyId,
    at: SocketAddr,
    dir: tempfile::TempDir,
}

fn tuning() -> Tuning {
    Tuning {
        addresses: || vec![Ipv4Addr::new(192, 168, 1, 20)],
        // every test phone comes from 127.0.0.1
        per_address: 8,
        ..Tuning::default()
    }
}

async fn desktop() -> Desktop {
    desktop_with(tuning()).await
}

async fn desktop_with(tuning: Tuning) -> Desktop {
    let dir = tempfile::tempdir().unwrap();
    let identity = Identity::open(&dir.path().join("sync.key")).unwrap();
    let id = identity.id;
    let host = Arc::new(Host {
        paired: Mutex::default(),
        calls: Mutex::default(),
        pictures: Mutex::default(),
        go: Semaphore::new(0),
    });
    let any_port = (Ipv4Addr::LOCALHOST, 0).into();
    let server = SyncServer::start_with(identity, "my-pc".into(), host.clone(), any_port, tuning)
        .await
        .unwrap();
    let at = server.address();
    Desktop {
        server,
        host,
        id,
        at,
        dir,
    }
}

impl Desktop {
    /// A phone that is already paired.
    fn phone(&self) -> Phone {
        let phone = Phone::new();
        self.host.paired.lock().unwrap().insert(phone.id);
        phone
    }

    fn unpair(&self, phone: &Phone) {
        self.host.paired.lock().unwrap().remove(&phone.id);
    }

    /// Opens a pairing and returns its secret as the phone reads it.
    fn show_code(&self) -> String {
        let code = self.server.open_pairing().unwrap();
        code.split_once("&s=").unwrap().1.to_owned()
    }

    fn is_showing(&self) -> bool {
        matches!(*self.server.pairing().borrow(), PairingState::Showing { .. })
    }

    fn is(&self, state: PairingState) -> bool {
        *self.server.pairing().borrow() == state
    }
}

#[derive(Debug)]
struct AnyServer(Arc<CryptoProvider>);

impl ServerCertVerifier for AnyServer {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// Sends its certificate whatever the server asks for.
#[derive(Debug)]
struct Always(Arc<CertifiedKey>);

impl ResolvesClientCert for Always {
    fn resolve(&self, _: &[&[u8]], _: &[SignatureScheme]) -> Option<Arc<CertifiedKey>> {
        Some(self.0.clone())
    }

    fn has_certs(&self) -> bool {
        true
    }
}

struct Phone {
    id: KeyId,
    certificate: CertificateDer<'static>,
    key: KeyPair,
}

impl Phone {
    fn new() -> Phone {
        Phone::with(KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).unwrap())
    }

    fn with(key: KeyPair) -> Phone {
        let params = CertificateParams::new(vec!["phone".into()]).unwrap();
        Phone {
            id: Sha256::digest(key.subject_public_key_info()).into(),
            certificate: params.self_signed(&key).unwrap().der().clone(),
            key,
        }
    }

    fn config(
        &self,
        versions: &[&'static SupportedProtocolVersion],
        groups: &[&'static dyn SupportedKxGroup],
        signing_key: Option<&KeyPair>,
    ) -> ClientConfig {
        #[expect(deprecated, reason = "the server uses it too")]
        let provider = Arc::new(CryptoProvider {
            kx_groups: groups.to_vec(),
            ..ring::default_provider()
        });
        let builder = ClientConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(versions)
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AnyServer(provider.clone())));
        let Some(key) = signing_key else {
            return builder.with_no_client_auth();
        };
        let key = PrivateKeyDer::Pkcs8(key.serialize_der().into());
        let key = provider.key_provider.load_private_key(key).unwrap();
        let certified = CertifiedKey::new(vec![self.certificate.clone()], key);
        builder.with_client_cert_resolver(Arc::new(Always(Arc::new(certified))))
    }

    async fn connect(&self, at: SocketAddr) -> std::io::Result<Link> {
        connect(at, self.config(BOTH, ANY_GROUP, Some(&self.key))).await
    }

    /// One request on a connection of its own, as the real phone does.
    async fn ask(&self, at: SocketAddr, method: &str, path: &str, body: &str) -> std::io::Result<Answer> {
        self.connect(at).await?.ask(method, path, body).await
    }

    async fn pair(&self, at: SocketAddr, secret: &str) -> std::io::Result<Answer> {
        let body = json!({"v": 1, "secret": secret, "name": "Pixel 8"}).to_string();
        self.ask(at, "POST", "/v1/pair", &body).await
    }
}

struct Link(TlsStream<TcpStream>);

#[derive(Debug)]
struct Answer {
    status: u16,
    body: Vec<u8>,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

async fn connect(at: SocketAddr, config: ClientConfig) -> std::io::Result<Link> {
    connect_over(TcpStream::connect(at).await?, config).await
}

async fn connect_over(tcp: TcpStream, config: ClientConfig) -> std::io::Result<Link> {
    let name = ServerName::try_from("spotifry-sync").unwrap();
    Ok(Link(TlsConnector::from(Arc::new(config)).connect(name, tcp).await?))
}

fn head(method: &str, path: &str, length: usize) -> String {
    format!("{method} {path} HTTP/1.1\r\nHost: pc\r\nContent-Length: {length}\r\n\r\n")
}

impl Link {
    async fn send(&mut self, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
        self.0.write_all(bytes.as_ref()).await?;
        self.0.flush().await
    }

    async fn ask(&mut self, method: &str, path: &str, body: &str) -> std::io::Result<Answer> {
        self.send(head(method, path, body.len()) + body).await?;
        self.answer().await
    }

    async fn answer(&mut self) -> std::io::Result<Answer> {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(self.0.read_u8().await?);
        }
        let head = String::from_utf8(head).unwrap().to_lowercase();
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        let length = head.lines().find_map(|l| l.strip_prefix("content-length: "));
        let mut body = vec![0; length.map_or(0, |l| l.parse().unwrap())];
        self.0.read_exact(&mut body).await?;
        Ok(Answer { status, body })
    }

    /// Waits for the server to close, and fails if it says anything first.
    async fn closed(&mut self) {
        let end = timeout(Duration::from_secs(5), self.0.read_u8()).await;
        assert!(end.expect("still open").is_err(), "got a byte instead of the end");
    }
}

fn sync(tag: &str) -> String {
    json!({"v": 1, "tag": tag}).to_string()
}

fn held(tag: &str) -> String {
    json!({"v": 1, "tag": tag, "hold": true}).to_string()
}

/// Long enough for the server to have read what was just sent.
async fn settle() {
    sleep(Duration::from_millis(300)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn paired_key_gets_in() {
    let d = desktop().await;
    let phone = d.phone();
    let p256: &[&dyn SupportedKxGroup] = &[ring::kx_group::SECP256R1];
    for (version, groups) in [(&TLS13, ANY_GROUP), (&TLS12, ANY_GROUP), (&TLS12, p256), (&TLS13, p256)] {
        let config = phone.config(&[version], groups, Some(&phone.key));
        let mut link = connect(d.at, config).await.unwrap();
        let answer = link.ask("GET", "/v1/hello", "").await.unwrap();
        assert_eq!(answer.status, 200);
        assert_eq!(answer.json()["changed"], true);
        assert_eq!(link.0.get_ref().1.protocol_version(), Some(version.version));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_two_key_exchanges_are_offered() {
    let d = desktop().await;
    let phone = d.phone();
    for version in BOTH {
        let config = phone.config(&[version], &[ring::kx_group::SECP384R1], Some(&phone.key));
        assert!(connect(d.at, config).await.is_err());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn refused_in_the_handshake() {
    let d = desktop().await;
    let removed = d.phone();
    assert_eq!(removed.ask(d.at, "GET", "/v1/hello", "").await.unwrap().status, 200);
    d.unpair(&removed);
    let p384 = Phone::with(KeyPair::generate_for(&PKCS_ECDSA_P384_SHA384).unwrap());
    d.host.paired.lock().unwrap().insert(p384.id);
    let stranger = Phone::new();
    let paired = d.phone();
    for version in BOTH {
        let cases = [
            ("removed", removed.config(&[version], ANY_GROUP, Some(&removed.key))),
            ("unknown", stranger.config(&[version], ANY_GROUP, Some(&stranger.key))),
            ("P-384", p384.config(&[version], ANY_GROUP, Some(&p384.key))),
            ("no certificate", paired.config(&[version], ANY_GROUP, None)),
        ];
        for (what, config) in cases {
            // with TLS 1.3 the phone only learns it was refused when it reads
            let answer = match connect(d.at, config).await {
                Ok(mut link) => link.ask("GET", "/v1/hello", "").await,
                Err(e) => Err(e),
            };
            assert!(answer.is_err(), "{what} got in");
        }
    }
    assert_eq!(d.host.calls(), ["hello"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_signature_is_refused() {
    let d = desktop().await;
    let phone = d.phone();
    let other = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).unwrap();
    for version in BOTH {
        let config = phone.config(&[version], ANY_GROUP, Some(&other));
        let answer = match connect(d.at, config).await {
            Ok(mut link) => link.ask("GET", "/v1/hello", "").await,
            Err(e) => Err(e),
        };
        assert!(answer.is_err());
    }
    assert!(d.host.calls().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn plain_http_and_tls_1_1_are_refused() {
    let d = desktop().await;
    let mut hello = vec![0x16, 3, 1, 0, 0, 1, 0, 0, 0, 3, 2];
    hello.extend([7; 32]);
    // everything but the version is fine: ECDHE-ECDSA-AES128-GCM, P-256, uncompressed points, ECDSA with SHA-256
    hello.extend([0, 0, 2, 0xc0, 0x2b, 1, 0, 0, 22]);
    hello.extend([0, 10, 0, 4, 0, 2, 0, 23]);
    hello.extend([0, 11, 0, 2, 1, 0]);
    hello.extend([0, 13, 0, 4, 0, 2, 4, 3]);
    hello[4] = (hello.len() - 5) as u8;
    hello[8] = (hello.len() - 9) as u8;
    for (request, alert) in [
        (&b"GET /v1/hello HTTP/1.1\r\nHost: pc\r\n\r\n"[..], None),
        (&hello, Some(70)),
    ] {
        let mut tcp = TcpStream::connect(d.at).await.unwrap();
        tcp.write_all(request).await.unwrap();
        let mut got = Vec::new();
        _ = timeout(Duration::from_secs(5), tcp.read_to_end(&mut got))
            .await
            .expect("still open");
        assert!(got.is_empty() || got[0] == 0x15, "not an alert: {got:?}");
        if alert.is_some() {
            assert_eq!(got.last().copied(), alert, "not a protocol version alert");
        }
    }
    assert!(d.host.calls().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn never_resumes() {
    let d = desktop().await;
    let phone = d.phone();
    for version in BOTH {
        let mut config = phone.config(&[version], ANY_GROUP, Some(&phone.key));
        config.resumption = Resumption::in_memory_sessions(8);
        for _ in 0..3 {
            let mut link = connect(d.at, config.clone()).await.unwrap();
            assert_eq!(link.ask("GET", "/v1/hello", "").await.unwrap().status, 200);
            let tls = link.0.get_ref().1;
            assert_eq!(tls.handshake_kind(), Some(HandshakeKind::Full));
            if version.version == ProtocolVersion::TLSv1_3 {
                assert_eq!(tls.tls13_tickets_received(), 0);
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_removed_during_a_connection_gets_nothing_more() {
    let d = desktop().await;
    let phone = d.phone();
    let mut link = phone.connect(d.at).await.unwrap();
    assert_eq!(link.ask("GET", "/v1/hello", "").await.unwrap().status, 200);
    d.unpair(&phone);
    assert_eq!(link.ask("GET", "/v1/hello", "").await.unwrap().status, 403);
    link.closed().await;
    assert_eq!(d.host.calls(), ["hello"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_removed_during_its_request_gets_nothing() {
    let d = desktop().await;
    let phone = d.phone();
    // while its body arrives
    let mut link = phone.connect(d.at).await.unwrap();
    let body = sync("late");
    link.send(head("POST", "/v1/sync", body.len())).await.unwrap();
    settle().await;
    d.unpair(&phone);
    link.send(&body).await.unwrap();
    assert_eq!(link.answer().await.unwrap().status, 403);
    assert!(d.host.calls().is_empty());
    // while the host works on the answer
    let phone = d.phone();
    let mut link = phone.connect(d.at).await.unwrap();
    link.send(head("POST", "/v1/sync", held("a").len()) + &held("a"))
        .await
        .unwrap();
    d.host.called("start a").await;
    d.unpair(&phone);
    d.host.go.add_permits(1);
    assert_eq!(link.answer().await.unwrap().status, 403);
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_key_while_pairing_reaches_only_pair() {
    let d = desktop().await;
    let secret = d.show_code();
    let stranger = Phone::new();
    let picture = format!("/v1/picture/{}", "a".repeat(64));
    for (method, path) in [
        ("GET", "/v1/hello"),
        ("POST", "/v1/sync"),
        ("POST", "/v1/done"),
        ("GET", &picture),
        ("PUT", &picture),
        ("GET", "/v1/pair"),
        ("GET", "/v1/pair/../hello"),
        ("GET", "/"),
    ] {
        let answer = stranger.ask(d.at, method, path, &sync("x")).await.unwrap();
        assert_eq!(answer.status, 403, "{method} {path}");
        assert!(answer.body.is_empty());
    }
    assert!(d.host.calls().is_empty());
    assert_eq!(stranger.pair(d.at, &secret).await.unwrap().status, 200);
    // the secret is right, but the desktop's user has not said yes
    assert_eq!(stranger.ask(d.at, "GET", "/v1/hello", "").await.unwrap().status, 403);
    assert!(d.host.calls().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn paired_only_after_yes() {
    let d = desktop().await;
    assert!(d.is(PairingState::Closed));
    let secret = d.show_code();
    assert!(d.is_showing());
    let phone = Phone::new();
    let answer = phone.pair(d.at, &secret).await.unwrap();
    assert_eq!((answer.status, answer.json()), (200, json!({"name": "my-pc"})));
    let raw: [u8; 32] = URL_SAFE_NO_PAD.decode(&secret).unwrap().try_into().unwrap();
    assert!(d.is(PairingState::Confirm {
        phone: phone.id,
        name: "Pixel 8".into(),
        digits: digits(&d.id, &phone.id, &raw),
    }));
    let state = async || phone.ask(d.at, "GET", "/v1/pair", "").await.unwrap().json();
    assert_eq!(state().await, json!({"state": "waiting"}));
    d.host.paired.lock().unwrap().insert(phone.id);
    assert_eq!(state().await, json!({"state": "waiting"}));
    assert!(d.server.answer_pairing(phone.id, true));
    assert!(d.is(PairingState::Closed));
    assert_eq!(state().await, json!({"state": "paired"}));
    assert_eq!(phone.ask(d.at, "GET", "/v1/hello", "").await.unwrap().status, 200);
    assert!(!d.server.answer_pairing(phone.id, false));
    assert_eq!(state().await, json!({"state": "paired"}));
}

#[tokio::test(flavor = "multi_thread")]
async fn no_means_refused() {
    let d = desktop().await;
    let phone = Phone::new();
    let secret = d.show_code();
    assert_eq!(phone.pair(d.at, &secret).await.unwrap().status, 200);
    assert!(d.server.answer_pairing(phone.id, false));
    let answer = phone.ask(d.at, "GET", "/v1/pair", "").await.unwrap();
    assert_eq!(answer.json(), json!({"state": "refused"}));
    assert_eq!(phone.pair(d.at, &secret).await.unwrap().status, 403);
    assert!(phone.ask(d.at, "GET", "/v1/hello", "").await.unwrap().status == 403);
    assert!(d.is(PairingState::Closed));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_used_secret_shuts_everyone_else_out() {
    let d = desktop().await;
    let secret = d.show_code();
    let (phone, thief) = (Phone::new(), Phone::new());
    let mut early = thief.connect(d.at).await.unwrap();
    let mut early_too = thief.connect(d.at).await.unwrap();
    let mut early_three = thief.connect(d.at).await.unwrap();
    assert_eq!(phone.pair(d.at, &secret).await.unwrap().status, 200);
    let body = json!({"v": 1, "secret": secret, "name": "thief"}).to_string();
    assert_eq!(early.ask("POST", "/v1/pair", &body).await.unwrap().status, 403);
    assert_eq!(early_too.ask("GET", "/v1/pair", "").await.unwrap().status, 403);
    // refused for its key, before its body is looked at
    assert_eq!(early_three.ask("POST", "/v1/pair", "{").await.unwrap().status, 403);
    assert!(thief.ask(d.at, "GET", "/v1/pair", "").await.is_err());
    // a paired phone gets in, but this pairing is not its own
    let other = d.phone();
    assert_eq!(other.ask(d.at, "GET", "/v1/pair", "").await.unwrap().status, 403);
    assert_eq!(phone.ask(d.at, "GET", "/v1/pair", "").await.unwrap().status, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn five_wrong_secrets_end_the_pairing() {
    let d = desktop().await;
    let secret = d.show_code();
    let phone = Phone::new();
    let mut open = phone.connect(d.at).await.unwrap();
    for (what, body) in [
        ("not JSON", "{".to_owned()),
        ("not an object", "[1]".into()),
        ("no secret", json!({"v": 1, "name": "p"}).to_string()),
        ("no name", json!({"v": 1, "secret": secret}).to_string()),
        ("empty name", json!({"v": 1, "secret": secret, "name": ""}).to_string()),
        (
            "long name",
            json!({"v": 1, "secret": secret, "name": "é".repeat(101)}).to_string(),
        ),
        ("control", json!({"v": 1, "secret": secret, "name": "a\nb"}).to_string()),
    ] {
        let answer = phone.ask(d.at, "POST", "/v1/pair", &body).await.unwrap();
        assert_eq!(answer.status, 400, "{what}");
    }
    let old = json!({"v": 2, "secret": secret, "name": "p"}).to_string();
    let answer = phone.ask(d.at, "POST", "/v1/pair", &old).await.unwrap();
    assert_eq!((answer.status, answer.json()), (426, json!({"v": 1})));
    assert!(d.is_showing());
    for wrong in ["", "AAAA", "not base64!", &secret[1..], &"A".repeat(43)] {
        assert!(d.is_showing());
        assert_eq!(phone.pair(d.at, wrong).await.unwrap().status, 403);
    }
    assert!(d.is(PairingState::Expired));
    let body = json!({"v": 1, "secret": secret, "name": "p"}).to_string();
    assert_eq!(open.ask("POST", "/v1/pair", &body).await.unwrap().status, 403);
    assert!(phone.pair(d.at, &secret).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_name_of_200_bytes_is_accepted() {
    let d = desktop().await;
    let body = json!({"v": 1, "secret": d.show_code(), "name": "é".repeat(100)}).to_string();
    let answer = Phone::new().ask(d.at, "POST", "/v1/pair", &body).await.unwrap();
    assert_eq!(answer.status, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_code_replaces_the_old_one_and_closing_ends_it() {
    let d = desktop().await;
    let old = d.show_code();
    let new = d.show_code();
    let phone = Phone::new();
    assert_eq!(phone.pair(d.at, &old).await.unwrap().status, 403);
    d.server.close_pairing();
    assert!(d.is(PairingState::Closed));
    assert!(phone.pair(d.at, &new).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_counts_only_for_the_phone_it_was_given_for() {
    let d = desktop().await;
    let (first, second) = (Phone::new(), Phone::new());
    assert_eq!(first.pair(d.at, &d.show_code()).await.unwrap().status, 200);
    let secret = d.show_code();
    assert!(!d.server.answer_pairing(first.id, true));
    assert_eq!(second.pair(d.at, &secret).await.unwrap().status, 200);
    for yes in [true, false] {
        assert!(!d.server.answer_pairing(first.id, yes));
        let answer = second.ask(d.at, "GET", "/v1/pair", "").await.unwrap();
        assert_eq!(answer.json(), json!({"state": "waiting"}));
    }
    assert!(d.server.pairing().borrow().clone() != PairingState::Closed);
    assert!(d.server.answer_pairing(second.id, true));
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_closes_the_pairing() {
    for confirm in [false, true] {
        let d = desktop().await;
        let state = d.server.pairing();
        let secret = d.show_code();
        if confirm {
            assert_eq!(Phone::new().pair(d.at, &secret).await.unwrap().status, 200);
        }
        d.server.stop();
        assert!(*state.borrow() == PairingState::Closed);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn no_address_means_no_code() {
    let d = desktop_with(Tuning {
        addresses: Vec::new,
        ..Tuning::default()
    })
    .await;
    assert!(d.server.open_pairing().is_none());
    assert!(d.is(PairingState::Closed));
    assert!(Phone::new().ask(d.at, "GET", "/v1/pair", "").await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn answers_and_statuses() {
    let d = desktop().await;
    let phone = d.phone();
    let mut link = phone.connect(d.at).await.unwrap();
    let hash = "0123456789abcdef".repeat(4);
    let picture = format!("/v1/picture/{hash}");
    let upper = format!("/v1/picture/{}", hash.to_uppercase());
    let done = |id: &str| json!({"syncId": id}).to_string();
    for (method, path, body, status) in [
        ("POST", "/v1/sync", sync("ok"), 200),
        ("POST", "/v1/sync", sync("refuse"), 400),
        ("POST", "/v1/sync", sync("fail"), 500),
        ("POST", "/v1/sync", sync("panic"), 500),
        ("POST", "/v1/sync", "nonsense".into(), 400),
        ("POST", "/v1/sync", "[]".into(), 400),
        ("POST", "/v1/sync", "{}".into(), 426),
        ("POST", "/v1/sync", json!({"v": 2}).to_string(), 426),
        ("POST", "/v1/done", done("s1"), 200),
        ("POST", "/v1/done", done("unknown"), 500),
        ("POST", "/v1/done", "{}".into(), 400),
        ("GET", &picture, String::new(), 404),
        ("PUT", &picture, "bytes".into(), 200),
        ("GET", &picture, String::new(), 200),
        ("GET", "/v1/picture/../../etc/passwd", String::new(), 400),
        ("GET", "/v1/picture/abc", String::new(), 400),
        ("PUT", &upper, "bytes".into(), 400),
        ("GET", &format!("{picture}0"), String::new(), 400),
        ("GET", "/v1/nothing", String::new(), 404),
        ("GET", "/", String::new(), 404),
        ("GET", "/v1/sync", String::new(), 405),
        ("POST", "/v1/hello", String::new(), 405),
        ("DELETE", &picture, String::new(), 405),
        ("PUT", "/v1/pair", String::new(), 405),
    ] {
        let answer = link.ask(method, path, &body).await.unwrap();
        assert_eq!(answer.status, status, "{method} {path} {body}");
        if status == 426 {
            assert_eq!(answer.json(), json!({"v": 1}));
        }
    }
    assert_eq!(link.ask("GET", &picture, "").await.unwrap().body, b"bytes");
    let calls = d.host.calls();
    assert_eq!(calls.iter().filter(|c| *c == "picture").count(), 3);
    assert_eq!(calls.iter().filter(|c| c.starts_with("keep")).count(), 1);
    assert_eq!(calls.iter().filter(|c| c.starts_with("start")).count(), 4);
}

/// Sends `size` bytes without saying how many there are.
async fn send_uncounted(link: &mut Link, method: &str, path: &str, size: usize) {
    let head = format!("{method} {path} HTTP/1.1\r\nHost: pc\r\nTransfer-Encoding: chunked\r\n\r\n");
    link.send(head + &format!("{size:x}\r\n")).await.unwrap();
    for piece in vec![b' '; size].chunks(MB) {
        link.send(piece).await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn too_big_is_cut_off() {
    let d = desktop().await;
    let phone = d.phone();
    let picture = format!("/v1/picture/{}", "a".repeat(64));
    for (method, path, limit) in [
        ("POST", "/v1/sync", 32 * MB),
        ("PUT", &*picture, 4 * MB),
        ("POST", "/v1/done", 4096),
        ("POST", "/v1/pair", 4096),
    ] {
        let mut link = phone.connect(d.at).await.unwrap();
        link.send(head(method, path, limit + 1)).await.unwrap();
        assert_eq!(link.answer().await.unwrap().status, 413, "{path} by its header");
        link.closed().await;
        let mut link = phone.connect(d.at).await.unwrap();
        send_uncounted(&mut link, method, path, limit + 1).await;
        assert_eq!(link.answer().await.unwrap().status, 413, "{path} by its bytes");
        link.closed().await;
    }
    assert!(d.host.calls().is_empty());

    let mut largest = sync("largest");
    largest += &" ".repeat(32 * MB - largest.len());
    assert_eq!(phone.ask(d.at, "POST", "/v1/sync", &largest).await.unwrap().status, 200);
    let largest = "x".repeat(4 * MB);
    assert_eq!(phone.ask(d.at, "PUT", &picture, &largest).await.unwrap().status, 200);
    assert_eq!(phone.ask(d.at, "GET", &picture, "").await.unwrap().body.len(), 4 * MB);
    d.host
        .pictures
        .lock()
        .unwrap()
        .insert("a".repeat(64), vec![0; 4 * MB + 1]);
    assert_eq!(phone.ask(d.at, "GET", &picture, "").await.unwrap().status, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_key_sends_at_most_4_kb() {
    let d = desktop().await;
    let secret = d.show_code();
    let stranger = Phone::new();
    let mut link = stranger.connect(d.at).await.unwrap();
    link.send(head("POST", "/v1/pair", 4097)).await.unwrap();
    assert_eq!(link.answer().await.unwrap().status, 413);
    link.closed().await;
    let mut link = stranger.connect(d.at).await.unwrap();
    // refused before any of the body is read
    link.send(head("POST", "/v1/sync", 32 * MB)).await.unwrap();
    assert_eq!(link.answer().await.unwrap().status, 403);
    link.closed().await;
    let full = json!({"v": 1, "secret": secret, "name": "p"}).to_string();
    let answer = stranger.ask(d.at, "POST", "/v1/pair", &format!("{full:4096}")).await;
    assert_eq!(answer.unwrap().status, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn endless_headers_are_cut_off() {
    let d = desktop().await;
    let phone = d.phone();
    let mut link = phone.connect(d.at).await.unwrap();
    let request = format!(
        "GET /v1/hello HTTP/1.1\r\nHost: pc\r\nX: {}\r\n\r\n",
        "x".repeat(20_000)
    );
    link.send(request).await.unwrap();
    assert_eq!(link.answer().await.unwrap().status, 431);
    assert!(d.host.calls().is_empty());
}

fn quick() -> Tuning {
    let second = Duration::from_secs(1);
    Tuning {
        handshake: second,
        first_request: second,
        idle: second,
        stall: second,
        ..tuning()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn slow_client_is_dropped() {
    let d = desktop_with(quick()).await;
    let phone = d.phone();
    let mut no_handshake = TcpStream::connect(d.at).await.unwrap();
    let mut no_request = phone.connect(d.at).await.unwrap();
    let mut slow_headers = phone.connect(d.at).await.unwrap();
    let trickle = async {
        // every byte is progress, but the headers have one limit for all of them
        for byte in head("GET", "/v1/hello", 0).bytes().cycle() {
            if slow_headers.send([byte]).await.is_err() {
                return;
            }
            sleep(Duration::from_millis(100)).await;
        }
    };
    let others = async {
        for _ in 0..4 {
            assert_eq!(phone.ask(d.at, "GET", "/v1/hello", "").await.unwrap().status, 200);
            sleep(Duration::from_millis(100)).await;
        }
    };
    let quiet = async {
        let mut got = Vec::new();
        _ = no_handshake.read_to_end(&mut got).await;
        no_request.closed().await;
    };
    let all = async { tokio::join!(trickle, others, quiet) };
    timeout(Duration::from_secs(5), all).await.expect("still open");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_shipped_limits() {
    let t = Tuning::default();
    let limits = [t.handshake, t.first_request, t.idle, t.stall, t.stranger, t.recheck];
    assert_eq!(limits.map(|d| d.as_secs()), [10, 10, 60, 30, 240, 5]);
    assert_eq!(t.per_address, 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_idle_connection_is_closed_after_its_own_limit() {
    let d = desktop_with(Tuning {
        idle: Duration::from_millis(2500),
        ..quick()
    })
    .await;
    let phone = d.phone();
    let mut link = phone.connect(d.at).await.unwrap();
    assert_eq!(link.ask("GET", "/v1/hello", "").await.unwrap().status, 200);
    // longer than the first request may take
    sleep(Duration::from_millis(1500)).await;
    assert_eq!(link.ask("GET", "/v1/hello", "").await.unwrap().status, 200);
    let start = std::time::Instant::now();
    link.closed().await;
    assert!(start.elapsed() > Duration::from_secs(2));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_body_gets_through_and_a_stalled_one_does_not() {
    let d = desktop_with(quick()).await;
    let phone = d.phone();
    let body = sync("slow");
    let mut link = phone.connect(d.at).await.unwrap();
    link.send(head("POST", "/v1/sync", body.len())).await.unwrap();
    let start = std::time::Instant::now();
    for piece in body.as_bytes().chunks(2) {
        sleep(Duration::from_millis(250)).await;
        link.send(piece).await.unwrap();
    }
    assert!(start.elapsed() > Duration::from_secs(2));
    assert_eq!(link.answer().await.unwrap().status, 200);

    let mut link = phone.connect(d.at).await.unwrap();
    link.send(head("POST", "/v1/sync", 100) + "{").await.unwrap();
    let start = std::time::Instant::now();
    link.closed().await;
    assert!(start.elapsed() > Duration::from_millis(900));
    assert_eq!(d.host.calls(), ["start slow", "end slow"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_busy_host_is_not_a_slow_client() {
    let d = desktop_with(quick()).await;
    let phone = d.phone();
    let mut link = phone.connect(d.at).await.unwrap();
    link.send(head("POST", "/v1/sync", held("a").len()) + &held("a"))
        .await
        .unwrap();
    sleep(Duration::from_millis(2500)).await;
    d.host.go.add_permits(1);
    assert_eq!(link.answer().await.unwrap().status, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_reads_nothing_is_dropped() {
    let d = desktop_with(quick()).await;
    let phone = d.phone();
    d.host.pictures.lock().unwrap().insert("a".repeat(64), vec![0; 4 * MB]);
    let mut stuck = Vec::new();
    for _ in 0..8 {
        let mut link = phone.connect(d.at).await.unwrap();
        // more answers than the network buffers can hold
        for _ in 0..4 {
            link.send(head("GET", &format!("/v1/picture/{}", "a".repeat(64)), 0))
                .await
                .unwrap();
        }
        stuck.push(link);
    }
    let answer = timeout(Duration::from_secs(5), phone.ask(d.at, "GET", "/v1/hello", "")).await;
    assert_eq!(answer.expect("no free place").unwrap().status, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stranger_cannot_keep_a_connection() {
    let d = desktop_with(Tuning {
        stranger: Duration::from_secs(1),
        recheck: Duration::from_millis(200),
        ..tuning()
    })
    .await;
    let secret = d.show_code();
    let (stranger, phone) = (Phone::new(), Phone::new());
    let mut kept = stranger.connect(d.at).await.unwrap();
    kept.send(head("POST", "/v1/pair", 4000)).await.unwrap();
    let mut link = phone.connect(d.at).await.unwrap();
    let body = json!({"v": 1, "secret": secret, "name": "p"}).to_string();
    assert_eq!(link.ask("POST", "/v1/pair", &body).await.unwrap().status, 200);
    d.host.paired.lock().unwrap().insert(phone.id);
    kept.closed().await;
    // the one that was paired meanwhile stays
    assert_eq!(link.ask("GET", "/v1/hello", "").await.unwrap().status, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_phone_cannot_keep_its_connections() {
    let d = desktop_with(Tuning {
        recheck: Duration::from_millis(200),
        ..tuning()
    })
    .await;
    let (phone, other) = (d.phone(), d.phone());
    let mut busy = phone.connect(d.at).await.unwrap();
    busy.send(head("POST", "/v1/sync", held("a").len()) + &held("a"))
        .await
        .unwrap();
    d.host.called("start a").await;
    let mut kept = vec![busy];
    for _ in 0..7 {
        let mut link = phone.connect(d.at).await.unwrap();
        link.send(head("POST", "/v1/sync", 32 * MB) + "{").await.unwrap();
        kept.push(link);
    }
    // paired phones stay, however often they are checked
    sleep(Duration::from_secs(1)).await;
    for link in &mut kept {
        link.send(" ").await.unwrap();
        assert!(timeout(Duration::from_millis(20), link.0.read_u8()).await.is_err());
    }
    d.unpair(&phone);
    for link in &mut kept {
        link.closed().await;
    }
    let answer = timeout(Duration::from_secs(5), other.ask(d.at, "GET", "/v1/hello", "")).await;
    assert_eq!(answer.expect("no free place").unwrap().status, 200);
    // the host call that had started still ends
    d.host.go.add_permits(1);
    d.host.called("end a").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn at_most_three_connections_from_one_address() {
    let d = desktop_with(Tuning {
        per_address: Tuning::default().per_address,
        ..tuning()
    })
    .await;
    let phone = d.phone();
    let mut open = Vec::new();
    for _ in 0..3 {
        // silent ones count too, before any TLS
        open.push(TcpStream::connect(d.at).await.unwrap());
    }
    settle().await;
    let mut fourth = TcpStream::connect(d.at).await.unwrap();
    let end = timeout(Duration::from_secs(5), fourth.read(&mut [0; 16])).await;
    assert!(matches!(end.expect("still open"), Ok(0) | Err(_)));
    // only Linux lets a client use the rest of 127/8 as it is
    #[cfg(target_os = "linux")]
    {
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.bind((Ipv4Addr::new(127, 0, 0, 2), 0).into()).unwrap();
        let tcp = socket.connect(d.at).await.unwrap();
        let config = phone.config(BOTH, ANY_GROUP, Some(&phone.key));
        let mut link = connect_over(tcp, config).await.unwrap();
        assert_eq!(link.ask("GET", "/v1/hello", "").await.unwrap().status, 200);
    }
    open.pop();
    settle().await;
    assert_eq!(phone.ask(d.at, "GET", "/v1/hello", "").await.unwrap().status, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn at_most_eight_connections() {
    let d = desktop().await;
    let phone = d.phone();
    let mut open = Vec::new();
    for _ in 0..8 {
        open.push(phone.connect(d.at).await.unwrap());
    }
    let mut ninth = Box::pin(phone.ask(d.at, "GET", "/v1/hello", ""));
    assert!(timeout(Duration::from_millis(500), &mut ninth).await.is_err());
    open.pop();
    let answer = timeout(Duration::from_secs(5), ninth).await.expect("no free place");
    assert_eq!(answer.unwrap().status, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_overtaken_request_never_reaches_the_host() {
    let d = desktop().await;
    let phone = d.phone();
    let (mut a, mut b, mut c) = (
        phone.connect(d.at).await.unwrap(),
        phone.connect(d.at).await.unwrap(),
        phone.connect(d.at).await.unwrap(),
    );
    a.send(head("POST", "/v1/sync", held("a").len()) + &held("a"))
        .await
        .unwrap();
    d.host.called("start a").await;
    b.send(head("POST", "/v1/sync", sync("b").len()) + &sync("b"))
        .await
        .unwrap();
    settle().await;
    let done = json!({"syncId": "c"}).to_string();
    c.send(head("POST", "/v1/done", done.len()) + &done).await.unwrap();
    settle().await;
    assert_eq!(d.host.calls(), ["start a"]);
    // another phone has a turn of its own
    let other = d.phone().ask(d.at, "POST", "/v1/sync", &sync("other")).await;
    assert_eq!(other.unwrap().status, 200);
    d.host.go.add_permits(1);
    assert_eq!(a.answer().await.unwrap().status, 200);
    assert_eq!(b.answer().await.unwrap().status, 409);
    assert_eq!(c.answer().await.unwrap().status, 200);
    assert_eq!(
        d.host.calls(),
        ["start a", "start other", "end other", "end a", "done c"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_request_is_parsed_in_its_turn_and_told_at_once_when_overtaken() {
    let d = desktop().await;
    let phone = d.phone();
    let mut a = phone.connect(d.at).await.unwrap();
    a.send(head("POST", "/v1/sync", held("a").len()) + &held("a"))
        .await
        .unwrap();
    d.host.called("start a").await;
    let mut b = phone.connect(d.at).await.unwrap();
    b.send(head("POST", "/v1/sync", 8) + "nonsense").await.unwrap();
    // not 400 yet: nothing is parsed before its turn
    assert!(timeout(Duration::from_millis(500), b.0.read_u8()).await.is_err());
    let mut c = phone.connect(d.at).await.unwrap();
    c.send(head("POST", "/v1/sync", 8) + "nonsense").await.unwrap();
    let answer = timeout(Duration::from_secs(2), b.answer()).await;
    assert_eq!(answer.expect("still waiting").unwrap().status, 409);
    assert_eq!(d.host.calls(), ["start a"]);
    d.host.go.add_permits(1);
    assert_eq!(a.answer().await.unwrap().status, 200);
    assert_eq!(c.answer().await.unwrap().status, 400);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_body_that_ends_after_a_newer_request_is_overtaken() {
    let d = desktop().await;
    let phone = d.phone();
    let mut old = phone.connect(d.at).await.unwrap();
    let body = sync("old");
    old.send(head("POST", "/v1/sync", body.len()) + &body[..5])
        .await
        .unwrap();
    settle().await;
    let new = phone.ask(d.at, "POST", "/v1/sync", &sync("new")).await.unwrap();
    assert_eq!(new.status, 200);
    old.send(&body[5..]).await.unwrap();
    assert_eq!(old.answer().await.unwrap().status, 409);
    assert_eq!(d.host.calls(), ["start new", "end new"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_whose_connection_drops_while_waiting_is_dropped() {
    let d = desktop().await;
    let phone = d.phone();
    let mut a = phone.connect(d.at).await.unwrap();
    a.send(head("POST", "/v1/sync", held("a").len()) + &held("a"))
        .await
        .unwrap();
    d.host.called("start a").await;
    let mut b = phone.connect(d.at).await.unwrap();
    b.send(head("POST", "/v1/sync", sync("b").len()) + &sync("b"))
        .await
        .unwrap();
    settle().await;
    drop(b);
    settle().await;
    d.host.go.add_permits(1);
    assert_eq!(a.answer().await.unwrap().status, 200);
    settle().await;
    assert_eq!(d.host.calls(), ["start a", "end a"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_call_keeps_the_turn_when_its_connection_drops() {
    let d = desktop().await;
    let phone = d.phone();
    let mut a = phone.connect(d.at).await.unwrap();
    a.send(head("POST", "/v1/sync", held("a").len()) + &held("a"))
        .await
        .unwrap();
    d.host.called("start a").await;
    drop(a);
    settle().await;
    let mut b = phone.connect(d.at).await.unwrap();
    b.send(head("POST", "/v1/sync", sync("b").len()) + &sync("b"))
        .await
        .unwrap();
    settle().await;
    assert_eq!(d.host.calls(), ["start a"]);
    d.host.go.add_permits(1);
    assert_eq!(b.answer().await.unwrap().status, 200);
    assert_eq!(d.host.calls(), ["start a", "end a", "start b", "end b"]);
}

#[test]
fn public_addresses_are_ignored() {
    for (address, private) in [
        ("8.8.8.8", false),
        ("10.0.0.1", true),
        ("11.0.0.1", false),
        ("172.15.255.255", false),
        ("172.16.0.1", true),
        ("172.31.255.255", true),
        ("172.32.0.1", false),
        ("192.168.0.1", true),
        ("192.169.0.1", false),
        ("169.254.0.1", true),
        ("127.0.0.1", true),
        ("100.64.0.1", false),
        ("0.0.0.0", false),
        ("::1", true),
        ("::ffff:192.168.0.1", true),
        ("::ffff:8.8.8.8", false),
        ("fe80::1", false),
        ("2001:db8::1", false),
    ] {
        assert_eq!(is_private(address.parse().unwrap()), private, "{address}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn find_answers_only_the_right_question() {
    let d = desktop().await;
    let phone = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    for wrong in [
        "SPOTIFRY-SYNC 1",
        "SPOTIFRY-SYNC 1??",
        "spotifry-sync 1?",
        "SPOTIFRY-SYNC 2?",
        "",
        "SPOTIFRY-SYNC 1?\n",
    ] {
        phone.send_to(wrong.as_bytes(), d.at).await.unwrap();
    }
    phone.send_to(b"SPOTIFRY-SYNC 1?", d.at).await.unwrap();
    let mut answer = [0; 64];
    let (length, from) = timeout(Duration::from_secs(5), phone.recv_from(&mut answer))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(answer[..length], *format!("SPOTIFRY-SYNC 1 {}", d.at.port()).as_bytes());
    assert_eq!(from, d.at);
    assert!(
        timeout(Duration::from_millis(300), phone.recv_from(&mut answer))
            .await
            .is_err()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_taken_find_port_does_not_stop_the_server() {
    let first = desktop().await;
    let at = first.at;
    let phone = first.phone();
    let (dir, host) = (first.dir, first.host);
    first.server.stop();
    let _taken = UdpSocket::bind(at).await.unwrap();
    let identity = Identity::open(&dir.path().join("sync.key")).unwrap();
    let _server = SyncServer::start_with(identity, "my-pc".into(), host, at, tuning())
        .await
        .unwrap();
    assert_eq!(phone.ask(at, "GET", "/v1/hello", "").await.unwrap().status, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_frees_the_port_and_ends_connections() {
    let Desktop {
        mut server,
        host,
        at,
        dir,
        ..
    } = desktop().await;
    let phone = Phone::new();
    host.paired.lock().unwrap().insert(phone.id);
    for round in 0..10 {
        let mut link = phone.connect(at).await.unwrap();
        assert_eq!(link.ask("GET", "/v1/hello", "").await.unwrap().status, 200);
        if round % 2 == 0 {
            server.stop()
        } else {
            drop(server)
        }
        let refused = TcpStream::connect(at).await.unwrap_err();
        assert_eq!(refused.kind(), std::io::ErrorKind::ConnectionRefused);
        let identity = Identity::open(&dir.path().join("sync.key")).unwrap();
        server = SyncServer::start_with(identity, "my-pc".into(), host.clone(), at, tuning())
            .await
            .unwrap();
        link.closed().await;
        // the search socket is free again too
        let asker = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        asker.send_to(b"SPOTIFRY-SYNC 1?", at).await.unwrap();
        timeout(Duration::from_secs(5), asker.recv_from(&mut [0; 64]))
            .await
            .unwrap()
            .unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_call_keeps_the_turn_over_a_restart() {
    let Desktop {
        server, host, at, dir, ..
    } = desktop().await;
    let phone = Phone::new();
    host.paired.lock().unwrap().insert(phone.id);
    let mut link = phone.connect(at).await.unwrap();
    link.send(head("POST", "/v1/sync", held("a").len()) + &held("a"))
        .await
        .unwrap();
    host.called("start a").await;
    server.stop();
    let identity = Identity::open(&dir.path().join("sync.key")).unwrap();
    let _server = SyncServer::start_with(identity, "my-pc".into(), host.clone(), at, tuning())
        .await
        .unwrap();
    let mut link = phone.connect(at).await.unwrap();
    link.send(head("POST", "/v1/sync", sync("b").len()) + &sync("b"))
        .await
        .unwrap();
    settle().await;
    assert_eq!(host.calls(), ["start a"]);
    host.go.add_permits(1);
    assert_eq!(link.answer().await.unwrap().status, 200);
    assert_eq!(host.calls(), ["start a", "end a", "start b", "end b"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_name_the_phone_would_refuse_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let d = desktop().await;
    for name in ["", "a\tb", &"x".repeat(201)] {
        let identity = Identity::open(&dir.path().join("sync.key")).unwrap();
        let at = (Ipv4Addr::LOCALHOST, 0).into();
        let started = SyncServer::start(identity, name.into(), d.host.clone(), at).await;
        assert_eq!(started.err().unwrap().kind(), std::io::ErrorKind::InvalidInput);
    }
}
