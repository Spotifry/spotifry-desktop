//! Wi-Fi sync in the running app, with a phone in Rust that speaks the message format over the real listener.

use app::testkit::{Harness, sync_options};
use app::{Msg, NavMsg, PairProblem, PhoneSync, Route, SyncCmd, SyncOptions, SyncStatus, SyncView};
use engine::id;
use model::{PlaylistId, Song, SongId};
use platform::sync::{Identity, KeyId, PairingState};
use rcgen::{CertificateParams, KeyPair, PKCS_ECDSA_P256_SHA256, PublicKeyData};
use reqwest::{Method, Response, StatusCode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};
use store::{Changes, DataPaths, Listen, PickedArtist, Reply, SongNote, Store};

const A: &str = "aaaaaaaaaaa";
const B: &str = "bbbbbbbbbbb";
const JPEG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 1];
const JPEG_2: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 2];

fn hex(id: &KeyId) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < end, "waited 10 s for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

/// Sync on a temp folder without the rest of the app. `stop` and `start` are what a restart does.
struct Desktop {
    sync: Option<PhoneSync>,
    store: Store,
    options: SyncOptions,
    rt: tokio::runtime::Runtime,
    dir: tempfile::TempDir,
}

impl Desktop {
    fn new() -> Desktop {
        let dir = tempfile::tempdir().unwrap();
        let mut d = Desktop {
            sync: None,
            store: Store::open(DataPaths::at(dir.path().to_path_buf())).unwrap(),
            options: sync_options(),
            rt: runtime(),
            dir,
        };
        d.start();
        d
    }

    fn start(&mut self) {
        self.sync = Some(PhoneSync::start(
            self.rt.handle(),
            self.store.clone(),
            self.options.clone(),
        ));
    }

    fn stop(&mut self) {
        self.sync = None;
        let at = self.options.at;
        until("the port to close", || TcpListener::bind(at).is_ok());
    }

    fn sync(&self) -> &PhoneSync {
        self.sync.as_ref().unwrap()
    }

    fn view(&self) -> SyncView {
        self.sync().view().borrow().clone()
    }

    fn cancel(&self) {
        self.sync().send(SyncCmd::CancelPairing(self.view().attempt));
    }

    /// Nothing is shown but the number of the last attempt.
    fn is_blank(&self) -> bool {
        self.view()
            == SyncView {
                attempt: self.view().attempt,
                ..SyncView::default()
            }
    }

    fn is_open(&self) -> bool {
        TcpStream::connect(self.options.at).is_ok()
    }

    fn becomes(&self, status: SyncStatus) {
        until(&format!("{status:?}"), || self.view().status == status);
    }

    fn backups(&self) -> Vec<std::path::PathBuf> {
        let dir = std::fs::read_dir(self.dir.path().join("sync-backups"));
        dir.map_or(vec![], |d| d.map(|f| f.unwrap().path()).collect())
    }
}

#[derive(Debug, PartialEq)]
enum End {
    Cut,
    Same,
    Applied,
    Waiting,
}

/// Another library behind the phone's half of the format.
struct Phone {
    store: Store,
    id: KeyId,
    pc: String,
    http: reqwest::Client,
    at: SocketAddr,
    rt: tokio::runtime::Runtime,
}

impl Phone {
    fn new(options: &SyncOptions) -> Phone {
        let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).unwrap();
        let certificate = CertificateParams::new(vec!["phone".into()])
            .unwrap()
            .self_signed(&key)
            .unwrap();
        let pem = certificate.pem() + &key.serialize_pem();
        let http = reqwest::Client::builder()
            .use_rustls_tls()
            .identity(reqwest::Identity::from_pem(pem.as_bytes()).unwrap())
            .danger_accept_invalid_certs(true)
            // a connection per request, as the real phone does
            .pool_max_idle_per_host(0)
            .no_proxy()
            .build()
            .unwrap();
        Phone {
            store: Store::in_memory(),
            id: Sha256::digest(key.subject_public_key_info()).into(),
            pc: String::new(),
            http,
            at: options.at,
            rt: runtime(),
        }
    }

    /// The answer with its body unread; dropping it cuts the connection.
    fn send(&self, method: Method, path: &str, body: Vec<u8>) -> reqwest::Result<Response> {
        let url = format!("https://{}{path}", self.at);
        self.rt.block_on(self.http.request(method, url).body(body).send())
    }

    fn body(&self, r: Response) -> Vec<u8> {
        self.rt.block_on(r.bytes()).unwrap().to_vec()
    }

    fn json(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let r = self.send(method, path, body.to_string().into()).unwrap();
        (r.status(), serde_json::from_slice(&self.body(r)).unwrap_or(Value::Null))
    }

    fn hello(&self) -> Value {
        let (status, hello) = self.json(Method::GET, "/v1/hello", Value::Null);
        assert_eq!(status, 200);
        hello
    }

    fn show_code(&mut self, sync: &PhoneSync) {
        sync.pair();
        until("the code", || sync.view().borrow().code.is_some());
        self.scan(sync);
    }

    fn scan(&mut self, sync: &PhoneSync) {
        let code = sync.view().borrow().code.clone().unwrap();
        let (_, secret) = code.split_once("&s=").unwrap();
        let hello = json!({"v": 1, "secret": secret, "name": "Pixel 8"});
        assert_eq!(self.json(Method::POST, "/v1/pair", hello).0, 200);
        until(
            "the digits",
            || matches!(&sync.view().borrow().pairing, PairingState::Confirm { phone, .. } if *phone == self.id),
        );
    }

    fn asks_until_answered(&self) -> Value {
        loop {
            let (_, answer) = self.json(Method::GET, "/v1/pair", Value::Null);
            if answer["state"] != "waiting" {
                return answer["state"].clone();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// `key` is the desktop's `sync.key`.
    fn pair(&mut self, sync: &PhoneSync, key: &Path) {
        self.show_code(sync);
        sync.send(SyncCmd::AnswerPairing(self.id, true));
        assert_eq!(self.asks_until_answered(), "paired");
        self.pc = hex(&Identity::open(key).unwrap().id);
        self.store.sync_add_peer(&self.pc, "pc").unwrap();
    }

    fn sync(&self) -> End {
        self.sync_cut(0)
    }

    /// One sync that loses its connection after message step `cut`. 6 is after the phone applied and before `done`.
    fn sync_cut(&self, cut: u8) -> End {
        self.hello();
        if cut == 1 {
            return End::Cut;
        }
        let (mut first, mut answer) = (false, None);
        let (reply, out) = loop {
            let out = self.store.sync_send(&self.pc, first).unwrap();
            let mut body = serde_json::to_value(&out.changes).unwrap();
            body["v"] = 1.into();
            body["syncId"] = json!(out.sync_id);
            if let Some(token) = answer.take() {
                body["answer"] = json!({"token": token, "remove": true});
            }
            let r = self.send(Method::POST, "/v1/sync", body.to_string().into()).unwrap();
            assert_eq!(r.status(), 200);
            if cut == 2 {
                return End::Cut;
            }
            let mut body: Value = serde_json::from_slice(&self.body(r)).unwrap();
            match body["state"].as_str().unwrap() {
                "same" => return End::Same,
                "waiting" => return End::Waiting,
                "restart" => first = true,
                "ask" => answer = Some(body["token"].clone()),
                "apply" => {
                    let details: Changes = serde_json::from_value(json!({"songs": body["songs"]})).unwrap();
                    let reply = Reply {
                        sync_id: body["syncId"].as_str().unwrap().into(),
                        ops: serde_json::from_value(body["ops"].take()).unwrap(),
                        copy: serde_json::from_value(body["copy"].take()).unwrap(),
                        assign: serde_json::from_value(body["assign"].take()).unwrap(),
                        songs: details.songs,
                        want: serde_json::from_value(body["want"].take()).unwrap(),
                    };
                    break (reply, out);
                }
                other => panic!("{other}"),
            }
        };
        if cut == 3 {
            return End::Cut;
        }
        for hash in self.store.sync_receive(&self.pc, reply.clone(), out).unwrap() {
            let r = self.send(Method::GET, &format!("/v1/picture/{hash}"), vec![]).unwrap();
            assert_eq!(r.status(), 200);
            self.store.sync_keep_picture(&hash, &self.body(r)).unwrap();
        }
        for hash in &reply.want {
            let bytes = self.store.sync_picture(hash).unwrap();
            let r = self.send(Method::PUT, &format!("/v1/picture/{hash}"), bytes).unwrap();
            assert_eq!(r.status(), 200);
        }
        if cut == 4 {
            return End::Cut;
        }
        self.store.sync_done(&self.pc, &reply.sync_id, 5).unwrap();
        if cut == 6 {
            return End::Cut;
        }
        let r = self.send(
            Method::POST,
            "/v1/done",
            json!({"syncId": reply.sync_id}).to_string().into(),
        );
        assert_eq!(r.unwrap().status(), 200);
        if cut == 5 { End::Cut } else { End::Applied }
    }
}

fn paired() -> (Desktop, Phone) {
    let d = Desktop::new();
    let mut phone = Phone::new(&d.options);
    phone.pair(d.sync(), &d.store.paths.sync_key());
    (d, phone)
}

fn song(id: &str) -> Song {
    app::testkit::song(id)
}

fn playlist(s: &Store, name: &str, songs: &[&str]) -> PlaylistId {
    let p = s.db.create_playlist(name, 1).unwrap();
    for id in songs {
        s.db.upsert_song(&song(id)).unwrap();
        s.db.add_to_playlist(p, id, 1).unwrap();
    }
    p
}

fn names(s: &Store) -> Vec<String> {
    let mut names: Vec<String> = s.db.all_playlists().unwrap().into_iter().map(|p| p.name).collect();
    names.sort();
    names
}

fn named(s: &Store, name: &str) -> PlaylistId {
    let all = s.db.all_playlists().unwrap();
    all.into_iter().find(|p| p.name == name).unwrap().id
}

fn note(s: &Store, id: &str, text: &str, at: i64) {
    s.db.upsert_song(&song(id)).unwrap();
    s.db.put_note(&SongNote {
        song_id: SongId(id.into()),
        text: text.into(),
        edited_at: at,
    })
    .unwrap();
}

fn cover(s: &Store, p: PlaylistId, file: &str, bytes: &[u8]) {
    std::fs::create_dir_all(s.paths.playlist_covers()).unwrap();
    std::fs::write(s.paths.playlist_covers().join(file), bytes).unwrap();
    s.db.set_cover(p, Some(file)).unwrap();
}

/// The library without what differs between two runs or devices: a playlist's random id.
fn library(s: &Store, peer: &str) -> Vec<String> {
    let items = s.sync_library(peer).unwrap().items;
    let ids: Vec<(String, String)> = (items.iter())
        .filter(|((kind, _), _)| kind == "playlist")
        .map(|((_, id), v)| (id.clone(), v["name"].to_string()))
        .collect();
    let mut all: Vec<String> = (items.iter())
        .map(|((kind, key), value)| {
            let line = format!("{kind} {key} {value}");
            ids.iter().fold(line, |line, (id, name)| line.replace(id, name))
        })
        .collect();
    all.sort();
    all
}

#[test]
fn listens_only_when_needed() {
    let mut d = Desktop::new();
    std::thread::sleep(Duration::from_millis(200));
    assert!(!d.is_open());
    assert_eq!(d.view(), SyncView::default());
    assert!(!d.store.paths.sync_key().exists(), "no key before the first pairing");

    d.sync().pair();
    until("the code", || d.view().code.is_some());
    assert!(d.is_open());
    assert!(matches!(d.view().pairing, PairingState::Showing { .. }));
    d.cancel();
    until("the port to close", || !d.is_open());
    // the view follows a moment after the port
    until("the view to be empty", || d.is_blank());

    // refused: the phone can still read that, then the port closes
    let mut phone = Phone::new(&d.options);
    phone.show_code(d.sync());
    d.sync().send(SyncCmd::AnswerPairing([9; 32], true));
    d.sync().send(SyncCmd::AnswerPairing(phone.id, false));
    assert_eq!(phone.asks_until_answered(), "refused");
    until("the port to close", || !d.is_open());
    assert!(d.view().phones.is_empty() && d.backups().is_empty());

    phone.pair(d.sync(), &d.store.paths.sync_key());
    assert!(d.view().code.is_none());
    d.stop();
    d.start();
    d.becomes(SyncStatus::Listening);
    assert_eq!(d.view().phones, [(phone.id, "Pixel 8".into(), None)]);
    assert_eq!(phone.sync(), End::Applied);
    until("the time of the sync", || d.view().phones[0].2.is_some());

    // another key: the pairings made with the old one are dead
    d.stop();
    std::fs::remove_file(d.store.paths.sync_key()).unwrap();
    d.start();
    let end = Instant::now() + Duration::from_millis(500);
    while Instant::now() < end {
        assert!(!d.is_open());
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(d.store.sync_peers().unwrap().is_empty());
    assert_eq!(d.view(), SyncView::default());
}

#[test]
fn no_address_shows_no_code() {
    let mut d = Desktop::new();
    d.stop();
    d.options.tuning.addresses = Vec::new;
    d.start();
    d.sync().pair();
    until("the reason", || d.view().problem == Some(PairProblem::NoAddress));
    assert!(d.view().code.is_none() && d.view().pairing == PairingState::Closed);
    until("the port to close", || !d.is_open());
    d.cancel();
    until("the reason to go", || d.is_blank());
}

#[test]
fn backup_is_saved_before_the_first_sync() {
    let d = Desktop::new();
    playlist(&d.store, "Road trip", &[A, B]);
    let mut phone = Phone::new(&d.options);
    playlist(&phone.store, "Gym", &[B]);

    // a file where the folder should be
    let folder = d.dir.path().join("sync-backups");
    std::fs::write(&folder, "x").unwrap();
    phone.show_code(d.sync());
    d.sync().send(SyncCmd::AnswerPairing(phone.id, true));
    assert_eq!(phone.asks_until_answered(), "refused");
    until("the reason", || d.view().problem == Some(PairProblem::NoBackup));
    assert!(d.view().phones.is_empty() && d.store.sync_peers().unwrap().is_empty());

    std::fs::remove_file(&folder).unwrap();
    phone.pair(d.sync(), &d.store.paths.sync_key());
    assert_eq!(d.view().problem, None);
    let today = jiff::Zoned::now().date();
    assert_eq!(d.backups(), [folder.join(format!("spotifry-backup-{today}.zip"))]);
    assert_eq!(phone.sync(), End::Applied);
    assert_eq!(names(&d.store), ["Gym", "Road trip"]);

    // pairing again on the same day keeps the older backup
    phone.pair(d.sync(), &d.store.paths.sync_key());
    assert_eq!(d.backups().len(), 2);
    let (first, _) = d
        .store
        .backups("t")
        .read_from(&d.backups().into_iter().min_by_key(|p| p.as_os_str().len()).unwrap())
        .unwrap();
    assert_eq!(first.playlists.len(), 1);
}

#[test]
fn cut_at_each_step() {
    let run = |cut: u8| {
        let (d, phone) = paired();
        let trip = playlist(&d.store, "Road trip", &[A, B]);
        cover(&d.store, trip, "c.jpg", JPEG);
        note(&d.store, A, "from the computer", 600);
        let gym = playlist(&phone.store, "Gym", &[B]);
        cover(&phone.store, gym, "p.jpg", JPEG_2);
        note(&phone.store, B, "from the phone", 700);
        phone
            .store
            .db
            .insert_listen(&Listen {
                started_at: 9000,
                song_id: SongId(A.into()),
                seconds_heard: 100,
                skipped: false,
            })
            .unwrap();
        let sync = || {
            if cut > 0 {
                assert_eq!(phone.sync_cut(cut), End::Cut);
            }
            assert!(matches!(phone.sync(), End::Applied | End::Same));
        };
        sync();
        assert_eq!(
            library(&phone.store, &phone.pc),
            library(&d.store, &hex(&phone.id)),
            "cut {cut}, first"
        );

        // the second sync has a removal, an edit and a new cover to lose
        d.store.db.delete_note(A).unwrap();
        d.store.db.rename_playlist(named(&d.store, "Gym"), "Gym 2").unwrap();
        cover(&phone.store, named(&phone.store, "Road trip"), "q.jpg", JPEG_2);
        phone.store.settings.set_name("Ana");
        sync();
        let both = [library(&phone.store, &phone.pc), library(&d.store, &hex(&phone.id))];
        assert_eq!(both[0], both[1], "cut {cut}, second");
        assert_eq!(phone.sync(), End::Same);
        assert_eq!(phone.hello()["changed"], false);
        both[1].clone()
    };
    let whole = run(0);
    assert!(whole.iter().any(|i| i.contains("Gym 2")) && whole.iter().any(|i| i.contains("Ana")));
    for cut in 1..=6 {
        assert_eq!(run(cut), whole, "cut {cut}");
    }
}

#[test]
fn a_bad_message_changes_nothing() {
    let (d, phone) = paired();
    for bad in [
        json!({"v": 1, "syncId": 5}),
        json!({"v": 1, "syncId": null, "set": 5}),
        json!({"v": 1, "syncId": null, "answer": {"token": 1}}),
        json!({"v": 1, "syncId": null, "set": [{"kind": "song", "key": "x", "value": null}]}),
    ] {
        assert_eq!(phone.json(Method::POST, "/v1/sync", bad.clone()).0, 400, "{bad}");
    }
    until("the status", || matches!(d.view().status, SyncStatus::Failed(_)));
    assert_eq!(phone.sync(), End::Applied);
    d.becomes(SyncStatus::Listening);
}

#[test]
fn unpair_works_while_connected() {
    let (d, phone) = paired();
    playlist(&phone.store, "Gym", &[B]);
    assert_eq!(phone.sync(), End::Applied);
    note(&phone.store, A, "late", 5);
    // applied on the phone, and the computer was not told yet
    assert_eq!(phone.sync_cut(6), End::Cut);
    let open = phone.rt.block_on(tokio::net::TcpStream::connect(d.options.at)).unwrap();
    d.sync().send(SyncCmd::Unpair(phone.id));
    until("the phone to go", || d.view().phones.is_empty());
    let refused = phone.send(Method::GET, "/v1/hello", vec![]);
    assert!(refused.is_err() || refused.unwrap().status() == 403);
    until("the port to close", || !d.is_open());
    until("its rows to go", || d.store.sync_peers().unwrap().is_empty());
    assert_eq!(names(&d.store), ["Gym"]);
    assert_eq!(d.store.db.note(A).unwrap(), None);
    drop(open);
}

#[test]
fn big_removal_waits_for_an_answer() {
    let ids: Vec<String> = (0..60).map(|n| format!("song{n:07}")).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    for remove in [true, false] {
        let (d, phone) = paired();
        playlist(&d.store, "Big", &ids);
        assert_eq!(phone.sync(), End::Applied);
        phone.store.db.delete_playlist(named(&phone.store, "Big")).unwrap();
        for _ in 0..2 {
            assert_eq!(phone.sync(), End::Waiting);
            assert_eq!(d.view().asking.unwrap().1.playlists, 1);
            assert_eq!(names(&d.store), ["Big"]);
        }
        d.sync().send(SyncCmd::Remove(phone.id, remove));
        until("the question to close", || d.view().asking.is_none());
        assert_eq!(phone.sync(), End::Applied);
        let left: &[&str] = if remove { &[] } else { &["Big"] };
        assert_eq!(names(&d.store), left);
        assert_eq!(names(&phone.store), left);
        assert_eq!(d.view().asking, None);
    }
}

/// Another phone paired with the same desktop.
fn second_phone(d: &Desktop) -> Phone {
    let mut phone = Phone::new(&d.options);
    phone.pair(d.sync(), &d.store.paths.sync_key());
    phone
}

#[test]
fn an_answer_counts_only_for_its_phone() {
    let ids: Vec<String> = (0..60).map(|n| format!("song{n:07}")).collect();
    let (d, one) = paired();
    let two = second_phone(&d);
    for name in ["Big", "Large"] {
        playlist(&d.store, name, &ids.iter().map(String::as_str).collect::<Vec<_>>());
    }
    for (phone, name) in [(&one, "Big"), (&two, "Large")] {
        assert_eq!(phone.sync(), End::Applied);
        phone.store.db.delete_playlist(named(&phone.store, name)).unwrap();
        assert_eq!(phone.sync(), End::Waiting);
    }
    let asks = |phone: &Phone| d.view().asking.is_some_and(|(id, _)| id == phone.id);
    assert!(asks(&one));
    d.sync().send(SyncCmd::Remove(two.id, true));
    d.sync().send(SyncCmd::Remove(one.id, true));
    d.sync().send(SyncCmd::Remove(one.id, true));
    until("the second question", || asks(&two));
    std::thread::sleep(Duration::from_millis(100));
    assert!(asks(&two));
    assert_eq!(two.sync(), End::Waiting);
    assert_eq!(one.sync(), End::Applied);
    assert_eq!(names(&d.store), ["Large"]);
}

#[test]
fn two_phones_at_once_both_get_everything() {
    let (d, one) = paired();
    let two = second_phone(&d);
    playlist(&d.store, "Road trip", &[A, B]);
    std::thread::scope(|t| {
        for (phone, name) in [(&one, "one"), (&two, "two")] {
            t.spawn(move || {
                for n in 0..5 {
                    playlist(&phone.store, &format!("{name} {n}"), &[A]);
                    assert_eq!(phone.sync(), End::Applied);
                }
            });
        }
    });
    one.sync();
    two.sync();
    one.sync();
    assert_eq!(names(&d.store).len(), 11);
    for phone in [&one, &two] {
        assert_eq!(names(&phone.store), names(&d.store));
        assert_eq!(phone.sync(), End::Same);
    }
}

#[test]
fn a_phone_that_cannot_be_saved_is_refused() {
    let d = Desktop::new();
    let sql = rusqlite::Connection::open(d.store.paths.music_db()).unwrap();
    sql.execute_batch("CREATE TRIGGER no BEFORE INSERT ON sync_peers BEGIN SELECT RAISE(ABORT, 'no'); END")
        .unwrap();
    let mut phone = Phone::new(&d.options);
    phone.show_code(d.sync());
    d.sync().send(SyncCmd::AnswerPairing(phone.id, true));
    assert_eq!(phone.asks_until_answered(), "refused");
    until("the reason", || d.view().problem == Some(PairProblem::NotSaved));
    assert!(d.view().phones.is_empty());
    sql.execute_batch("DROP TRIGGER no").unwrap();
    phone.pair(d.sync(), &d.store.paths.sync_key());
    assert_eq!(d.view().problem, None);
}

#[test]
fn a_cancel_counts_until_the_phone_is_saved() {
    let d = Desktop::new();
    let mut phone = Phone::new(&d.options);
    phone.show_code(d.sync());
    d.sync().send(SyncCmd::AnswerPairing(phone.id, true));
    d.cancel();
    assert_eq!(phone.asks_until_answered(), "refused");
    until("the page to close", || d.view().pairing == PairingState::Closed);
    assert!(d.view().phones.is_empty() && d.store.sync_peers().unwrap().is_empty());

    // the cancel before doesn't count for the next pairing, and one after it is saved changes nothing
    phone.pair(d.sync(), &d.store.paths.sync_key());
    d.cancel();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(d.view().phones.len(), 1);
    assert_ne!(phone.sync(), End::Waiting);
}

#[test]
fn unreadable_phones_are_read_again() {
    let (mut d, phone) = paired();
    d.stop();
    let sql = rusqlite::Connection::open(d.store.paths.music_db()).unwrap();
    sql.execute_batch("ALTER TABLE sync_peers RENAME TO away").unwrap();
    d.start();
    std::thread::sleep(Duration::from_secs(1));
    assert!(!d.is_open());
    sql.execute_batch("ALTER TABLE away RENAME TO sync_peers").unwrap();
    d.becomes(SyncStatus::Listening);
    assert_ne!(phone.sync(), End::Waiting);
}

/// Everything a sync may write, as it is on disk.
fn on_disk(root: &Path) -> (Vec<String>, [String; 3]) {
    let store = Store::open(DataPaths::at(root.to_path_buf())).unwrap();
    let files = ["settings.json", "trims.json", "restore_pending.json"];
    let text = files.map(|f| std::fs::read_to_string(root.join(f)).unwrap_or_default());
    (library(&store, "nobody"), text)
}

#[test]
fn a_restore_waits_for_the_sync_and_then_nothing_writes() {
    let (mut d, one) = paired();
    let two = second_phone(&d);
    let old = d.store.backups("t").build(1).unwrap();
    for (phone, name) in [(&one, "one"), (&two, "two")] {
        assert_eq!(phone.sync(), End::Applied);
        playlist(&phone.store, name, &[A]);
        phone.store.settings.set_name(name);
    }
    // planned and applied on the second phone, so only its `done` is missing
    assert_eq!(two.sync_cut(6), End::Cut);
    let post = |phone: &Phone, path: &str, body: Value| {
        let r = phone.send(Method::POST, path, body.to_string().into());
        r.is_ok_and(|r| r.status() == 200)
    };
    let out = one.store.sync_send(&one.pc, false).unwrap();
    let mut plan = serde_json::to_value(&out.changes).unwrap();
    plan["v"] = 1.into();
    plan["syncId"] = json!(out.sync_id);
    let done = json!({"syncId": two.store.sync_news(&two.pc).unwrap().0});

    // the plan stands still at its first write, and the done waits behind it
    let hold = rusqlite::Connection::open(d.store.paths.music_db()).unwrap();
    hold.execute_batch("BEGIN IMMEDIATE").unwrap();
    std::thread::scope(|t| {
        t.spawn(|| post(&one, "/v1/sync", plan));
        d.becomes(SyncStatus::Syncing);
        std::thread::sleep(Duration::from_millis(200));
        let second = t.spawn(|| post(&two, "/v1/done", done));
        std::thread::sleep(Duration::from_millis(200));
        let sync = d.sync().clone();
        let mut stop = std::pin::pin!(sync.stop());
        let early = async { tokio::time::timeout(Duration::from_millis(300), &mut stop).await };
        assert!(d.rt.block_on(early).is_err());
        assert!(!d.is_open());
        hold.execute_batch("COMMIT").unwrap();
        d.rt.block_on(stop);
        assert!(!second.join().unwrap());
    });
    let restore = app::pages::backup::restore_alone(d.store.clone(), d.sync().clone(), old);
    d.rt.block_on(restore).unwrap();
    let restored = on_disk(d.dir.path());
    assert!(one.send(Method::GET, "/v1/hello", vec![]).is_err());
    d.sync().pair();
    d.sync().send(SyncCmd::Unpair(one.id));
    std::thread::sleep(Duration::from_millis(500));
    assert!(!d.is_open());
    assert_eq!(d.store.sync_peers().unwrap().len(), 2);
    assert_eq!(on_disk(d.dir.path()), restored);
    assert!(names(&d.store).is_empty() && d.store.settings.name().is_empty());

    // the restarted app syncs with both again
    d.sync = None;
    d.store = Store::open(DataPaths::at(d.dir.path().to_path_buf())).unwrap();
    d.start();
    d.becomes(SyncStatus::Listening);
    for phone in [&one, &two, &one] {
        assert_ne!(phone.sync(), End::Waiting);
    }
    assert_eq!(names(&d.store), ["one", "two"]);

    // a restore stops sync by itself
    let file = d.store.backups("t").build(1).unwrap();
    let restore = app::pages::backup::restore_alone(d.store.clone(), d.sync().clone(), file);
    d.rt.block_on(restore).unwrap();
    assert!(!d.is_open());
}

#[test]
fn a_failed_restore_lets_sync_go_on() {
    let (d, phone) = paired();
    let sql = rusqlite::Connection::open(d.store.paths.music_db()).unwrap();
    playlist(&phone.store, "Gym", &[A]);
    let full = phone.store.backups("t").build(1).unwrap();
    sql.execute_batch("CREATE TRIGGER no BEFORE INSERT ON playlists BEGIN SELECT RAISE(ABORT, 'no'); END")
        .unwrap();
    let restore = app::pages::backup::restore_alone(d.store.clone(), d.sync().clone(), full);
    assert!(d.rt.block_on(restore).is_err());
    sql.execute_batch("DROP TRIGGER no").unwrap();
    d.becomes(SyncStatus::Listening);
    assert_eq!(phone.sync(), End::Applied);
}

#[test]
fn a_question_closes_when_it_no_longer_counts() {
    let ids: Vec<String> = (0..60).map(|n| format!("song{n:07}")).collect();
    let (d, phone) = paired();
    playlist(&d.store, "Big", &ids.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(phone.sync(), End::Applied);
    let big = named(&phone.store, "Big");
    phone.store.db.delete_playlist(big).unwrap();
    assert_eq!(phone.sync(), End::Waiting);
    assert!(d.view().asking.is_some());
    // deleted here too, so nothing is left to ask
    d.store.db.delete_playlist(named(&d.store, "Big")).unwrap();
    assert_ne!(phone.sync(), End::Waiting);
    assert_eq!(d.view().asking, None);
}

#[test]
fn port_taken_is_shown_and_app_starts() {
    let dir = tempfile::tempdir().unwrap();
    let paths = DataPaths::at(dir.path().to_path_buf());
    let options = sync_options();
    let phone = [7; 32];
    {
        let store = Store::open(paths.clone()).unwrap();
        store
            .sync_use_key(&hex(&Identity::open(&paths.sync_key()).unwrap().id))
            .unwrap();
        store.sync_add_peer(&hex(&phone), "Pixel 8").unwrap();
    }
    let other = TcpListener::bind(options.at).unwrap();
    let rt = runtime();
    let (tx, _inbox) = tokio::sync::mpsc::unbounded_channel();
    let services = app::Services::start_at(
        rt.handle(),
        app::Post::new(tx, std::sync::Arc::new(|| {})),
        paths,
        audio::OutputMode::Headless(48_000),
        options.clone(),
        |s| app::SourceParts::fake(sources::FakeSources::sample(), &s.paths.cache_root),
    )
    .expect("the app starts");
    let view = services.sync.view();
    until("the port to be taken", || view.borrow().status == SyncStatus::PortTaken);
    assert_eq!(view.borrow().phones, [(phone, "Pixel 8".into(), None)]);
    services.sync.pair();
    until("the reason", || view.borrow().problem == Some(PairProblem::NoPort));
    assert!(view.borrow().pairing == PairingState::Closed);
    services.sync.send(SyncCmd::CancelPairing(1));
    until("the reason to go", || view.borrow().problem.is_none());
    drop(other);
    let asked = Instant::now();
    services.sync.send(SyncCmd::Retry);
    until("the port to be free", || view.borrow().status == SyncStatus::Listening);
    assert!(asked.elapsed() < Duration::from_secs(3), "it waited for the next try");
    drop(services);
}

/// The whole window, and a phone paired with it.
fn app_and_phone() -> (Harness, Phone) {
    let mut h = Harness::start(1280, 800);
    let mut phone = Phone::new(h.services().sync.options());
    let key = h.services().store.paths.sync_key();
    phone.pair(&h.services().sync, &key);
    h.wait_until("the paired phone", |h| h.state.data.sync.phones.len() == 1);
    (h, phone)
}

/// The page is left while the backup waits for another phone's sync, and pairing starts again there.
#[test]
fn pairing_again_during_the_backup_shows_a_new_code() {
    // a library on disk, which a second connection can lock
    let (rt, dir) = (runtime(), tempfile::tempdir().unwrap());
    let mut h = Harness::start_with(1280, 840, |s| {
        s.store = Store::open(DataPaths::at(dir.path().to_path_buf())).unwrap();
        s.sync = PhoneSync::start(rt.handle(), s.store.clone(), sync_options());
    });
    let mut first = Phone::new(h.services().sync.options());
    let key = h.services().store.paths.sync_key();
    first.pair(&h.services().sync, &key);
    h.wait_until("the paired phone", |h| h.state.data.sync.phones.len() == 1);
    note(&first.store, A, "hi", 5);
    h.settings().set_settings_group("Sync");
    let mut second = Phone::new(h.services().sync.options());
    h.post(Msg::Nav(NavMsg::Go(Route::Settings)));
    h.click(id("sync.pair"));
    h.wait_until("the code", |h| h.state.data.sync.code.is_some());
    second.scan(&h.services().sync);
    h.wait_until("the digits", |h| h.has_text("Do the digits match?"));
    let frames = |h: &mut Harness| (0..40).for_each(|_| drop(h.frame()));
    frames(&mut h);

    let sql = rusqlite::Connection::open(h.services().store.paths.music_db()).unwrap();
    sql.execute_batch("BEGIN IMMEDIATE").unwrap();
    std::thread::scope(|s| {
        let running = s.spawn(|| first.sync());
        h.wait_until("the sync to run", |h| h.state.data.sync.status == SyncStatus::Syncing);
        h.click(id("sync.match"));
        h.post(Msg::Nav(NavMsg::Go(Route::Home)));
        frames(&mut h);
        h.post(Msg::Nav(NavMsg::Go(Route::Settings)));
        h.click(id("sync.pair"));
        frames(&mut h);
        assert_eq!(h.state.data.sync.attempt, 2, "the old one goes on");
        assert!(h.has_text("Making the code…") && !h.has_text("Do the digits match?"));
        sql.execute_batch("ROLLBACK").unwrap();
        assert_eq!(running.join().unwrap(), End::Applied);
    });
    h.wait_until("the new code", |h| h.shows(id("sync.qr")));
    frames(&mut h);
    assert!(h.shows(id("sync.qr")) && h.state.data.sync.attempt == 3);
    assert_eq!(
        h.state.data.sync.phones.len(),
        1,
        "the cancel came before the second was saved"
    );
}

#[test]
fn open_playlist_page_survives_its_removal() {
    let (mut h, phone) = app_and_phone();
    let p = playlist(&h.services().store, "Road trip", &[A, B]);
    h.wait_until("the playlist", |h| h.state.data.playlists.len() == 1);
    h.post(Msg::Nav(NavMsg::Go(Route::Playlist(p))));
    h.wait_until("its page", |h| {
        h.has_text("Road trip") && h.has_text(&format!("Song {A}"))
    });
    assert_eq!(phone.sync(), End::Applied);

    phone
        .store
        .db
        .rename_playlist(named(&phone.store, "Road trip"), "Long trip")
        .unwrap();
    assert_eq!(phone.sync(), End::Applied);
    h.wait_until("the new name", |h| h.has_text("Long trip"));

    phone
        .store
        .db
        .delete_playlist(named(&phone.store, "Long trip"))
        .unwrap();
    assert_eq!(phone.sync(), End::Applied);
    h.wait_until("the page to close", |h| h.state.nav.current() == &Route::Home);
    h.wait_until("the reason", |h| {
        h.toast().as_deref() == Some("“Long trip” was deleted")
    });
}

fn artist(name: &str) -> PickedArtist {
    PickedArtist {
        name: name.into(),
        url: String::new(),
        thumbnail_url: None,
    }
}

#[test]
fn running_app_follows_synced_settings() {
    let (mut h, phone) = app_and_phone();
    let s = h.settings();
    s.change_picked_artists(&[], &[artist("Raisa"), artist("Tulus")]);
    s.set_lyrics_shift(A, 100);
    let shelf = h.services().for_you.clone();
    let now = jiff::Timestamp::now().as_millisecond();
    for id in [A, B] {
        h.services().store.db.upsert_song(&song(id)).unwrap();
    }
    let stored = format!("{now}\n0\n{A},{B}");
    // without a listen the shelf empties itself
    let heard = Listen {
        started_at: now,
        song_id: SongId(A.into()),
        seconds_heard: 5,
        skipped: false,
    };
    h.services().store.db.insert_listen(&heard).unwrap();
    h.wait_until("both suggestions", |h| {
        let prefs = h.services().store.prefs.edit();
        prefs.put_string("for_you", Some(&stored)).commit().unwrap();
        shelf.load_stored().unwrap();
        h.state.data.for_you.as_ref().is_some_and(|l| l.len() == 2)
    });
    assert_eq!(phone.sync(), End::Applied);

    // the picker is open with an unsaved pick while the phone's changes arrive
    h.post(Msg::Nav(NavMsg::Go(Route::Artists)));
    h.wait_until("the picker", |h| h.state.pages.artists.picked.len() == 2);
    h.post(Msg::Artists(app::pages::artists::Msg::Toggle(artist("Hindia"))));
    let p = &phone.store;
    p.settings.set_name("Ana");
    p.settings.change_picked_artists(&[artist("Tulus")], &[artist("Nadin")]);
    p.settings.set_not_suggested(A, true);
    p.settings.set_lyrics_shift(A, -250);
    p.settings
        .change_add_ons(|l| l.push(json!({"key": "one", "base": "https://a.example/one", "name": "One"})));
    p.radio_favourites
        .change(|l| l.push(json!({"stationuuid": "s1", "name": "Harbor FM", "url": "https://radio.example/h"})));
    p.db.upsert_song(&song(B)).unwrap();
    p.db.mark_saved(B, Path::new("/m/b.m4a"), None, 500).unwrap();
    assert_eq!(phone.sync(), End::Applied);

    h.wait_until("the lyrics timing", |h| {
        h.state.data.settings.lyrics_shifts.get(A) == Some(&-250)
    });
    h.wait_until("the hidden song to go", |h| {
        h.state
            .data
            .for_you
            .as_ref()
            .is_some_and(|l| l.iter().all(|s| s.id.0 != A))
    });
    h.wait_until("the download list", |h| h.state.data.restore.ids == [SongId(B.into())]);
    h.wait_until("the picks", |h| {
        h.state.pages.artists.picked.iter().any(|a| a.name == "Nadin")
    });
    h.post(Msg::Artists(app::pages::artists::Msg::Done));
    h.wait_until("the saved picks", |_| {
        s.picked_artists().iter().any(|a| a.name == "Hindia")
    });
    let mut picked: Vec<String> = s.picked_artists().into_iter().map(|a| a.name).collect();
    picked.sort();
    assert_eq!(picked, ["Hindia", "Nadin", "Raisa"]);
    assert_eq!(s.name().trim(), "Ana");
    assert!(s.add_ons_raw().unwrap().contains("a.example"));
    assert!(h.services().store.radio_favourites.raw().unwrap().contains("Harbor FM"));
}

#[test]
fn first_sync_marks_badges_seen() {
    let (d, phone) = paired();
    note(&phone.store, A, "hi", 5);
    assert_eq!(d.store.settings.badges_seen(), None);
    assert_eq!(phone.sync(), End::Applied);
    assert_eq!(d.store.settings.badges_seen().as_deref(), Some("*"));
}
