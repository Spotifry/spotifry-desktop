use base64::Engine;
use model::{PlaylistId, Song, SongId};
use rand::{RngExt, SeedableRng, rngs::StdRng};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use store::*;

const DESKTOP: &str = "d0d0";
const PHONE: &str = "a1a1";
const PHONE_2: &str = "b2b2";
const A: &str = "aaaaaaaaaaa";
const B: &str = "bbbbbbbbbbb";
const C: &str = "ccccccccccc";
const LOCAL: &str = "local:/m/x.mp3";
const JPEG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 1];
const JPEG_2: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 2];
const PNG: &[u8] = b"\x89PNG\r\n\x1a\none";
const PNG_2: &[u8] = b"\x89PNG\r\n\x1a\ntwo";

type Key = (String, String);

fn key(kind: &str, k: &str) -> Key {
    (kind.into(), k.into())
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// A device on a temp folder. `reopen` is what a restart of the app does.
struct Device {
    store: Option<Store>,
    dir: tempfile::TempDir,
}

impl std::ops::Deref for Device {
    type Target = Store;
    fn deref(&self) -> &Store {
        self.store.as_ref().unwrap()
    }
}

impl Device {
    fn new() -> Device {
        let mut d = Device {
            store: None,
            dir: tempfile::tempdir().unwrap(),
        };
        d.reopen();
        d
    }

    fn reopen(&mut self) {
        self.store = None;
        let store = Store::open(DataPaths::at(self.dir.path().to_path_buf())).unwrap();
        // one that fails is tried again by the next sync
        let _ = store.sync_finish_leftovers();
        self.store = Some(store);
    }

    fn sql(&self) -> Connection {
        Connection::open(self.paths.music_db()).unwrap()
    }

    fn count(&self, table: &str) -> i64 {
        self.sql()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    /// This device's own copy of the library it shares with `peer`.
    fn copy(&self, peer: &str) -> Items {
        self.sql()
            .prepare("SELECT kind, key, value FROM sync_copy WHERE peer = ?")
            .unwrap()
            .query_map([peer], |r| Ok(((r.get(0)?, r.get(1)?), r.get::<_, String>(2)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .map(|(k, v)| (k, serde_json::from_str(&v).unwrap()))
            .collect()
    }

    fn items(&self, peer: &str) -> Items {
        self.sync_library(peer).unwrap().items
    }

    fn song(&self, id: &str) {
        self.db.upsert_song(&song(id)).unwrap();
    }

    fn playlist(&self, name: &str, songs: &[&str]) -> PlaylistId {
        let p = self.db.create_playlist(name, 1).unwrap();
        for s in songs {
            self.song(s);
            self.db.add_to_playlist(p, s, 1).unwrap();
        }
        p
    }

    fn named(&self, name: &str) -> Option<PlaylistId> {
        let all = self.db.all_playlists().unwrap();
        all.into_iter().find(|p| p.name == name).map(|p| p.id)
    }

    fn order(&self, p: PlaylistId) -> Vec<String> {
        let rows = self.db.all_playlist_songs().unwrap();
        rows.into_iter()
            .filter(|r| r.playlist_id == p)
            .map(|r| r.song_id.0)
            .collect()
    }

    fn note(&self, id: &str, text: &str, at: i64) {
        self.db
            .put_note(&SongNote {
                song_id: SongId(id.into()),
                text: text.into(),
                edited_at: at,
            })
            .unwrap();
    }

    fn picture(&self, dir: PathBuf, name: &str, bytes: &[u8]) {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), bytes).unwrap();
    }

    fn plays(&self, id: &str) -> u32 {
        let ids = [SongId(id.into())];
        self.db.play_counts(&ids).unwrap().get(&ids[0]).copied().unwrap_or(0)
    }
}

fn song(id: &str) -> Song {
    Song {
        id: SongId(id.into()),
        title: format!("Title {id}"),
        artist: "Artist".into(),
        duration_sec: 100,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

fn names_in(dir: PathBuf) -> usize {
    std::fs::read_dir(dir).map_or(0, |d| d.count())
}

fn staged(d: &Device) -> usize {
    names_in(d.paths.root.join("sync_pictures"))
}

/// Asks the desktop with what the phone has, from the start if the desktop says so.
fn plan(phone: &Device, desktop: &Device, peer: &str, answer: Option<(String, bool)>) -> (Plan, Outgoing) {
    let out = phone.sync_send(DESKTOP, false).unwrap();
    let id = out.sync_id.as_deref();
    match desktop
        .sync_plan(peer, id, out.changes.clone(), answer.clone(), 5)
        .unwrap()
    {
        Plan::Restart => {
            let out = phone.sync_send(DESKTOP, true).unwrap();
            assert_eq!(out.sync_id, None);
            let plan = desktop.sync_plan(peer, None, out.changes.clone(), answer, 5).unwrap();
            assert_ne!(plan, Plan::Restart);
            (plan, out)
        }
        plan => (plan, out),
    }
}

fn reply(plan: Plan) -> Reply {
    match plan {
        Plan::Apply(r) => *r,
        other => panic!("{other:?}"),
    }
}

/// The phone gets the pictures it lacks, sends the ones the desktop wants, and applies. A picture that isn't there is
/// skipped.
fn phone_applies(phone: &Device, desktop: &Device, r: &Reply, sent: Outgoing) {
    for h in phone.sync_receive(DESKTOP, r.clone(), sent).unwrap() {
        if let Some(bytes) = desktop.sync_picture(&h) {
            phone.sync_keep_picture(&h, &bytes).unwrap();
        }
    }
    for h in &r.want {
        if let Some(bytes) = phone.sync_picture(h) {
            desktop.sync_keep_picture(h, &bytes).unwrap();
        }
    }
    phone.sync_done(DESKTOP, &r.sync_id, 5).unwrap();
}

/// One sync with edits between the plan and each side's own applying. Every question gets a yes.
fn sync_with(phone: &Device, desktop: &Device, peer: &str, between: impl FnOnce()) -> Option<Reply> {
    let (mut p, mut sent) = plan(phone, desktop, peer, None);
    loop {
        let answer = match p {
            Plan::Same => return None,
            Plan::AskPhone { token, .. } => Some((token, true)),
            Plan::AskHere { .. } => {
                desktop.sync_answer_here(peer, true);
                None
            }
            Plan::Apply(r) => {
                between();
                phone_applies(phone, desktop, &r, sent);
                desktop.sync_done(peer, &r.sync_id, 6).unwrap();
                return Some(*r);
            }
            Plan::Restart => unreachable!(),
        };
        (p, sent) = plan(phone, desktop, peer, answer);
    }
}

fn sync(phone: &Device, desktop: &Device) -> Option<Reply> {
    sync_with(phone, desktop, PHONE, || {})
}

fn new_pair() -> (Device, Device) {
    let (phone, desktop) = (Device::new(), Device::new());
    phone.sync_add_peer(DESKTOP, "pc").unwrap();
    desktop.sync_add_peer(PHONE, "Pixel").unwrap();
    (phone, desktop)
}

/// The library both must agree on: a saved song stays on its device, and a marker is compared by its id.
fn shared(d: &Device, peer: &str) -> Items {
    let mut items = d.items(peer);
    items.retain(|k, _| k.0 != "saved");
    if let Some(v) = items.get_mut(&key("cleared", "listening")) {
        *v = v["id"].clone();
    }
    items
}

fn assert_equal(phone: &Device, desktop: &Device, peer: &str) {
    let (p, d) = (shared(phone, DESKTOP), shared(desktop, peer));
    for k in p.keys().chain(d.keys()) {
        assert_eq!(p.get(k), d.get(k), "{k:?}");
    }
    assert!(p.keys().all(|k| !k.1.starts_with("new:")), "a playlist has no uid");
}

fn assert_settled(phone: &Device, desktop: &Device) {
    assert_equal(phone, desktop, PHONE);
    assert!(sync(phone, desktop).is_none(), "the next sync found something");
    assert_eq!(phone.count("sync_todo") + desktop.count("sync_todo"), 0);
    assert_eq!(staged(phone) + staged(desktop), 0);
}

fn synced_pair(fill: impl FnOnce(&Device)) -> (Device, Device) {
    let (phone, desktop) = new_pair();
    fill(&desktop);
    sync(&phone, &desktop).unwrap();
    assert_settled(&phone, &desktop);
    (phone, desktop)
}

/// One of every kind.
fn everything(d: &Device) {
    let p = d.playlist("Road  trip ", &[A, B]);
    d.picture(d.paths.playlist_covers(), "c.jpg", JPEG);
    d.picture(d.paths.playlist_logos(), "l.png", PNG);
    d.db.set_cover(p, Some("c.jpg")).unwrap();
    d.db.set_name_logo(p, Some("l.png")).unwrap();
    d.db.mark_saved(A, Path::new("/music/a.m4a"), None, 500).unwrap();
    d.db.record_played(&song(A), 10).unwrap();
    d.db.count_play(A, 10).unwrap();
    d.db.insert_listen(&listen(9000, A, 40)).unwrap();
    d.note(A, "  first  dance\n", 600);
    d.picture(d.paths.artist_logos(), "d.png", PNG_2);
    d.trims.edit().put_string(A, Some("1000,2000")).commit().unwrap();
    let station = json!([{"stationuuid": "s1", "name": "Harbor FM", "url": "https://radio.example/h", "x": 1}]);
    let add_on = json!([{"key": "one", "base": "https://a.example/one", "name": "One", "on": true}]);
    d.prefs
        .edit()
        .put_string("user_name", Some("Sam"))
        .put_string("user_bio", Some("Plays   loud"))
        .put_string("user_frame", Some("vinyl"))
        .put_string("picked_artists", Some("Daft Punk\thttps://m.example/d\t"))
        .put_string("artist_names", Some("daft punk\tposter\tcomic\td.png\t1"))
        .put_set("not_suggested", &[B.to_string()])
        .put_string("add_ons", Some(&add_on.to_string()))
        .put_string("radio_favourites", Some(&station.to_string()))
        .put_int(&format!("lyrics_shift_{A}"), -250)
        .put_string(&format!("lyrics_pick_{A}"), Some("Deezer"))
        .commit()
        .unwrap();
}

fn listen(at: i64, id: &str, seconds: u32) -> Listen {
    Listen {
        started_at: at,
        song_id: SongId(id.into()),
        seconds_heard: seconds,
        skipped: false,
    }
}

#[test]
fn round_trip() {
    let (phone, desktop) = new_pair();
    everything(&desktop);
    phone.playlist("Phone only", &[C]);
    phone.note(C, "mine", 5);
    let all = desktop.sync_changes(PHONE).unwrap();
    let r = sync(&phone, &desktop).unwrap();
    assert!(r.want.is_empty());
    assert_settled(&phone, &desktop);
    let p = phone.named("Road  trip ").unwrap();
    assert_eq!(phone.order(p), [A, B]);
    assert_eq!(phone.db.song(A).unwrap().unwrap().title, "Title aaaaaaaaaaa");
    assert_eq!(names_in(phone.paths.artist_logos()), 1);
    assert!(desktop.named("Phone only").is_some());
    // every kind goes through the lists of the message format too
    let text = serde_json::to_string(&all).unwrap();
    assert_eq!(serde_json::from_str::<Changes>(&text).unwrap(), all);
}

#[test]
fn a_first_answer_sends_each_row_once() {
    let (phone, desktop) = new_pair();
    everything(&desktop);
    let (p, sent) = plan(&phone, &desktop, PHONE, None);
    let r = reply(p);
    assert_eq!(r.copy, Changes::default());
    let pending: String = desktop
        .sql()
        .query_row("SELECT pending FROM sync_peers", [], |r| r.get(0))
        .unwrap();
    let mut pending: Value = serde_json::from_str(&pending).unwrap();
    let kept: Changes = serde_json::from_value(pending["copy"].take()).unwrap();
    assert_eq!(kept.set.len(), desktop.items(PHONE).len());
    phone_applies(&phone, &desktop, &r, sent);
    desktop.sync_done(PHONE, &r.sync_id, 6).unwrap();
    assert_eq!(phone.copy(DESKTOP), kept.set);
    assert_eq!(desktop.copy(PHONE), kept.set);
}

#[test]
fn a_row_the_phone_gets_no_op_for_stays_in_the_answer() {
    let (phone, desktop) = synced_pair(everything);
    phone.note(A, "from the phone", 700);
    desktop.note(B, "from the desktop", 700);
    let r = sync(&phone, &desktop).unwrap();
    assert_eq!(r.copy.set.into_keys().collect::<Vec<_>>(), [key("note", A)]);
    assert_eq!(phone.copy(DESKTOP), desktop.copy(PHONE));
}

#[test]
fn pictures_travel_and_old_ones_go() {
    let (phone, desktop) = synced_pair(everything);
    let p = phone.named("Road  trip ").unwrap();
    phone.picture(phone.paths.playlist_covers(), "new.jpg", JPEG_2);
    let old = phone.db.cover_of(p).unwrap().unwrap();
    phone.db.set_cover(p, Some("new.jpg")).unwrap();
    std::fs::remove_file(phone.paths.playlist_covers().join(old)).unwrap();
    let r = sync(&phone, &desktop).unwrap();
    assert_eq!(r.want, [hash(JPEG_2)]);
    assert_settled(&phone, &desktop);
    assert_eq!(names_in(desktop.paths.playlist_covers()), 1);
    let name = desktop
        .db
        .cover_of(desktop.named("Road  trip ").unwrap())
        .unwrap()
        .unwrap();
    assert_ne!(name, "c.jpg");
    assert_eq!(
        std::fs::read(desktop.paths.playlist_covers().join(name)).unwrap(),
        JPEG_2
    );

    phone.db.delete_playlist(p).unwrap();
    phone
        .prefs
        .edit()
        .put_string("artist_names", Some(""))
        .commit()
        .unwrap();
    sync(&phone, &desktop).unwrap();
    assert_settled(&phone, &desktop);
    for dir in [
        desktop.paths.playlist_covers(),
        desktop.paths.playlist_logos(),
        desktop.paths.artist_logos(),
    ] {
        assert_eq!(names_in(dir), 0);
    }
}

#[test]
fn one_picture_on_two_playlists_is_two_files() {
    let (phone, desktop) = new_pair();
    for name in ["P", "Q"] {
        let p = desktop.playlist(name, &[]);
        desktop.picture(desktop.paths.playlist_covers(), &format!("{name}.jpg"), JPEG);
        desktop.db.set_cover(p, Some(&format!("{name}.jpg"))).unwrap();
    }
    sync(&phone, &desktop).unwrap();
    assert_settled(&phone, &desktop);
    assert_eq!(names_in(phone.paths.playlist_covers()), 2);
}

fn cover_and_logo(d: &Device, name: &str) -> [Option<String>; 2] {
    let p = d.named(name).unwrap();
    [d.db.cover_of(p).unwrap(), d.db.name_logo_of(p).unwrap()]
}

#[test]
fn a_playlist_comes_back_without_a_cover_nobody_has() {
    for from_phone in [true, false] {
        let (phone, desktop) = synced_pair(everything);
        let (keeper, remover) = if from_phone {
            (&phone, &desktop)
        } else {
            (&desktop, &phone)
        };
        for d in [&phone, &desktop] {
            let [cover, _] = cover_and_logo(d, "Road  trip ");
            std::fs::remove_file(d.paths.playlist_covers().join(cover.unwrap())).unwrap();
        }
        remover
            .db
            .delete_playlist(remover.named("Road  trip ").unwrap())
            .unwrap();
        keeper
            .db
            .rename_playlist(keeper.named("Road  trip ").unwrap(), "Kept")
            .unwrap();
        sync(&phone, &desktop).unwrap();
        let [cover, logo] = cover_and_logo(remover, "Kept");
        assert_eq!(cover, None);
        assert!(remover.paths.playlist_logos().join(logo.unwrap()).is_file());
        assert_eq!(remover.order(remover.named("Kept").unwrap()), [A, B]);
        assert!(sync(&phone, &desktop).is_none());
        for (d, peer) in [(&phone, DESKTOP), (&desktop, PHONE)] {
            assert_eq!(d.sync_changes(peer).unwrap(), Changes::default());
        }
        // a later edit still travels
        keeper
            .db
            .rename_playlist(keeper.named("Kept").unwrap(), "Later")
            .unwrap();
        sync(&phone, &desktop).unwrap();
        assert!(remover.named("Later").is_some());
    }
}

#[test]
fn a_missing_logo_leaves_ours() {
    let (phone, desktop) = synced_pair(everything);
    let ours = desktop.settings.artist_names()["daft punk"].logo_file.clone().unwrap();
    phone.picture(phone.paths.artist_logos(), "2.png", &[PNG, b"new"].concat());
    let line = "daft punk\tposter\tneon\t2.png\t1";
    phone
        .prefs
        .edit()
        .put_string("artist_names", Some(line))
        .commit()
        .unwrap();
    // the user deletes it before it is sent
    let gone = phone.paths.artist_logos().join("2.png");
    sync_with(&phone, &desktop, PHONE, || std::fs::remove_file(gone).unwrap()).unwrap();
    let line = format!("daft punk\tposter\tneon\t{ours}\t1");
    assert_eq!(desktop.prefs.get_string("artist_names"), Some(line));
    assert!(desktop.paths.artist_logos().join(ours).is_file());
    assert!(sync(&phone, &desktop).is_none());
    for (d, peer) in [(&phone, DESKTOP), (&desktop, PHONE)] {
        assert_eq!(d.sync_changes(peer).unwrap(), Changes::default());
    }
}

const DAFT: &str = "daft punk\tposter\tneon\t2.png\t1";

/// A synced pair where one side got a new cover and logo that the other never received.
fn differing_pair(phone_lacks: bool) -> (Device, Device) {
    let (phone, desktop) = synced_pair(everything);
    let has = if phone_lacks { &desktop } else { &phone };
    let (cover, logo) = (has.paths.playlist_covers(), has.paths.artist_logos());
    has.picture(cover.clone(), "2.jpg", JPEG_2);
    has.picture(logo.clone(), "2.png", &[PNG, b"new"].concat());
    has.db
        .set_cover(has.named("Road  trip ").unwrap(), Some("2.jpg"))
        .unwrap();
    has.prefs
        .edit()
        .put_string("artist_names", Some(DAFT))
        .commit()
        .unwrap();
    sync_with(&phone, &desktop, PHONE, || {
        std::fs::remove_file(cover.join("2.jpg")).unwrap();
        std::fs::remove_file(logo.join("2.png")).unwrap();
    })
    .unwrap();
    assert!(sync(&phone, &desktop).is_none());
    (phone, desktop)
}

fn set_new_cover(d: &Device, bytes: &[u8]) {
    d.picture(d.paths.playlist_covers(), "3.jpg", bytes);
    d.db.set_cover(d.named("Road  trip ").unwrap(), Some("3.jpg")).unwrap();
}

fn cover_bytes(d: &Device, name: &str) -> Vec<u8> {
    let [cover, _] = cover_and_logo(d, name);
    std::fs::read(d.paths.playlist_covers().join(cover.unwrap())).unwrap()
}

fn set_style(d: &Device, style: &str) {
    let line = d.prefs.get_string("artist_names").unwrap().replace("neon", style);
    d.prefs.edit().put_string("artist_names", Some(&line)).commit().unwrap();
}

#[test]
fn edits_hold_after_a_picture_was_missing() {
    let jpeg_3 = [JPEG, b"3"].concat();
    for (phone_lacks, phone_edits) in [(true, true), (true, false), (false, true), (false, false)] {
        for edit in ["delete", "cover", "style", "rename"] {
            let case = format!("{edit}, phone lacks {phone_lacks}, phone edits {phone_edits}");
            let (phone, desktop) = differing_pair(phone_lacks);
            let editor = if phone_edits { &phone } else { &desktop };
            let list = editor.named("Road  trip ").unwrap();
            match edit {
                "delete" => editor.db.delete_playlist(list).unwrap(),
                "cover" => set_new_cover(editor, &jpeg_3),
                "style" => set_style(editor, "comic"),
                _ => editor.db.rename_playlist(list, "Later").unwrap(),
            }
            sync(&phone, &desktop).unwrap();
            for d in [&phone, &desktop] {
                match edit {
                    "delete" => assert!(d.named("Road  trip ").is_none(), "{case}"),
                    "cover" => assert_eq!(cover_bytes(d, "Road  trip "), jpeg_3, "{case}"),
                    "style" => assert!(
                        d.prefs.get_string("artist_names").unwrap().contains("\tcomic\t"),
                        "{case}"
                    ),
                    _ => assert!(d.named("Later").is_some(), "{case}"),
                }
            }
            assert!(sync(&phone, &desktop).is_none(), "{case}");
            assert_eq!(phone.sync_changes(DESKTOP).unwrap(), Changes::default(), "{case}");
            assert_eq!(desktop.sync_changes(PHONE).unwrap(), Changes::default(), "{case}");
        }
    }
}

#[test]
fn a_picture_changed_during_the_sync_stays_after_one_was_missing() {
    let ours = [JPEG, b"ours"].concat();
    for phone_lacks in [true, false] {
        for edit in ["delete", "cover", "style"] {
            let case = format!("{edit}, phone lacks {phone_lacks}");
            let (phone, desktop) = differing_pair(phone_lacks);
            let (editor, receiver) = if phone_lacks {
                (&desktop, &phone)
            } else {
                (&phone, &desktop)
            };
            match edit {
                "delete" => editor.db.delete_playlist(editor.named("Road  trip ").unwrap()).unwrap(),
                "cover" => set_new_cover(editor, &[JPEG, b"3"].concat()),
                _ => set_style(editor, "comic"),
            }
            let logo = [PNG, b"ours"].concat();
            sync_with(&phone, &desktop, PHONE, || {
                if edit == "style" {
                    receiver.picture(receiver.paths.artist_logos(), "o.png", &logo);
                    let line = DAFT.replace("2.png", "o.png");
                    receiver
                        .prefs
                        .edit()
                        .put_string("artist_names", Some(&line))
                        .commit()
                        .unwrap();
                } else {
                    set_new_cover(receiver, &ours);
                }
            })
            .unwrap();
            let check = |d: &Device| {
                if edit == "style" {
                    let name = d.settings.artist_names()["daft punk"].clone();
                    let file = d.paths.artist_logos().join(name.logo_file.unwrap());
                    assert_eq!(std::fs::read(file).unwrap(), logo, "{case}");
                } else {
                    assert_eq!(cover_bytes(d, "Road  trip "), ours, "{case}");
                    assert_eq!(d.order(d.named("Road  trip ").unwrap()), [A, B], "{case}");
                }
            };
            check(receiver);
            // and the next sync hands it over
            sync(&phone, &desktop).unwrap();
            check(&phone);
            check(&desktop);
            assert!(sync(&phone, &desktop).is_none(), "{case}");
        }
    }
}

fn set_pictures(d: &Device, cover: &str, logo: &str) {
    let line = format!("daft punk\tposter\tneon\t{logo}\t1");
    d.db.set_cover(d.named("Road  trip ").unwrap(), Some(cover)).unwrap();
    d.prefs.edit().put_string("artist_names", Some(&line)).commit().unwrap();
}

/// Cover and logo of the one playlist and the one artist in this device's own copy.
fn pictures_in_copy(d: &Device) -> [Value; 2] {
    let field = |kind: &str, field: &str| {
        let sql = "SELECT value FROM sync_copy WHERE kind = ?";
        let v: String = d.sql().query_row(sql, [kind], |r| r.get(0)).unwrap();
        serde_json::from_str::<Value>(&v).unwrap()[field].clone()
    };
    [field("playlist", "cover"), field("artistName", "logoFile")]
}

fn logo_bytes(d: &Device) -> Vec<u8> {
    let file = d.settings.artist_names()["daft punk"].logo_file.clone().unwrap();
    std::fs::read(d.paths.artist_logos().join(file)).unwrap()
}

#[test]
fn going_back_to_the_old_picture_during_the_sync_stays() {
    // the phone's change wins over the desktop's, so only the desktop gets an op over a picture it sent
    let (phone, desktop) = synced_pair(everything);
    for (d, n) in [(&phone, b"p"), (&desktop, b"d")] {
        d.picture(d.paths.playlist_covers(), "n.jpg", &[JPEG, n].concat());
        d.picture(d.paths.artist_logos(), "n.png", &[PNG, n].concat());
        set_pictures(d, "n.jpg", "n.png");
    }
    sync_with(&phone, &desktop, PHONE, || set_pictures(&desktop, "c.jpg", "d.png")).unwrap();
    assert_eq!(cover_bytes(&desktop, "Road  trip "), JPEG);
    assert_eq!(logo_bytes(&desktop), PNG_2);
    sync(&phone, &desktop).unwrap();
    for d in [&phone, &desktop] {
        assert_eq!(cover_bytes(d, "Road  trip "), JPEG);
        assert_eq!(logo_bytes(d), PNG_2);
    }
    assert_settled(&phone, &desktop);
}

#[test]
fn a_second_missing_picture_reverts_nothing() {
    for phone_lacks in [true, false] {
        let (phone, desktop) = differing_pair(phone_lacks);
        let (has, lacks) = if phone_lacks {
            (&desktop, &phone)
        } else {
            (&phone, &desktop)
        };
        let (cover, logo) = (has.paths.playlist_covers(), has.paths.artist_logos());
        has.picture(cover.clone(), "3.jpg", &[JPEG, b"3"].concat());
        has.picture(logo.clone(), "3.png", &[PNG, b"3"].concat());
        set_pictures(has, "3.jpg", "3.png");
        sync_with(&phone, &desktop, PHONE, || {
            std::fs::remove_file(cover.join("3.jpg")).unwrap();
            std::fs::remove_file(logo.join("3.png")).unwrap();
        })
        .unwrap();
        assert_eq!(pictures_in_copy(lacks), [hash(JPEG), hash(PNG_2)]);
        assert!(sync(&phone, &desktop).is_none(), "phone lacks {phone_lacks}");
        assert_eq!(
            (cover_bytes(lacks, "Road  trip "), logo_bytes(lacks)),
            (JPEG.into(), PNG_2.into())
        );
        assert_eq!(cover_and_logo(has, "Road  trip ")[0].as_deref(), Some("3.jpg"));
        assert!(has.prefs.get_string("artist_names").unwrap().contains("3.png"));
    }
}

#[test]
fn another_edit_asks_for_the_missing_picture_again() {
    for (phone_lacks, found) in [(true, true), (true, false), (false, true), (false, false)] {
        let case = format!("phone lacks {phone_lacks}, found {found}");
        let (phone, desktop) = differing_pair(phone_lacks);
        let (has, lacks) = if phone_lacks {
            (&desktop, &phone)
        } else {
            (&phone, &desktop)
        };
        let logo = [PNG, b"new"].concat();
        if found {
            has.picture(has.paths.playlist_covers(), "2.jpg", JPEG_2);
            has.picture(has.paths.artist_logos(), "2.png", &logo);
        }
        has.db
            .rename_playlist(has.named("Road  trip ").unwrap(), "Later")
            .unwrap();
        set_style(has, "comic");
        sync(&phone, &desktop).unwrap();
        let want = if found {
            (JPEG_2.to_vec(), logo)
        } else {
            (JPEG.to_vec(), PNG_2.to_vec())
        };
        assert_eq!(pictures_in_copy(lacks), [hash(&want.0), hash(&want.1)], "{case}");
        assert_eq!((cover_bytes(lacks, "Later"), logo_bytes(lacks)), want, "{case}");
        assert!(
            lacks.prefs.get_string("artist_names").unwrap().contains("\tcomic\t"),
            "{case}"
        );
        assert!(sync(&phone, &desktop).is_none(), "{case}");
    }
}

/// So the desktop has nothing to adjust: each op's `old` is what its library held when the sync was planned.
#[test]
fn the_desktops_old_is_what_it_had() {
    let (phone, desktop) = differing_pair(false);
    set_new_cover(&desktop, &[JPEG, b"3"].concat());
    let line = "daft punk\tposter\tcomic\td.png\t1\nan unreadable line";
    desktop
        .prefs
        .edit()
        .put_string("artist_names", Some(line))
        .commit()
        .unwrap();
    assert!(desktop.sync_library(PHONE).unwrap().unreadable.contains("artistName"));
    let list = phone.named("Road  trip ").unwrap();
    phone.db.rename_playlist(list, "Later").unwrap();
    phone.picture(phone.paths.playlist_covers(), "4.jpg", &[JPEG, b"4"].concat());
    phone.db.set_cover(list, Some("4.jpg")).unwrap();
    set_style(&phone, "gothic");
    let had = desktop.items(PHONE);
    reply(plan(&phone, &desktop, PHONE, None).0);
    let sql = "SELECT pending FROM sync_peers";
    let pending: String = desktop.sql().query_row(sql, [], |r| r.get(0)).unwrap();
    let pending: Value = serde_json::from_str(&pending).unwrap();
    let ops: Vec<Op> = serde_json::from_value(pending["ops"].clone()).unwrap();
    let kinds: Vec<&str> = ops.iter().map(|op| op.kind.as_str()).collect();
    assert_eq!(kinds, ["artistName", "playlist"]);
    for op in &ops {
        assert_eq!(op.old.as_ref(), had.get(&key(&op.kind, &op.key)));
    }
}

/// A pair whose phone has a new cover and a new logo, planned but not applied.
fn two_pictures() -> (Device, Device, Reply, Outgoing) {
    let (phone, desktop) = synced_pair(everything);
    let p = phone.named("Road  trip ").unwrap();
    phone.picture(phone.paths.playlist_covers(), "2.jpg", JPEG_2);
    let logo = [PNG, b"new"].concat();
    phone.picture(phone.paths.playlist_logos(), "2.png", &logo);
    phone.db.set_cover(p, Some("2.jpg")).unwrap();
    phone.db.set_name_logo(p, Some("2.png")).unwrap();
    phone.db.rename_playlist(p, "New").unwrap();
    let (plan, sent) = plan(&phone, &desktop, PHONE, None);
    let r = reply(plan);
    assert_eq!(r.want.len(), 2);
    (phone, desktop, r, sent)
}

#[test]
fn one_picture_arrives_and_one_does_not() {
    // `done`, or the phone's next request with the new id
    for lost_done in [false, true] {
        let (phone, desktop, r, sent) = two_pictures();
        std::fs::remove_file(phone.paths.playlist_covers().join("2.jpg")).unwrap();
        phone_applies(&phone, &desktop, &r, sent);
        if !lost_done {
            desktop.sync_done(PHONE, &r.sync_id, 6).unwrap();
        }
        assert!(sync(&phone, &desktop).is_none());
        let [cover, logo] = cover_and_logo(&desktop, "New");
        assert_eq!(cover.as_deref(), Some("c.jpg"), "ours stays");
        assert!(desktop.paths.playlist_covers().join("c.jpg").is_file());
        assert!(logo.unwrap() != "l.png");
        assert_eq!(names_in(desktop.paths.playlist_logos()), 1);
        assert_eq!(desktop.sync_changes(PHONE).unwrap(), Changes::default());
        assert_eq!(staged(&desktop), 0);
        // a lost 200 makes the phone ask again
        desktop.sync_done(PHONE, &r.sync_id, 6).unwrap();
        assert!(desktop.sync_done(PHONE, "other", 6).is_err());
    }
}

#[test]
fn a_damaged_staged_picture_counts_as_missing() {
    let (phone, desktop, r, sent) = two_pictures();
    let file = desktop.paths.root.join("sync_pictures").join(hash(JPEG_2));
    desktop.sync_keep_picture(&hash(JPEG_2), JPEG_2).unwrap();
    std::fs::write(&file, JPEG).unwrap();
    // the next plan asks for it again
    let again = reply(plan(&phone, &desktop, PHONE, None).0);
    assert_eq!(again.want, r.want);
    phone_applies(&phone, &desktop, &again, sent);
    std::fs::write(&file, JPEG).unwrap();
    desktop.sync_done(PHONE, &again.sync_id, 6).unwrap();
    assert_eq!(cover_and_logo(&desktop, "New")[0].as_deref(), Some("c.jpg"));
    assert!(sync(&phone, &desktop).is_none());
}

#[test]
fn changed_during_sync_is_kept() {
    let (phone, desktop) = synced_pair(everything);
    phone
        .db
        .rename_playlist(phone.named("Road  trip ").unwrap(), "From phone")
        .unwrap();
    phone.note(A, "phone", 700);
    let p = desktop.named("Road  trip ").unwrap();
    sync_with(&phone, &desktop, PHONE, || {
        desktop.db.rename_playlist(p, "From desktop").unwrap();
        desktop.note(A, "desktop", 800);
        desktop
            .prefs
            .edit()
            .put_string("user_name", Some("Ann"))
            .commit()
            .unwrap();
    });
    assert_eq!(desktop.named("From desktop"), Some(p));
    let next = desktop.sync_changes(PHONE).unwrap();
    let kinds: Vec<&str> = next.set.keys().map(|k| k.0.as_str()).collect();
    assert_eq!(kinds, ["note", "playlist", "profile"]);
    sync(&phone, &desktop).unwrap();
    assert_settled(&phone, &desktop);
    assert!(phone.named("From desktop").is_some());
}

#[test]
fn play_during_sync_is_counted() {
    let (phone, desktop) = synced_pair(everything);
    for at in 20..23 {
        phone.db.count_play(A, at).unwrap();
    }
    sync_with(&phone, &desktop, PHONE, || desktop.db.count_play(A, 30).unwrap());
    assert_eq!((phone.plays(A), desktop.plays(A)), (4, 5));
    sync(&phone, &desktop).unwrap();
    assert_settled(&phone, &desktop);
    assert_eq!(phone.plays(A), 5);
}

#[test]
fn kept_playlist_is_sent_whole_next_time() {
    for change in 0..4 {
        let (phone, desktop) = synced_pair(everything);
        phone.db.delete_playlist(phone.named("Road  trip ").unwrap()).unwrap();
        let p = desktop.named("Road  trip ").unwrap();
        let uid = |d: &Device| d.items(PHONE).keys().find(|k| k.0 == "playlist").unwrap().1.clone();
        let before = uid(&desktop);
        sync_with(&phone, &desktop, PHONE, || match change {
            0 => desktop.db.set_logo_tint(p, false).unwrap(),
            1 => desktop.db.add_to_playlist(p, C, 5).unwrap(),
            2 => desktop
                .db
                .set_playlist_order(p, &[SongId(B.into()), SongId(A.into())])
                .unwrap(),
            _ => desktop.db.add_to_playlist(p, LOCAL, 5).unwrap(),
        });
        assert_eq!(uid(&desktop), before);
        let next = desktop.sync_changes(PHONE).unwrap();
        let sent: BTreeSet<&str> = next.set.keys().map(|k| k.0.as_str()).collect();
        assert_eq!(sent, BTreeSet::from(["member", "order", "playlist"]), "{change}");
        assert_eq!(
            next.set.keys().filter(|k| k.0 == "member").count(),
            2 + usize::from(change == 1)
        );
        sync(&phone, &desktop).unwrap();
        assert_settled(&phone, &desktop);
    }
}

#[test]
fn clear_during_sync_reaches_the_other_side() {
    let (phone, desktop) = synced_pair(everything);
    phone.db.count_play(A, 20).unwrap();
    phone.db.record_played(&song(B), 20).unwrap();
    phone.db.insert_listen(&listen(20, B, 40)).unwrap();
    sync_with(&phone, &desktop, PHONE, || desktop.db.clear_listening().unwrap());
    let empty = |d: &Device| d.count("plays") + d.count("history") + d.count("listens") == 0;
    assert!(empty(&desktop));
    sync(&phone, &desktop).unwrap();
    assert!(empty(&desktop) && empty(&phone));
    assert_settled(&phone, &desktop);
}

fn clear_at(d: &Device, at: i64) {
    d.db.clear_listening().unwrap();
    d.sql().execute("UPDATE sync_cleared SET at = ?", [at]).unwrap();
}

#[test]
fn an_older_clear_from_another_phone_does_not_stop_a_later_one() {
    for (at_a, at_b, left) in [(300, 100, 0), (100, 300, 1)] {
        let (a, desktop) = new_pair();
        let b = Device::new();
        b.sync_add_peer(DESKTOP, "pc").unwrap();
        desktop.sync_add_peer(PHONE_2, "Pixel 2").unwrap();
        desktop.song(A);
        sync(&a, &desktop).unwrap();
        sync_with(&b, &desktop, PHONE_2, || {}).unwrap();

        clear_at(&b, at_b);
        desktop.db.insert_listen(&listen(200, A, 40)).unwrap();
        desktop.db.count_play(A, 200).unwrap();
        sync(&a, &desktop).unwrap();
        clear_at(&a, at_a);
        let (p, sent) = plan(&a, &desktop, PHONE, None);
        let r = reply(p);
        phone_applies(&a, &desktop, &r, sent);
        sync_with(&b, &desktop, PHONE_2, || {}).unwrap();
        if left > 0 {
            desktop.db.insert_listen(&listen(400, A, 40)).unwrap();
            desktop.db.count_play(A, 400).unwrap();
        }
        desktop.sync_done(PHONE, &r.sync_id, 6).unwrap();
        for _ in 0..3 {
            sync(&a, &desktop);
            sync_with(&b, &desktop, PHONE_2, || {});
        }
        for d in [&a, &b, &desktop] {
            assert_eq!((d.count("listens"), d.count("plays")), (left, left), "{at_a} {at_b}");
            let at: i64 = d
                .sql()
                .query_row("SELECT at FROM sync_cleared", [], |r| r.get(0))
                .unwrap();
            assert_eq!(at, 300);
        }
        assert!(sync(&a, &desktop).is_none());
        assert!(sync_with(&b, &desktop, PHONE_2, || {}).is_none());
    }
}

#[test]
fn damaged_lines_stay_as_they_are() {
    let artist = "daft punk\tposter";
    for good in ["\ndaft punk\tposter\tcomic\td.png\t1", ""] {
        let (phone, mut desktop) = synced_pair(everything);
        let stored = format!("{artist}{good}");
        desktop
            .prefs
            .edit()
            .put_string("artist_names", Some(&stored))
            .put_string("picked_artists", Some("Daft Punk\nDaft Punk\thttps://m.example/d\t"))
            .commit()
            .unwrap();
        if good.is_empty() {
            // a first sync, as an artist this device can't read isn't one it removed
            phone.sync_send(DESKTOP, true).unwrap();
            sync(&phone, &desktop);
        }
        let line = phone.prefs.get_string("artist_names").unwrap().replace("comic", "neon");
        phone
            .prefs
            .edit()
            .put_string("artist_names", Some(&line))
            .commit()
            .unwrap();
        phone
            .prefs
            .edit()
            .put_string("picked_artists", Some("Daft Punk\tnew\t"))
            .commit()
            .unwrap();
        sync(&phone, &desktop);
        desktop.reopen();
        let names = desktop.prefs.get_string("artist_names").unwrap();
        let lines: Vec<&str> = names.lines().collect();
        assert_eq!((lines.len(), lines[0]), (2, artist));
        assert!(
            lines[1].starts_with("daft punk\t") && lines[1].contains("\tneon\t"),
            "{names}"
        );
        let picked = desktop.prefs.get_string("picked_artists").unwrap();
        assert_eq!(picked, "Daft Punk\nDaft Punk\tnew\t");
        assert!(sync(&phone, &desktop).is_none());

        // and a removal leaves them too
        phone
            .prefs
            .edit()
            .remove("artist_names")
            .remove("picked_artists")
            .commit()
            .unwrap();
        sync(&phone, &desktop).unwrap();
        assert_eq!(desktop.prefs.get_string("artist_names").unwrap(), artist);
        assert_eq!(desktop.prefs.get_string("picked_artists").unwrap(), "Daft Punk");
    }
}

#[test]
fn an_unreadable_record_is_set_aside_and_sync_starts_over() {
    for bytes in [&b"{\"ops\":5}"[..], b"\xff\x00"] {
        let (phone, mut desktop) = synced_pair(everything);
        phone
            .prefs
            .edit()
            .put_string("user_name", Some("Ann"))
            .commit()
            .unwrap();
        phone.trims.edit().put_string(A, Some("5,6")).commit().unwrap();
        let (p, sent) = plan(&phone, &desktop, PHONE, None);
        let r = reply(p);
        phone_applies(&phone, &desktop, &r, sent);
        let blocked = block(desktop.paths.trims());
        assert!(desktop.sync_done(PHONE, &r.sync_id, 6).is_err());
        std::fs::remove_dir(blocked).unwrap();
        let sql = "UPDATE sync_todo SET body = CAST(? AS TEXT)";
        assert_eq!(desktop.sql().execute(sql, [bytes]).unwrap(), 1);

        desktop.reopen();
        assert_eq!(desktop.count("sync_todo"), 0);
        let files = std::fs::read_dir(desktop.dir.path())
            .unwrap()
            .map(|f| f.unwrap().path());
        let kept: Vec<PathBuf> = files
            .filter(|f| f.file_name().unwrap().to_str().unwrap().starts_with("sync_todo"))
            .collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(std::fs::read(&kept[0]).unwrap(), bytes);

        let id = phone.sync_send(DESKTOP, false).unwrap().sync_id;
        let restart = desktop.sync_plan(PHONE, id.as_deref(), Changes::default(), None, 7);
        assert_eq!(restart.unwrap(), Plan::Restart);
        sync(&phone, &desktop).unwrap();
        for d in [&phone, &desktop] {
            assert_eq!(d.settings.picked_artists().len(), 1);
            assert_eq!(d.trims.get_string(A).as_deref(), Some("5,6"));
        }
        assert_eq!(phone.settings.name(), "Ann");
        assert_settled(&phone, &desktop);
    }
}

const LAST_TIME: i64 = 4_102_444_800_000;

#[test]
fn a_time_out_of_range_is_refused_and_never_sent() {
    let (_, desktop) = synced_pair(everything);
    let id = desktop.sync_send(PHONE, false).unwrap().sync_id;
    let u = uid(1);
    let playlist = |t: i64| {
        json!({"name": "P", "createdAt": t, "nameStyle": null, "nameShow": null, "logoTint": true,
            "cover": null, "nameLogo": null})
    };
    for (t, ok) in [(-1, false), (LAST_TIME + 1, false), (0, true), (LAST_TIME, true)] {
        let heard = json!({"songId": A, "secondsHeard": 1, "skipped": false});
        let items = [
            ("playlist", u.clone(), playlist(t)),
            ("member", format!("{u}/{A}"), json!({"addedAt": t})),
            ("saved", A.into(), json!({"savedAt": t})),
            ("note", A.into(), json!({"text": "t", "editedAt": t})),
            ("play", A.into(), json!({"count": 1, "lastPlayedAt": t})),
            ("history", A.into(), json!({"playedAt": t})),
            ("listen", t.to_string(), heard),
            ("cleared", "listening".into(), json!({"id": "x", "at": t})),
        ];
        for (kind, k, v) in items {
            let mut c = Changes::default();
            c.set.insert(key(kind, &k), v);
            let plan = desktop.sync_plan(PHONE, id.as_deref(), c, None, 5);
            assert_eq!(plan.is_ok(), ok, "{kind} {t}");
        }
    }

    for t in [-1, LAST_TIME + 1] {
        for phone_has in [true, false] {
            let (phone, desktop) = synced_pair(everything);
            let (d, other) = if phone_has {
                (&phone, &desktop)
            } else {
                (&desktop, &phone)
            };
            d.playlist("Bad", &[A]);
            let list = d.named("Road  trip ").unwrap();
            d.song(C);
            d.db.add_to_playlist(list, C, 5).unwrap();
            d.note(C, "bad", 5);
            d.note(B, "good", 5);
            let sql = d.sql();
            for (q, n) in [
                ("UPDATE playlists SET createdAt = ? WHERE name = 'Bad'", 1),
                ("UPDATE playlist_songs SET addedAt = ? WHERE songId = 'ccccccccccc'", 1),
                ("UPDATE song_notes SET editedAt = ? WHERE text = 'bad'", 1),
                (
                    "INSERT INTO plays (songId, count, lastPlayedAt) VALUES ('ccccccccccc', 1, ?)",
                    1,
                ),
                ("INSERT INTO history (songId, playedAt) VALUES ('ccccccccccc', ?)", 1),
                (
                    "INSERT INTO listens (startedAt, songId, secondsHeard, skipped) VALUES (?, 'ccccccccccc', 9, 0)",
                    1,
                ),
            ] {
                assert_eq!(sql.execute(&q.replace("ccccccccccc", C), [t]).unwrap(), n, "{q}");
            }
            let order = other.order(other.named("Road  trip ").unwrap());
            sync(&phone, &desktop).unwrap();
            assert_eq!(other.db.note(B).unwrap().as_deref(), Some("good"));
            assert_eq!(other.db.note(C).unwrap(), None);
            assert!(other.named("Bad").is_none());
            assert_eq!(other.order(other.named("Road  trip ").unwrap()), order);
            for table in ["plays", "history", "listens"] {
                let sql = format!("SELECT COUNT(*) FROM {table} WHERE songId = ?");
                let n: i64 = other.sql().query_row(&sql, [C], |r| r.get(0)).unwrap();
                assert_eq!(n, 0, "{table}");
            }
            assert!(d.order(list).contains(&C.to_string()));
            assert!(sync(&phone, &desktop).is_none());
            // a clear that can't be sent counts as none, so nothing is listed again
            sql.execute("DELETE FROM sync_cleared", []).unwrap();
            sql.execute("INSERT INTO sync_cleared (id, at) VALUES ('x', ?)", [t])
                .unwrap();
            assert_eq!(
                d.sync_changes(if phone_has { DESKTOP } else { PHONE }).unwrap(),
                Changes::default()
            );
        }
    }
}

#[test]
fn a_station_the_list_cannot_read_stays_on_the_other_side() {
    let (phone, desktop) = synced_pair(everything);
    let ours = desktop.prefs.get_string("radio_favourites").unwrap();
    let mut list: Value = serde_json::from_str(&phone.prefs.get_string("radio_favourites").unwrap()).unwrap();
    for field in ["url", "url_resolved"] {
        list[0][field] = json!("");
    }
    list.as_array_mut()
        .unwrap()
        .push(json!({"stationuuid": "nameless", "name": 5, "url": "https://x"}));
    let theirs = list.to_string();
    phone
        .prefs
        .edit()
        .put_string("radio_favourites", Some(&theirs))
        .commit()
        .unwrap();
    sync(&phone, &desktop).unwrap();
    assert_eq!(desktop.prefs.get_string("radio_favourites").unwrap(), ours);
    assert_eq!(phone.prefs.get_string("radio_favourites").unwrap(), theirs);
    assert!(sync(&phone, &desktop).is_none());
}

#[test]
fn phone_finished_but_answer_was_lost() {
    let (phone, desktop) = synced_pair(everything);
    phone.note(B, "phone", 9);
    desktop.note(C, "desktop", 9);
    phone.db.count_play(A, 20).unwrap();
    desktop.db.count_play(A, 20).unwrap();
    let (p, sent) = plan(&phone, &desktop, PHONE, None);
    phone_applies(&phone, &desktop, &reply(p), sent);
    assert_eq!(desktop.db.note(B).unwrap(), None);
    assert!(sync(&phone, &desktop).is_none());
    assert_settled(&phone, &desktop);
    assert_eq!(desktop.plays(A), 3);
}

#[test]
fn phone_never_applied() {
    let (phone, desktop) = synced_pair(everything);
    phone.note(B, "phone", 9);
    desktop.db.count_play(A, 20).unwrap();
    let first = reply(plan(&phone, &desktop, PHONE, None).0);
    let second = sync(&phone, &desktop).unwrap();
    assert_ne!(first.sync_id, second.sync_id);
    assert!(desktop.sync_done(PHONE, &first.sync_id, 7).is_err());
    assert_settled(&phone, &desktop);
    assert_eq!(phone.plays(A), 2);
}

/// Makes a write to this file fail, as a full disk would.
fn block(file: PathBuf) -> PathBuf {
    let mut tmp = file.into_os_string();
    tmp.push(".tmp");
    std::fs::create_dir(&tmp).unwrap();
    tmp.into()
}

#[test]
fn crash_before_settings_are_written() {
    let (phone, mut desktop) = synced_pair(everything);
    phone
        .prefs
        .edit()
        .put_string("user_name", Some("Ann"))
        .commit()
        .unwrap();
    phone.trims.edit().put_string(A, Some("5,6")).commit().unwrap();
    let (p, sent) = plan(&phone, &desktop, PHONE, None);
    let r = reply(p);
    phone_applies(&phone, &desktop, &r, sent);
    let blocked = block(desktop.paths.trims());
    assert!(desktop.sync_done(PHONE, &r.sync_id, 6).is_err());
    assert_eq!(desktop.count("sync_todo"), 1);
    std::fs::remove_dir(blocked).unwrap();
    desktop.reopen();
    assert_eq!(desktop.count("sync_todo"), 0);
    assert_eq!(desktop.settings.name(), "Ann");
    assert_eq!(desktop.trims.get_string(A).as_deref(), Some("5,6"));
    assert_eq!(desktop.sync_changes(PHONE).unwrap(), Changes::default());
    assert_settled(&phone, &desktop);
}

#[test]
fn todo_leaves_a_newer_edit_alone() {
    let (phone, mut desktop) = synced_pair(everything);
    phone
        .prefs
        .edit()
        .put_string("user_name", Some("Ann"))
        .put_string("user_bio", Some("b"))
        .commit()
        .unwrap();
    let (p, sent) = plan(&phone, &desktop, PHONE, None);
    let r = reply(p);
    phone_applies(&phone, &desktop, &r, sent);
    let blocked = block(desktop.paths.settings());
    assert!(desktop.sync_done(PHONE, &r.sync_id, 6).is_err());
    std::fs::remove_dir(blocked).unwrap();
    desktop.store = None;
    let file = PrefsFile::open(desktop.dir.path().join("settings.json"));
    file.edit().put_string("user_name", Some("Newer")).commit().unwrap();
    desktop.reopen();
    assert_eq!(
        (desktop.settings.name(), desktop.settings.bio()),
        ("Newer".into(), "b".into())
    );
    sync(&phone, &desktop).unwrap();
    assert_settled(&phone, &desktop);
    assert_eq!(phone.settings.name(), "Newer");
}

#[test]
fn a_crash_after_any_step_loses_nothing() {
    let triggers = [
        "CREATE TRIGGER stop BEFORE INSERT ON sync_todo BEGIN SELECT RAISE(ABORT, 'stop'); END",
        "CREATE TRIGGER stop BEFORE DELETE ON sync_todo BEGIN SELECT RAISE(ABORT, 'stop'); END",
    ];
    for step in 0..8 {
        let (phone, mut desktop) = synced_pair(everything);
        let p = phone.named("Road  trip ").unwrap();
        phone.picture(phone.paths.playlist_covers(), "2.jpg", JPEG_2);
        phone.picture(phone.paths.playlist_logos(), "2.png", PNG_2);
        phone.picture(phone.paths.artist_logos(), "2.png", PNG);
        phone.db.set_cover(p, Some("2.jpg")).unwrap();
        phone.db.set_name_logo(p, Some("2.png")).unwrap();
        phone
            .prefs
            .edit()
            .put_string("artist_names", Some("daft punk\tposter\tcomic\t2.png\t1"))
            .commit()
            .unwrap();
        phone.trims.edit().put_string(B, Some("5,6")).commit().unwrap();
        phone.song(C);
        phone.db.mark_saved(C, Path::new("/c"), None, 5).unwrap();
        phone.db.count_play(A, 20).unwrap();
        desktop.db.count_play(A, 21).unwrap();
        let (plan, sent) = plan(&phone, &desktop, PHONE, None);
        let r = reply(plan);
        phone_applies(&phone, &desktop, &r, sent);

        let paths = desktop.paths.clone();
        let dirs = [paths.playlist_covers(), paths.playlist_logos(), paths.artist_logos()];
        let aside = |d: &PathBuf| d.with_extension("aside");
        let files = [paths.trims(), paths.settings(), paths.restore_pending()];
        let mut blocked = None;
        match step {
            0..3 => {
                std::fs::rename(&dirs[step], aside(&dirs[step])).unwrap();
                std::fs::write(&dirs[step], "").unwrap();
            }
            3..5 => desktop.sql().execute_batch(triggers[step - 3]).unwrap(),
            _ => blocked = Some(block(files[step - 5].clone())),
        }
        assert!(desktop.sync_done(PHONE, &r.sync_id, 6).is_err(), "{step}");
        desktop.store = None;
        match step {
            0..3 => {
                std::fs::remove_file(&dirs[step]).unwrap();
                std::fs::rename(aside(&dirs[step]), &dirs[step]).unwrap();
            }
            3..5 => Connection::open(paths.music_db())
                .unwrap()
                .execute_batch("DROP TRIGGER stop")
                .unwrap(),
            _ => std::fs::remove_dir(blocked.unwrap()).unwrap(),
        }
        desktop.reopen();
        // from the transaction on, the restart alone finishes it
        assert_eq!(desktop.trims.contains(B), step > 3, "{step}");
        assert!(sync(&phone, &desktop).is_none(), "{step}");
        assert_settled(&phone, &desktop);
        assert_eq!((phone.plays(A), desktop.plays(A)), (3, 3), "{step}");
        assert_eq!(desktop.restore.ids(), [SongId(C.into())], "{step}");
        for dir in dirs {
            assert_eq!(names_in(dir), 1, "{step}");
        }
    }
}

#[test]
fn unknown_id_restarts() {
    let (phone, desktop) = synced_pair(everything);
    let set = phone.sync_changes(DESKTOP).unwrap();
    assert_eq!(
        desktop.sync_plan(PHONE, Some("nope"), set.clone(), None, 5).unwrap(),
        Plan::Restart
    );
    // a first sync that never ended isn't a base for the next one either
    let first = desktop.sync_plan(PHONE, None, set.clone(), None, 5).unwrap();
    assert!(matches!(first, Plan::Apply(_)));
    let old = phone.sync_send(DESKTOP, false).unwrap().sync_id;
    assert_eq!(
        desktop.sync_plan(PHONE, old.as_deref(), set, None, 5).unwrap(),
        Plan::Restart
    );
    sync(&phone, &desktop).unwrap();
    assert_settled(&phone, &desktop);
}

#[test]
fn forgotten_peer_starts_over() {
    let (phone, desktop) = synced_pair(everything);
    phone.playlist("Later", &[C]);
    plan(&phone, &desktop, PHONE, None);
    desktop.sync_forget_peer(PHONE).unwrap();
    for t in ["sync_peers", "sync_copy", "sync_playlists", "sync_local"] {
        assert_eq!(desktop.count(t), 0, "{t}");
    }
    assert!(
        desktop
            .prefs
            .all()
            .keys()
            .chain(desktop.trims.all().keys())
            .all(|k| !k.starts_with("sync_stamp"))
    );
    let out = phone.sync_send(DESKTOP, false).unwrap();
    assert!(
        desktop
            .sync_plan(PHONE, out.sync_id.as_deref(), out.changes, None, 5)
            .is_err()
    );
    desktop.sync_add_peer(PHONE, "Pixel").unwrap();
    // deleted while they weren't paired: a first sync never removes
    desktop.db.delete_note(A).unwrap();
    sync(&phone, &desktop).unwrap();
    assert!(desktop.db.note(A).unwrap().is_some());
    assert_settled(&phone, &desktop);
}

#[test]
fn new_add_on_starts_off() {
    let (phone, desktop) = synced_pair(everything);
    let list = json!([
        {"key": "one", "base": "https://a.example/one", "name": "Uno", "on": true},
        {"key": "two", "base": "https://a.example/two", "name": "Two", "on": true}]);
    phone
        .prefs
        .edit()
        .put_string("add_ons", Some(&list.to_string()))
        .commit()
        .unwrap();
    sync(&phone, &desktop).unwrap();
    assert_settled(&phone, &desktop);
    let raw: Value = serde_json::from_str(&desktop.settings.add_ons_raw().unwrap()).unwrap();
    assert_eq!(
        raw[0],
        json!({"key": "one", "base": "https://a.example/one", "name": "Uno", "on": true})
    );
    assert_eq!(
        (&raw[1]["base"], &raw[1]["on"]),
        (&json!("https://a.example/two"), &json!(false))
    );
    // the app drops an add-on without a key like this, which would look like a removal
    let k = raw[1]["key"].as_str().unwrap();
    assert!((1..=24).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()));
}

#[test]
fn a_new_add_on_knows_the_phone_it_came_from() {
    let (phone, desktop) = synced_pair(everything);
    phone.settings.change_add_ons(|l| {
        l[0]["name"] = json!("Uno");
        l.push(json!({"key": "two", "base": "https://a.example/two", "name": "Two", "on": true}));
    });
    sync(&phone, &desktop).unwrap();
    assert_settled(&phone, &desktop);
    let raw: Value = serde_json::from_str(&desktop.settings.add_ons_raw().unwrap()).unwrap();
    assert_eq!((&raw[0]["from"], &raw[1]["from"]), (&json!(null), &json!("Pixel")));
}

/// Adds a song that never leaves the device.
fn add_local(d: &Device, p: PlaylistId, song: &str) {
    d.song(song);
    d.db.add_to_playlist(p, song, 9).unwrap();
}

#[test]
fn a_sync_without_changes_saves_the_local_counts() {
    let (phone, desktop) = synced_pair(everything);
    let ours = desktop.named("Road  trip ").unwrap();
    add_local(&desktop, ours, LOCAL);
    assert!(sync(&phone, &desktop).is_none());
    assert!(desktop.sync_changes(PHONE).unwrap().keep.is_empty());
    phone.db.delete_playlist(phone.named("Road  trip ").unwrap()).unwrap();
    sync(&phone, &desktop).unwrap();
    assert_eq!(desktop.named("Road  trip "), None);
    assert_settled(&phone, &desktop);
}

#[test]
fn a_local_song_added_during_a_sync_without_changes_keeps_its_playlist() {
    let (phone, desktop) = synced_pair(everything);
    let ours = desktop.named("Road  trip ").unwrap();
    add_local(&desktop, ours, LOCAL);
    let (plan, _) = plan_while(&phone, &desktop, || add_local(&desktop, ours, "local:/m/later.mp3"));
    assert_eq!(plan.unwrap(), Plan::Same);
    phone.db.delete_playlist(phone.named("Road  trip ").unwrap()).unwrap();
    sync(&phone, &desktop).unwrap();
    assert!(desktop.named("Road  trip ").is_some() && phone.named("Road  trip ").is_some());
    assert_settled(&phone, &desktop);
}

/// Damaged rows: a count below 0 and one above what Android can hold.
#[test]
fn damaged_counts_stay_here_and_block_nothing() {
    let (phone, desktop) = new_pair();
    desktop
        .sql()
        .execute_batch(&format!(
            "INSERT INTO plays VALUES ('{A}', -5, 1), ('{B}', 3000000000, 1), ('{C}', 2, 1);
             INSERT INTO listens (startedAt, songId, secondsHeard, skipped)
             VALUES (1, '{A}', -1, 0), (2, '{A}', 3000000000, 0), (3, '{A}', 40, 0);"
        ))
        .unwrap();
    let set = desktop.sync_changes(PHONE).unwrap().set;
    let keys: Vec<_> = set
        .keys()
        .filter(|k| k.0 == "play" || k.0 == "listen")
        .cloned()
        .collect();
    assert_eq!(keys, [key("listen", "3"), key("play", C)]);
    sync(&phone, &desktop).unwrap();
    assert_eq!((phone.plays(A), phone.plays(B), phone.plays(C)), (0, 0, 2));
    assert!(sync(&phone, &desktop).is_none());
    // what the phone counts replaces a number that can't be used
    for id in [A, B] {
        phone.db.count_play(id, 9).unwrap();
    }
    sync(&phone, &desktop).unwrap();
    assert_eq!((desktop.plays(A), desktop.plays(B)), (1, 1));
}

#[test]
fn a_song_length_that_does_not_fit_is_zero() {
    let (_phone, desktop) = new_pair();
    for (sent, kept) in [
        (json!(-5), 0),
        (json!(1i64 << 32), 0),
        (json!(u64::MAX), 0),
        (json!(u32::MAX), u32::MAX),
    ] {
        let details = json!({"id": A, "title": "T", "artist": "X", "durationSec": sent, "thumbnailUrl": null});
        let c: Changes = serde_json::from_value(json!({"songs": [details]})).unwrap();
        assert_eq!(c.songs[0].duration_sec, kept);
    }
    let p = desktop.playlist("P", &[A, B]);
    for (id, stored) in [(A, -5), (B, 1i64 << 32)] {
        desktop
            .sql()
            .execute("UPDATE songs SET durationSec = ? WHERE id = ?", (stored, id))
            .unwrap();
    }
    let sent = desktop.sync_changes(PHONE).unwrap().songs;
    assert_eq!(sent.iter().map(|s| s.duration_sec).collect::<Vec<_>>(), [0, 0]);
    assert_eq!(desktop.order(p), [A, B]);
}

#[test]
fn new_artists_go_last_and_new_stations_first() {
    let (phone, desktop) = synced_pair(everything);
    phone
        .prefs
        .edit()
        .put_string("picked_artists", Some("Abba\tu\tt\nDaft Punk\thttps://m.example/d\t"))
        .put_string("artist_names", Some("abba\t\t\t\t\ndaft punk\tposter\tneon\td.png\t"))
        .put_string(
            "radio_favourites",
            Some(r#"[{"stationuuid":"s1","name":"New name","url":"http://h"},{"stationuuid":"s2","name":"Two","url":"http://t"}]"#),
        )
        .commit()
        .unwrap();
    let logo = desktop.settings.artist_names()["daft punk"].logo_file.clone().unwrap();
    phone.picture(phone.paths.artist_logos(), "d.png", PNG_2);
    sync(&phone, &desktop).unwrap();
    assert_settled(&phone, &desktop);
    let text = |k: &str| desktop.prefs.get_string(k).unwrap();
    assert_eq!(text("picked_artists"), "Daft Punk\thttps://m.example/d\t\nAbba\tu\tt");
    assert_eq!(
        text("artist_names"),
        format!("daft punk\tposter\tneon\t{logo}\t\nabba\t\t\t\t")
    );
    let stations: Value = serde_json::from_str(&text("radio_favourites")).unwrap();
    assert_eq!(
        stations,
        json!([{"stationuuid": "s2", "name": "Two", "url": "http://t"}, {"stationuuid": "s1", "name": "New name", "url": "http://h"}])
    );
}

#[test]
fn saved_goes_to_the_waiting_list() {
    let (phone, desktop) = new_pair();
    for id in [A, B, C] {
        phone.song(id);
        phone.db.mark_saved(id, Path::new("/x"), None, 5).unwrap();
    }
    desktop.song(A);
    desktop.db.mark_saved(A, Path::new("/a"), None, 6).unwrap();
    desktop.restore.add(&[SongId(B.into())]).unwrap();
    sync(&phone, &desktop).unwrap();
    assert_eq!(desktop.restore.ids(), [SongId(B.into()), SongId(C.into())]);
    assert_eq!(desktop.db.song(C).unwrap().unwrap().title, song(C).title);
    assert_settled(&phone, &desktop);
}

#[test]
fn forgotten_download_is_not_offered_again() {
    let (phone, desktop) = synced_pair(everything);
    assert_eq!(phone.restore.ids(), [SongId(A.into())]);
    phone.restore.forget();
    desktop.note(B, "x", 9);
    sync(&phone, &desktop).unwrap();
    assert!(phone.restore.ids().is_empty());
    // removing the download stays on this device too
    desktop.db.clear_saved(A).unwrap();
    assert_settled(&phone, &desktop);
}

fn uid(n: u8) -> String {
    format!("{n:032x}")
}

fn set(items: &[(&str, &str, Value)]) -> Changes {
    Changes {
        set: items.iter().map(|(kind, k, v)| (key(kind, k), v.clone())).collect(),
        ..Changes::default()
    }
}

#[test]
fn bad_input_changes_nothing() {
    let (_phone, desktop) = synced_pair(everything);
    let u = uid(1);
    let playlist = |field: &str, v: Value| {
        let mut p = json!({"name": "P", "createdAt": 1, "nameStyle": null, "nameShow": null, "logoTint": true,
            "cover": null, "nameLogo": null});
        p[field] = v;
        p
    };
    let long = "x".repeat(17 * 1024);
    let bad = [
        ("mystery", "x", json!(1)),
        ("note", "../x", json!({"text": "t", "editedAt": 1})),
        ("note", LOCAL, json!({"text": "t", "editedAt": 1})),
        ("note", A, json!({"text": long, "editedAt": 1})),
        ("note", A, json!({"text": 1, "editedAt": 1})),
        ("note", A, json!({"text": "t"})),
        ("note", A, json!({"text": "t", "editedAt": 1, "more": 1})),
        ("trim", A, json!(5)),
        ("trim", "sync_stamp_a1a1", json!("x")),
        ("play", A, json!({"count": -1, "lastPlayedAt": 1})),
        ("play", A, json!({"count": 1i64 << 40, "lastPlayedAt": 1})),
        ("play", A, json!({"count": 1.5, "lastPlayedAt": 1})),
        ("history", A, json!({"playedAt": "1"})),
        (
            "listen",
            "soon",
            json!({"songId": A, "secondsHeard": 1, "skipped": false}),
        ),
        (
            "listen",
            "5",
            json!({"songId": "a/b", "secondsHeard": 1, "skipped": false}),
        ),
        ("listen", "5", json!({"songId": A, "secondsHeard": 1, "skipped": 0})),
        ("saved", A, json!(true)),
        ("cleared", "all", json!({"id": "x", "at": 1})),
        ("cleared", "listening", json!({"id": 1, "at": 1})),
        ("profile", "fanart_key", json!("x")),
        ("profile", "user_name", json!("n".repeat(5 * 1024))),
        ("artist", " ", json!({"name": " ", "url": "", "thumbnailUrl": null})),
        (
            "artistName",
            "x",
            json!({"show": null, "style": "a", "logoFile": "../x", "tint": null}),
        ),
        (
            "artistName",
            "x",
            json!({"show": null, "style": null, "logoFile": null, "tint": null}),
        ),
        ("notSuggested", A, json!(false)),
        ("addOn", "https://x", json!({"name": "X", "base": "https://y"})),
        ("station", "s", json!({"stationuuid": "t"})),
        ("station", "s", json!([])),
        ("lyricsShift", A, json!(1i64 << 40)),
        ("lyricsPick", A, json!(null)),
        ("order", &u, json!([A, "../x"])),
        ("order", &u, json!("x")),
        ("member", &u, json!({"addedAt": 1})),
        ("member", &format!("{u}/../x"), json!({"addedAt": 1})),
        ("playlist", "ABCDEF", playlist("name", json!("P"))),
        ("playlist", &uid(1).replace('0', "A"), playlist("name", json!("P"))),
        ("playlist", "new:x", playlist("name", json!("P"))),
        ("playlist", &u, playlist("name", json!(null))),
        ("playlist", &u, playlist("logoTint", json!(null))),
        ("playlist", &u, playlist("cover", json!("abc"))),
    ]
    .map(|(kind, k, v)| set(&[("note", B, json!({"text": "good", "editedAt": 1})), (kind, k, v)]));
    let mut bad = Vec::from(bad);
    for k in [
        ("mystery", "x"),
        ("note", "../x"),
        ("playlist", "x"),
        ("play", A),
        ("saved", A),
    ] {
        bad.push(Changes {
            gone: BTreeSet::from([key(k.0, k.1)]),
            ..Changes::default()
        });
    }
    bad.push(Changes {
        songs: vec![song("../x")],
        ..Changes::default()
    });
    let before = desktop.items(PHONE);
    for c in bad {
        assert!(desktop.sync_plan(PHONE, None, c.clone(), None, 5).is_err(), "{c:?}");
    }
    assert_eq!(desktop.items(PHONE), before);
    let pending: Option<String> = desktop
        .sql()
        .query_row("SELECT pending FROM sync_peers", [], |r| r.get(0))
        .unwrap();
    assert_eq!(pending, None);
}

#[test]
fn unwanted_picture_is_refused() {
    let (phone, desktop) = synced_pair(everything);
    let big = [JPEG, &vec![0; 5 * 1024 * 1024]].concat();
    let p = phone.named("Road  trip ").unwrap();
    let mut c = phone.sync_changes(DESKTOP).unwrap();
    let k = phone.items(DESKTOP).keys().find(|k| k.0 == "playlist").unwrap().clone();
    for (bytes, sent, ok) in [
        (JPEG_2, JPEG_2, true),
        (&[0xFF, 0xD8, 0xFF, 3], JPEG, false),
        (&[0xFF, 0xD8, 0xFF, 4], PNG, false),
        (PNG_2, PNG_2, false),
        (&big, &big, false),
    ] {
        let mut v = phone.items(DESKTOP)[&k].clone();
        v["cover"] = json!(hash(bytes));
        c.set.insert(k.clone(), v);
        let id = phone.sync_send(DESKTOP, false).unwrap().sync_id;
        let r = reply(desktop.sync_plan(PHONE, id.as_deref(), c.clone(), None, 5).unwrap());
        assert_eq!(r.want, [hash(bytes)]);
        assert_eq!(desktop.sync_keep_picture(&r.want[0], sent).is_ok(), ok);
        assert!(
            desktop.sync_keep_picture(&hash(PNG), PNG).is_err(),
            "nobody asked for this one"
        );
        assert_eq!(staged(&desktop), usize::from(ok));
    }
    assert_eq!(desktop.sync_picture("../../settings.json"), None);
    assert_eq!(desktop.sync_picture(&hash(JPEG)).as_deref(), Some(JPEG));
    assert!(phone.db.cover_of(p).unwrap().is_some());
}

#[test]
fn long_emoji_note_is_kept_exactly() {
    let (phone, desktop) = synced_pair(everything);
    let text = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}".repeat(140);
    phone.note(B, &text, 9);
    sync(&phone, &desktop).unwrap();
    assert_eq!(desktop.db.note(B).unwrap().unwrap(), text);
    assert_settled(&phone, &desktop);
}

#[test]
fn adding_to_a_deleted_playlist_is_an_error_not_a_panic() {
    let d = Device::new();
    let p = d.playlist("P", &[A]);
    let row = d.db.playlist_song(p, A).unwrap().unwrap();
    d.db.delete_playlist(p).unwrap();
    assert!(d.db.add_to_playlist(p, A, 1).is_err());
    assert!(d.db.put_back(&row).is_err());
    assert_eq!(d.count("playlist_songs"), 0);
}

#[test]
fn corrupt_settings_restart_instead_of_removing() {
    for file in ["settings.json", "trims.json"] {
        for lost_on_phone in [false, true] {
            let (mut phone, mut desktop) = synced_pair(everything);
            let d = if lost_on_phone { &mut phone } else { &mut desktop };
            d.store = None;
            std::fs::write(d.dir.path().join(file), "{broken").unwrap();
            d.reopen();
            if !lost_on_phone {
                let out = phone.sync_send(DESKTOP, false).unwrap();
                let id = out.sync_id.as_deref();
                assert_eq!(
                    desktop.sync_plan(PHONE, id, out.changes, None, 5).unwrap(),
                    Plan::Restart
                );
            }
            sync(&phone, &desktop).unwrap();
            assert_settled(&phone, &desktop);
            assert_eq!(
                (phone.settings.name(), desktop.settings.name()),
                ("Sam".into(), "Sam".into())
            );
            assert!(phone.trims.contains(A) && desktop.trims.contains(A));
            assert_eq!(desktop.settings.picked_artists().len(), 1);
        }
    }
}

#[test]
fn a_file_lost_during_a_first_sync_restarts() {
    let (phone, mut desktop) = new_pair();
    everything(&desktop);
    let (p, sent) = plan(&phone, &desktop, PHONE, None);
    let r = reply(p);
    phone_applies(&phone, &desktop, &r, sent);
    desktop.store = None;
    std::fs::write(desktop.dir.path().join("settings.json"), "{broken").unwrap();
    desktop.reopen();
    desktop.sync_done(PHONE, &r.sync_id, 6).unwrap();
    sync(&phone, &desktop).unwrap();
    assert_eq!(
        (phone.settings.name(), desktop.settings.name()),
        ("Sam".into(), "Sam".into())
    );
    assert_settled(&phone, &desktop);
}

/// A first sync that fails while it reads the library has its stamps in both files by then.
#[test]
fn stamps_are_written_before_the_library_is_read() {
    let (phone, desktop) = synced_pair(everything);
    let stamps = |d: &Device, peer: &str| {
        ["settings.json", "trims.json"].map(|f| {
            let text = std::fs::read_to_string(d.dir.path().join(f)).unwrap();
            let all: serde_json::Value = serde_json::from_str(&text).unwrap();
            all[format!("sync_stamp_{peer}")].clone()
        })
    };
    let before = [stamps(&phone, DESKTOP), stamps(&desktop, PHONE)];
    let hide = "ALTER TABLE song_notes RENAME TO hidden";
    for d in [&phone, &desktop] {
        d.sql().execute_batch(hide).unwrap();
    }
    assert!(phone.sync_send(DESKTOP, true).is_err());
    assert!(desktop.sync_plan(PHONE, None, Changes::default(), None, 5).is_err());
    let after = [stamps(&phone, DESKTOP), stamps(&desktop, PHONE)];
    for (b, a) in before.iter().flatten().zip(after.iter().flatten()) {
        assert!(!a.is_null() && a != b);
    }
}

/// A sync of which only the plan is made here, with `meanwhile` during its merge.
fn plan_while(phone: &Device, desktop: &Device, meanwhile: impl FnOnce()) -> (store::Result<Plan>, Outgoing) {
    let out = phone.sync_send(DESKTOP, false).unwrap();
    let id = out.sync_id.as_deref();
    let plan = desktop.sync_plan_with(PHONE, id, out.changes.clone(), None, 5, meanwhile);
    (plan, out)
}

fn finish(phone: &Device, desktop: &Device, plan: Plan, sent: Outgoing) {
    let r = reply(plan);
    phone_applies(phone, desktop, &r, sent);
    desktop.sync_done(PHONE, &r.sync_id, 6).unwrap();
}

#[test]
fn an_edit_during_the_merge_goes_with_the_next_sync() {
    let (phone, desktop) = synced_pair(everything);
    phone.note(A, "phone", 700);
    phone.trims.edit().put_string(A, Some("3000,4000")).commit().unwrap();
    phone.picture(phone.paths.playlist_covers(), "p.jpg", JPEG_2);
    let theirs = phone.named("Road  trip ").unwrap();
    phone.db.set_cover(theirs, Some("p.jpg")).unwrap();
    let ours = desktop.named("Road  trip ").unwrap();
    let (plan, sent) = plan_while(&phone, &desktop, || {
        desktop.note(A, "desktop", 800);
        desktop.trims.edit().put_string(A, Some("5000,6000")).commit().unwrap();
        desktop.db.rename_playlist(ours, "Renamed").unwrap();
        desktop.playlist("New", &[C]);
    });
    finish(&phone, &desktop, plan.unwrap(), sent);
    assert_eq!(desktop.db.note(A).unwrap().as_deref(), Some("desktop"));
    assert_eq!(desktop.trims.get_string(A).as_deref(), Some("5000,6000"));
    assert!(desktop.named("Renamed").is_some() && desktop.named("New").is_some());
    assert!(phone.named("New").is_none());

    sync(&phone, &desktop).unwrap();
    for d in [&phone, &desktop] {
        assert_eq!(d.db.note(A).unwrap().as_deref(), Some("desktop"));
        assert_eq!(d.trims.get_string(A).as_deref(), Some("5000,6000"));
        assert!(d.named("Renamed").is_some() && d.named("New").is_some());
    }
    assert_settled(&phone, &desktop);
}

#[test]
fn a_delete_during_the_merge_goes_with_the_next_sync() {
    let (phone, desktop) = synced_pair(everything);
    phone.note(C, "new", 700);
    let ours = desktop.named("Road  trip ").unwrap();
    let (plan, sent) = plan_while(&phone, &desktop, || {
        desktop.db.delete_playlist(ours).unwrap();
        desktop.db.delete_note(A).unwrap();
    });
    finish(&phone, &desktop, plan.unwrap(), sent);
    assert!(desktop.named("Road  trip ").is_none() && desktop.db.note(A).unwrap().is_none());
    assert!(phone.named("Road  trip ").is_some());

    sync(&phone, &desktop).unwrap();
    for d in [&phone, &desktop] {
        assert!(d.named("Road  trip ").is_none() && d.db.note(A).unwrap().is_none());
        assert_eq!(d.db.note(C).unwrap().as_deref(), Some("new"));
    }
    assert_settled(&phone, &desktop);
}

#[test]
fn a_clear_during_the_merge_is_kept() {
    let (phone, desktop) = synced_pair(everything);
    phone.db.insert_listen(&listen(9500, B, 40)).unwrap();
    phone.db.count_play(B, 9500).unwrap();
    let (plan, sent) = plan_while(&phone, &desktop, || desktop.db.clear_listening().unwrap());
    finish(&phone, &desktop, plan.unwrap(), sent);
    for table in ["listens", "plays", "history"] {
        assert_eq!(desktop.count(table), 0, "{table}");
    }
    sync(&phone, &desktop).unwrap();
    for table in ["listens", "plays", "history"] {
        assert_eq!((phone.count(table), desktop.count(table)), (0, 0), "{table}");
    }
    assert_settled(&phone, &desktop);
}

/// Without the app's lock, as another program or window could do it.
#[test]
fn a_plan_that_no_longer_fits_is_not_stored() {
    let not_paired = "this device is not paired";
    let replaced = "this sync was replaced by a newer one";
    for (change, answer) in [
        ("DELETE FROM sync_peers", Err(not_paired)),
        ("INSERT INTO sync_key (id) VALUES ('another')", Err(not_paired)),
        ("UPDATE sync_peers SET syncId = 'another'", Ok(Plan::Restart)),
        ("UPDATE sync_peers SET stamp = 'another'", Ok(Plan::Restart)),
        ("UPDATE sync_peers SET pending = '{}'", Err(replaced)),
        ("INSERT INTO sync_todo (body) VALUES ('{}')", Err(replaced)),
    ] {
        for edited in [true, false] {
            let (phone, desktop) = synced_pair(everything);
            if edited {
                phone.note(C, "new", 700);
            }
            let row = |d: &Device| -> Vec<(Option<String>, Option<i64>)> {
                let sql = d.sql();
                let mut rows = sql.prepare("SELECT pending, lastAt FROM sync_peers").unwrap();
                let rows = rows.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
                rows.map(|r| r.unwrap()).collect()
            };
            let mut before = vec![];
            let (plan, _) = plan_while(&phone, &desktop, || {
                desktop.sql().execute_batch(change).unwrap();
                before = row(&desktop);
            });
            match (plan, &answer) {
                (Ok(plan), Ok(expected)) => assert_eq!(plan, *expected, "{change}"),
                (Err(StoreError::Sync(why)), Err(expected)) => assert_eq!(why, *expected, "{change}"),
                other => panic!("{change}: {other:?}"),
            }
            assert_eq!(row(&desktop), before, "{change}");
        }
    }
}

#[test]
fn restore_never_removes_on_the_phone() {
    let (phone, desktop) = synced_pair(everything);
    let backups = desktop.backups("test");
    let empty = Device::new().backups("test").build(1).unwrap();
    // also when the restore lands between the plan and the end of a first sync
    let desktop_2 = Device::new();
    desktop_2.sync_add_peer(PHONE, "Pixel").unwrap();
    backups.restore(&empty, 5).unwrap();
    for f in [&desktop.prefs, &desktop.trims] {
        assert!(f.all().keys().all(|k| !k.starts_with("sync_stamp")));
    }
    assert!(desktop.settings.picked_artists().is_empty());
    sync(&phone, &desktop).unwrap();
    assert_eq!(
        (
            phone.settings.picked_artists().len(),
            desktop.settings.picked_artists().len()
        ),
        (1, 1)
    );
    assert_settled(&phone, &desktop);

    phone.sync_send(DESKTOP, true).unwrap();
    everything(&desktop_2);
    sync_with(&phone, &desktop_2, PHONE, || {
        desktop_2.backups("test").restore(&empty, 5).unwrap();
    });
    sync(&phone, &desktop_2).unwrap();
    assert_eq!(phone.settings.picked_artists().len(), 1);
    assert_settled(&phone, &desktop_2);
}

/// What was deleted since the backup comes back on both, and what is newer on the phone stays and arrives here.
#[test]
fn an_older_backup_brings_back_deletions_and_keeps_newer_items() {
    let (phone, desktop) = synced_pair(everything);
    let old = desktop.backups("test").build(1).unwrap();

    phone.playlist("Gym", &[C]);
    phone.note(C, "new", 900);
    phone.note(A, "edited", 950);
    phone.settings.set_name("Ana");
    phone.db.delete_playlist(phone.named("Road  trip ").unwrap()).unwrap();
    phone.radio_favourites.change(|l| l.clear());
    phone.trims.edit().remove(A).commit().unwrap();
    sync(&phone, &desktop).unwrap();
    assert_settled(&phone, &desktop);
    // and one that never reached this computer
    phone.note(B, "not synced yet", 960);

    desktop.backups("test").restore(&old, 5).unwrap();
    assert_eq!(desktop.settings.name(), "Sam");
    sync(&phone, &desktop).unwrap();
    for d in [&phone, &desktop] {
        assert!(d.named("Road  trip ").is_some() && d.named("Gym").is_some());
        assert_eq!(d.db.note(A).unwrap().as_deref(), Some("edited"));
        assert_eq!(d.db.note(B).unwrap().as_deref(), Some("not synced yet"));
        assert_eq!(d.db.note(C).unwrap().as_deref(), Some("new"));
        assert_eq!(d.settings.name(), "Ana");
        assert!(d.radio_favourites.raw().unwrap().contains("Harbor FM"));
        assert_eq!(d.trims.get_string(A).as_deref(), Some("1000,2000"));
    }
    assert_settled(&phone, &desktop);
}

/// Listening cleared since the backup: the restored listens are here again, and the next sync adds them to the phone.
#[test]
fn an_older_backup_brings_back_cleared_listening() {
    let (phone, desktop) = synced_pair(everything);
    let old = desktop.backups("test").build(1).unwrap();
    phone.db.clear_listening().unwrap();
    sync(&phone, &desktop).unwrap();
    assert_eq!((desktop.count("listens"), phone.count("listens")), (0, 0));
    desktop.backups("test").restore(&old, 5).unwrap();
    assert_eq!(desktop.count("listens"), 1);
    sync(&phone, &desktop).unwrap();
    assert_eq!((desktop.count("listens"), phone.count("listens")), (1, 1));
    assert_settled(&phone, &desktop);
}

#[test]
fn leftovers_do_not_stamp_a_lost_file() {
    let (phone, mut desktop) = synced_pair(everything);
    phone.note(B, "x", 9);
    phone.prefs.edit().put_string("user_bio", Some("new")).commit().unwrap();
    let (p, sent) = plan(&phone, &desktop, PHONE, None);
    let r = reply(p);
    phone_applies(&phone, &desktop, &r, sent);
    let blocked = block(desktop.paths.settings());
    assert!(desktop.sync_done(PHONE, &r.sync_id, 6).is_err());
    std::fs::remove_dir(blocked).unwrap();
    desktop.store = None;
    std::fs::write(desktop.dir.path().join("settings.json"), "{broken").unwrap();
    desktop.reopen();
    assert_eq!(desktop.count("sync_todo"), 0);
    let out = phone.sync_send(DESKTOP, false).unwrap();
    let again = desktop
        .sync_plan(PHONE, out.sync_id.as_deref(), out.changes, None, 5)
        .unwrap();
    assert_eq!(again, Plan::Restart);
    sync(&phone, &desktop).unwrap();
    assert_eq!(phone.settings.name(), "Sam");
    assert_settled(&phone, &desktop);
}

#[test]
fn stamp_is_not_in_the_backup() {
    let (_phone, desktop) = synced_pair(everything);
    let b = desktop.backups("test").build(1).unwrap();
    assert!(!b.encode().contains("sync_stamp"));
    // nor does a backup bring one in
    let mut crafted = b.clone();
    crafted
        .settings
        .insert("sync_stamp_a1a1".into(), PrefValue::Str("x".into()));
    crafted.trims.insert("sync_stamp_a1a1".into(), "x".into());
    let d = Device::new();
    d.backups("test").restore(&crafted, 5).unwrap();
    assert!(!d.prefs.contains("sync_stamp_a1a1") && !d.trims.contains("sync_stamp_a1a1"));
}

fn songs(from: usize, n: usize) -> Vec<String> {
    (from..from + n).map(|i| format!("song{i}")).collect()
}

/// A pair with one playlist of 120 songs.
fn big_pair() -> (Device, Device, PlaylistId, PlaylistId) {
    let ids = songs(0, 120);
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let (phone, desktop) = synced_pair(|d| _ = d.playlist("Big", &ids));
    let (p, d) = (phone.named("Big").unwrap(), desktop.named("Big").unwrap());
    (phone, desktop, p, d)
}

fn remove(d: &Device, p: PlaylistId, ids: Vec<String>) {
    for id in ids {
        d.db.remove_from_playlist(p, &id).unwrap();
    }
}

fn token(p: &Plan) -> (String, u32) {
    match p {
        Plan::AskPhone { token, loss } => (token.clone(), loss.songs),
        other => panic!("{other:?}"),
    }
}

fn asks_here(p: &Plan) -> u32 {
    match p {
        Plan::AskHere { loss } => loss.songs,
        other => panic!("{other:?}"),
    }
}

#[test]
fn answer_covers_only_what_was_asked() {
    let (phone, desktop, p, d) = big_pair();
    remove(&desktop, d, songs(0, 60));
    let (first, n) = token(&plan(&phone, &desktop, PHONE, None).0);
    assert_eq!(n, 60);
    assert_eq!(
        token(&plan(&phone, &desktop, PHONE, None).0).0,
        first,
        "the same question"
    );
    assert_ne!(
        token(&plan(&phone, &desktop, PHONE, Some(("guess".into(), true))).0).0,
        "guess"
    );
    // removed while the phone was still asking
    remove(&desktop, d, songs(60, 1));
    let (second, n) = token(&plan(&phone, &desktop, PHONE, Some((first.clone(), true))).0);
    assert!(second != first && n == 61);
    let (plan_2, _) = plan(&phone, &desktop, PHONE, Some((second, true)));
    assert!(matches!(plan_2, Plan::Apply(_)));
    // the phone never applied it, and the answer still counts
    sync(&phone, &desktop).unwrap();
    assert_eq!(phone.order(p).len(), 59);
    assert_settled(&phone, &desktop);
}

#[test]
fn an_answer_here_covers_what_the_open_question_showed() {
    let (phone, desktop, p, d) = big_pair();
    remove(&phone, p, songs(0, 60));
    desktop.sync_answer_here(PHONE, true);
    assert_eq!(asks_here(&plan(&phone, &desktop, PHONE, None).0), 60);
    remove(&phone, p, songs(60, 1));
    // the question on the screen still says 60
    assert_eq!(asks_here(&plan(&phone, &desktop, PHONE, None).0), 60);
    desktop.sync_answer_here(PHONE, true);
    assert_eq!(asks_here(&plan(&phone, &desktop, PHONE, None).0), 61);
    assert_eq!(desktop.order(d).len(), 120);
    desktop.sync_answer_here(PHONE, true);
    sync(&phone, &desktop).unwrap();
    assert_eq!(desktop.order(d).len(), 59);
    assert_settled(&phone, &desktop);
}

#[test]
fn a_no_is_not_undone_by_a_small_removal() {
    let (phone, desktop, p, d) = big_pair();
    remove(&desktop, d, songs(0, 51));
    let (t, _) = token(&plan(&phone, &desktop, PHONE, None).0);
    assert!(matches!(
        plan(&phone, &desktop, PHONE, Some((t, false))).0,
        Plan::Apply(_)
    ));
    for id in songs(0, 45) {
        desktop.db.add_to_playlist(d, &id, 1).unwrap();
    }
    remove(&desktop, d, songs(60, 1));
    // 6 are gone on the desktop and 1 more; too few to ask about, if 6 hadn't been refused
    assert_eq!(token(&plan(&phone, &desktop, PHONE, None).0).1, 7);
    assert_eq!(phone.order(p).len(), 120);
}

#[test]
fn both_sides_refuse() {
    let (phone, desktop, p, d) = big_pair();
    remove(&desktop, d, songs(0, 60));
    remove(&phone, p, songs(60, 55));
    let (t, _) = token(&plan(&phone, &desktop, PHONE, None).0);
    assert_eq!(asks_here(&plan(&phone, &desktop, PHONE, Some((t, false))).0), 55);
    desktop.sync_answer_here(PHONE, false);
    sync(&phone, &desktop).unwrap();
    assert_eq!((phone.order(p).len(), desktop.order(d).len()), (120, 120));
    assert_equal(&phone, &desktop, PHONE);
    // the answers ended with that sync
    remove(&desktop, d, songs(0, 60));
    token(&plan(&phone, &desktop, PHONE, None).0);
}

#[test]
fn two_phones_take_turns() {
    let (phone, desktop) = synced_pair(everything);
    let phone_2 = Device::new();
    phone_2.sync_add_peer(DESKTOP, "pc").unwrap();
    desktop.sync_add_peer(PHONE_2, "Pixel 2").unwrap();
    sync_with(&phone_2, &desktop, PHONE_2, || {}).unwrap();

    phone.db.count_play(A, 20).unwrap();
    phone.note(B, "one", 20);
    phone
        .db
        .rename_playlist(phone.named("Road  trip ").unwrap(), "One")
        .unwrap();
    phone_2.db.count_play(A, 21).unwrap();
    phone_2.db.count_play(A, 22).unwrap();
    phone_2.note(B, "two", 30);
    phone_2.playlist("Two", &[C]);
    sync_with(&phone, &desktop, PHONE, || {
        sync_with(&phone_2, &desktop, PHONE_2, || {}).unwrap();
    });
    assert_eq!(desktop.plays(A), 4);
    for _ in 0..2 {
        sync_with(&phone, &desktop, PHONE, || {});
        sync_with(&phone_2, &desktop, PHONE_2, || {});
    }
    assert_equal(&phone, &desktop, PHONE);
    assert_equal(&phone_2, &desktop, PHONE_2);
    for d in [&phone, &phone_2, &desktop] {
        assert_eq!((d.plays(A), d.db.note(B).unwrap().unwrap()), (4, "two".into()));
        assert!(d.named("One").is_some() && d.named("Two").is_some());
    }
}

#[test]
fn placeholder_never_overwrites_details() {
    let (phone, desktop) = synced_pair(|d| _ = d.playlist("P", &[A]));
    let p = phone.named("P").unwrap();
    // the phone knows C and D by their ids only, and has other names for A
    let mut other = song(A);
    other.title = "Other".into();
    phone.db.upsert_song(&other).unwrap();
    phone.note(A, "n", 5);
    for id in [B, C] {
        phone.db.add_to_playlist(p, id, 5).unwrap();
    }
    let mut long = song(B);
    long.title = "x".repeat(17 * 1024);
    phone.db.upsert_song(&long).unwrap();
    desktop.song(C);
    let r = sync(&phone, &desktop).unwrap();
    let title = |d: &Device, id: &str| d.db.song(id).unwrap().unwrap().title;
    assert_eq!(title(&desktop, A), song(A).title);
    assert_eq!(title(&desktop, C), song(C).title);
    let b = desktop.db.song(B).unwrap().unwrap();
    assert_eq!((b.title.as_str(), b.artist.as_str(), b.duration_sec), (B, "", 0));
    assert!(r.songs.iter().all(|s| s.id.0 != B));
    assert_eq!(desktop.db.playlist_songs(desktop.named("P").unwrap()).unwrap().len(), 3);
    assert_settled(&phone, &desktop);

    // a placeholder isn't sent, and real details replace it
    desktop.note(B, "n", 6);
    assert!(desktop.sync_changes(PHONE).unwrap().songs.is_empty());
    phone.song(B);
    phone.note(B, "newer", 7);
    sync(&phone, &desktop).unwrap();
    assert_eq!(title(&desktop, B), song(B).title);
}

#[test]
fn a_new_playlist_deleted_during_the_sync_stays_deleted() {
    let (phone, desktop) = new_pair();
    let p = desktop.playlist("P", &[A]);
    phone.playlist("P", &[B]);
    sync_with(&phone, &desktop, PHONE, || desktop.db.delete_playlist(p).unwrap());
    assert_eq!(desktop.count("playlists"), 0);
    sync(&phone, &desktop).unwrap();
    assert_eq!(phone.count("playlists"), 0);
    assert_settled(&phone, &desktop);
}

#[test]
fn a_local_listen_keeps_its_row() {
    let (phone, desktop) = synced_pair(everything);
    desktop.db.insert_listen(&listen(50, LOCAL, 40)).unwrap();
    phone.db.insert_listen(&listen(50, A, 90)).unwrap();
    sync(&phone, &desktop).unwrap();
    let row = desktop
        .db
        .plain_listens()
        .unwrap()
        .into_iter()
        .find(|l| l.started_at == 50);
    assert_eq!(row.unwrap().song_id.0, LOCAL);
}

#[test]
fn a_light_check_does_not_wake_the_watchers() {
    let (phone, desktop) = synced_pair(everything);
    let mut changes = desktop.db.changes();
    changes.mark_unchanged();
    assert!(sync(&phone, &desktop).is_none());
    assert!(!changes.has_changed().unwrap());
}

#[test]
fn what_cannot_be_stored_stays_on_the_other_side() {
    let (phone, desktop) = synced_pair(everything);
    let add_on = |base: &str| json!([{"key": "k", "base": base, "name": "N"}]).to_string();
    // plain http outside the home network, which this app refuses
    let refused = "http://a.example/x";
    // the phone's own lines can't hold a tab, so its message is changed on the way
    let with_tab = |c: &mut Changes| {
        let v = c.set.get_mut(&key("artist", "daft punk")).unwrap();
        v["url"] = json!("a\tb");
    };
    phone
        .prefs
        .edit()
        .put_string("add_ons", Some(&add_on(refused)))
        .commit()
        .unwrap();
    phone
        .prefs
        .edit()
        .put_string("picked_artists", Some("Daft Punk\tnew\t"))
        .commit()
        .unwrap();
    phone
        .prefs
        .edit()
        .put_string("user_bio", Some("phone"))
        .commit()
        .unwrap();
    desktop
        .prefs
        .edit()
        .put("user_bio", PrefValue::Int(1))
        .commit()
        .unwrap();
    let mut out = phone.sync_send(DESKTOP, false).unwrap();
    with_tab(&mut out.changes);
    let plan = desktop
        .sync_plan(PHONE, out.sync_id.as_deref(), out.changes.clone(), None, 5)
        .unwrap();
    let r = reply(plan);
    phone_applies(&phone, &desktop, &r, out);
    desktop.sync_done(PHONE, &r.sync_id, 6).unwrap();
    assert_eq!(desktop.sync_changes(PHONE).unwrap(), Changes::default());
    assert!(!desktop.settings.add_ons_raw().unwrap().contains(refused));
    assert_eq!(desktop.settings.picked_artists()[0].url, "https://m.example/d");
    assert_eq!(desktop.prefs.get("user_bio"), Some(PrefValue::Int(1)));
    assert!(phone.settings.add_ons_raw().unwrap().contains(refused));
    assert_eq!(
        (phone.settings.picked_artists()[0].url.as_str(), phone.settings.bio()),
        ("new", "phone".into())
    );
    // a later edit that fits arrives
    phone
        .prefs
        .edit()
        .put_string("picked_artists", Some("Daft Punk\tnewer\t"))
        .commit()
        .unwrap();
    sync(&phone, &desktop).unwrap();
    assert_eq!(desktop.settings.picked_artists()[0].url, "newer");
    assert!(phone.settings.add_ons_raw().unwrap().contains(refused));
}

#[test]
fn what_the_phone_cannot_store_keeps_its_old_row_in_the_copy() {
    // the two copies hold different logos, so `old` is adjusted
    let (phone, desktop) = differing_pair(true);
    let (style, add_on) = (key("artistName", "daft punk"), key("addOn", "http://a.example/x"));
    let before = phone.copy(DESKTOP);
    assert_ne!(before[&style], desktop.copy(PHONE)[&style]);
    set_style(&desktop, "comic");
    let refused = json!([{"key": "k", "base": add_on.1, "name": "N"}]).to_string();
    desktop
        .prefs
        .edit()
        .put_string("add_ons", Some(&refused))
        .commit()
        .unwrap();
    let (p, sent) = plan(&phone, &desktop, PHONE, None);
    let mut r = reply(p);
    // the desktop's own lines can't hold a tab
    let op = r.ops.iter_mut().find(|op| op.kind == "artistName").unwrap();
    op.new.as_mut().unwrap()["style"] = json!("a\tb");
    assert!(r.ops.iter().any(|op| key(&op.kind, &op.key) == add_on));
    phone_applies(&phone, &desktop, &r, sent);
    let after = phone.copy(DESKTOP);
    assert_eq!(after[&style], before[&style]);
    assert!(!after.contains_key(&add_on));
}

#[test]
fn an_artist_with_another_key_is_accepted_and_left_there() {
    let (phone, desktop) = synced_pair(everything);
    let mut out = phone.sync_send(DESKTOP, false).unwrap();
    let v = json!({"name": "ODD", "url": "", "thumbnailUrl": null});
    out.changes.set.insert(key("artist", "0dd"), v);
    let r = reply(
        desktop
            .sync_plan(PHONE, out.sync_id.as_deref(), out.changes, None, 5)
            .unwrap(),
    );
    desktop.sync_done(PHONE, &r.sync_id, 6).unwrap();
    assert_eq!(desktop.sync_changes(PHONE).unwrap(), Changes::default());
}

#[test]
fn one_side_refuses() {
    let (phone, desktop, p, d) = big_pair();
    remove(&desktop, d, songs(0, 60));
    remove(&phone, p, songs(60, 5));
    let (t, _) = token(&plan(&phone, &desktop, PHONE, None).0);
    assert!(matches!(
        plan(&phone, &desktop, PHONE, Some((t, false))).0,
        Plan::Apply(_)
    ));
    sync(&phone, &desktop).unwrap();
    // the phone keeps its 60, and its own 5 removals still travel
    assert_eq!((phone.order(p).len(), desktop.order(d).len()), (115, 115));
    assert_settled(&phone, &desktop);
}

#[test]
fn a_playlist_with_a_local_song_can_be_removed() {
    let (phone, desktop) = synced_pair(everything);
    let p = desktop.named("Road  trip ").unwrap();
    desktop.db.add_to_playlist(p, LOCAL, 5).unwrap();
    desktop.note(B, "x", 5);
    sync(&phone, &desktop).unwrap();
    phone.db.delete_playlist(phone.named("Road  trip ").unwrap()).unwrap();
    sync(&phone, &desktop).unwrap();
    assert_eq!(desktop.count("playlists"), 0);
    assert_settled(&phone, &desktop);
    // a playlist without a uid stays out of `keep`
    let q = desktop.playlist("Q", &[]);
    desktop.db.add_to_playlist(q, LOCAL, 5).unwrap();
    assert!(desktop.sync_changes(PHONE).unwrap().keep.is_empty());
}

#[test]
fn a_new_logo_arrives_where_the_old_file_is_missing() {
    let (phone, mut desktop) = synced_pair(everything);
    std::fs::remove_file(desktop.paths.artist_logos().join("d.png")).unwrap();
    desktop.reopen();
    phone.picture(phone.paths.artist_logos(), "2.png", PNG);
    let line = "daft punk\tposter\tcomic\t2.png\t1";
    phone
        .prefs
        .edit()
        .put_string("artist_names", Some(line))
        .commit()
        .unwrap();
    sync(&phone, &desktop).unwrap();
    let name = desktop.settings.artist_names()["daft punk"].logo_file.clone().unwrap();
    assert_eq!(std::fs::read(desktop.paths.artist_logos().join(name)).unwrap(), PNG);
}

#[test]
fn a_failed_write_is_finished_before_the_next_plan() {
    let (phone, desktop) = synced_pair(everything);
    phone
        .prefs
        .edit()
        .put_string("user_name", Some("Ann"))
        .commit()
        .unwrap();
    phone.trims.edit().put_string(A, Some("5,6")).commit().unwrap();
    let (p, sent) = plan(&phone, &desktop, PHONE, None);
    let r = reply(p);
    phone_applies(&phone, &desktop, &r, sent);
    let blocked = block(desktop.paths.trims());
    assert!(desktop.sync_done(PHONE, &r.sync_id, 6).is_err());
    std::fs::remove_dir(blocked).unwrap();
    assert!(sync(&phone, &desktop).is_none());
    assert_eq!(
        (phone.settings.name(), desktop.settings.name()),
        ("Ann".into(), "Ann".into())
    );
    assert_settled(&phone, &desktop);
}

#[test]
fn a_replaced_plan_leaves_no_files() {
    let (phone, desktop) = synced_pair(everything);
    phone.picture(phone.paths.playlist_covers(), "2.jpg", JPEG_2);
    phone
        .db
        .set_cover(phone.named("Road  trip ").unwrap(), Some("2.jpg"))
        .unwrap();
    let r = reply(plan(&phone, &desktop, PHONE, None).0);
    desktop.sync_keep_picture(&r.want[0], JPEG_2).unwrap();
    let stop = "CREATE TRIGGER stop BEFORE INSERT ON sync_todo BEGIN SELECT RAISE(ABORT, 'stop'); END";
    desktop.sql().execute_batch(stop).unwrap();
    assert!(desktop.sync_done(PHONE, &r.sync_id, 6).is_err());
    desktop.sql().execute_batch("DROP TRIGGER stop").unwrap();
    assert_eq!(names_in(desktop.paths.playlist_covers()), 2);
    sync(&phone, &desktop).unwrap();
    assert_settled(&phone, &desktop);
    assert_eq!(names_in(desktop.paths.playlist_covers()), 1);
}

// samples

fn items_of(v: &Value) -> Vec<(Key, Value)> {
    let list = v.as_array().unwrap().iter();
    list.map(|i| {
        (
            key(i["kind"].as_str().unwrap(), i["key"].as_str().unwrap()),
            i["value"].clone(),
        )
    })
    .collect()
}

/// Fills an empty device with items. In a sample, `order` also lists `local:` songs and `waiting` is the download list.
fn fill(d: &Device, peer: &str, items: &[(Key, Value)], pictures: &BTreeMap<String, Vec<u8>>) {
    let c = d.sql();
    let get = |kind: &str, k: &str| items.iter().find(|i| i.0 == key(kind, k)).map(|i| &i.1);
    let mut lines: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut lists: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    let text = |v: &Value| v.as_str().unwrap_or("").to_string();
    let file = |dir: PathBuf, v: &Value| {
        v.as_str().map(|h| {
            let name = format!("old-{h}");
            d.picture(dir, &name, &pictures[h]);
            name
        })
    };
    for ((kind, k), v) in items {
        let n = |f: &str| v[f].as_i64().unwrap();
        match kind.as_str() {
            "playlist" => {
                let p =
                    d.db.create_playlist(v["name"].as_str().unwrap(), n("createdAt"))
                        .unwrap();
                c.execute(
                    "UPDATE playlists SET nameStyle=?, nameShow=?, logoTint=?, cover=?, nameLogo=? WHERE id=?",
                    params![
                        v["nameStyle"].as_str(),
                        v["nameShow"].as_str(),
                        v["logoTint"].as_bool(),
                        file(d.paths.playlist_covers(), &v["cover"]),
                        file(d.paths.playlist_logos(), &v["nameLogo"]),
                        p.0
                    ],
                )
                .unwrap();
                c.execute("INSERT INTO sync_playlists VALUES (?,?,?)", params![peer, k, p.0])
                    .unwrap();
                for s in get("order", k).unwrap().as_array().unwrap() {
                    let s = s.as_str().unwrap();
                    let at = get("member", &format!("{k}/{s}")).map_or(1, |v| v["addedAt"].as_i64().unwrap());
                    d.db.add_to_playlist(p, s, at).unwrap();
                }
            }
            "member" | "order" => {}
            "saved" => {
                d.song(k);
                d.db.mark_saved(k, Path::new("/x"), None, n("savedAt")).unwrap();
            }
            "waiting" => d.restore.add(&[SongId(k.clone())]).unwrap(),
            "note" => d.note(k, v["text"].as_str().unwrap(), n("editedAt")),
            "play" => {
                _ = c
                    .execute(
                        "INSERT INTO plays VALUES (?,?,?)",
                        params![k, n("count"), n("lastPlayedAt")],
                    )
                    .unwrap()
            }
            "history" => {
                _ = c
                    .execute("INSERT INTO history VALUES (?,?)", params![k, n("playedAt")])
                    .unwrap()
            }
            "listen" => {
                _ = c
                    .execute(
                        "INSERT INTO listens (startedAt, songId, secondsHeard, skipped) VALUES (?,?,?,?)",
                        params![k, v["songId"].as_str(), n("secondsHeard"), v["skipped"].as_bool()],
                    )
                    .unwrap()
            }
            "cleared" => {
                _ = c
                    .execute(
                        "INSERT INTO sync_cleared VALUES (?,?)",
                        params![v["id"].as_str(), n("at")],
                    )
                    .unwrap()
            }
            "trim" => d.trims.edit().put_string(k, v.as_str()).commit().unwrap(),
            "profile" => d.prefs.edit().put_string(k, v.as_str()).commit().unwrap(),
            "lyricsShift" => d
                .prefs
                .edit()
                .put_int(&format!("lyrics_shift_{k}"), v.as_i64().unwrap() as i32)
                .commit()
                .unwrap(),
            "lyricsPick" => d
                .prefs
                .edit()
                .put_string(&format!("lyrics_pick_{k}"), v.as_str())
                .commit()
                .unwrap(),
            "notSuggested" => d.settings.set_not_suggested(k, true),
            "artist" => lines.entry("picked_artists").or_default().push(format!(
                "{}\t{}\t{}",
                text(&v["name"]),
                text(&v["url"]),
                text(&v["thumbnailUrl"])
            )),
            "artistName" => lines.entry("artist_names").or_default().push(format!(
                "{k}\t{}\t{}\t{}\t{}",
                text(&v["show"]),
                text(&v["style"]),
                file(d.paths.artist_logos(), &v["logoFile"]).unwrap_or_default(),
                v["tint"].as_bool().map_or("", |t| if t { "1" } else { "0" })
            )),
            "addOn" => {
                let mut o = v.clone();
                o["key"] = json!("k");
                lists.entry("add_ons").or_default().push(o);
            }
            "station" => lists.entry("radio_favourites").or_default().push(v.clone()),
            other => panic!("{other}"),
        }
    }
    for (k, l) in lines {
        d.prefs.edit().put_string(k, Some(&l.join("\n"))).commit().unwrap();
    }
    for (k, l) in lists {
        d.prefs
            .edit()
            .put_string(k, Some(&json!(l).to_string()))
            .commit()
            .unwrap();
    }
}

/// The items as a sample writes them.
fn sample_items(d: &Device, peer: &str) -> Items {
    let mut items = d.items(peer);
    let ids: Vec<(String, i64)> = d
        .sql()
        .prepare("SELECT uid, localId FROM sync_playlists WHERE peer = ?")
        .unwrap()
        .query_map([peer], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    for (uid, id) in ids {
        if let Some(order) = items.get_mut(&key("order", &uid)) {
            *order = json!(d.order(PlaylistId(id)));
        }
    }
    for id in d.restore.ids() {
        items.insert(key("waiting", &id.0), json!(true));
    }
    items
}

#[test]
fn apply_samples() {
    let mut names = Vec::new();
    for f in std::fs::read_dir("tests/fixtures/sync").unwrap() {
        let path = f.unwrap().path();
        let name = path.file_stem().unwrap().to_str().unwrap().to_string();
        if !name.starts_with("apply_") {
            continue;
        }
        let f: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let b64 = base64::engine::general_purpose::STANDARD;
        let pictures: BTreeMap<String, Vec<u8>> = f["pictures"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(h, b)| (h.clone(), b64.decode(b.as_str().unwrap()).unwrap()))
            .collect();
        let d = Device::new();
        d.sync_add_peer(PHONE, "x").unwrap();
        fill(&d, PHONE, &items_of(&f["now"]), &pictures);
        let set: Items = items_of(&f["sent"]).into_iter().collect();
        let locals = |v: &Value| {
            let list = v.as_array().unwrap().iter();
            list.filter(|s| s.as_str().unwrap().starts_with("local:")).count() as u32
        };
        let sent = Sent {
            cleared: set
                .get(&key("cleared", "listening"))
                .map(|v| v["id"].as_str().unwrap().into()),
            local: set
                .iter()
                .filter(|(k, _)| k.0 == "order")
                .map(|(k, v)| (k.1.clone(), locals(v)))
                .collect(),
        };
        let out = Outgoing {
            sync_id: None,
            changes: Changes {
                set,
                ..Changes::default()
            },
            sent,
        };
        let ops: Vec<Op> = serde_json::from_value(f["ops"].clone()).unwrap();
        assert!(ops.is_sorted_by_key(|o| (&o.kind, &o.key)), "{name}: ops come sorted");
        let r = Reply {
            sync_id: "s".into(),
            copy: Changes {
                set: ops
                    .iter()
                    .filter_map(|o| Some((key(&o.kind, &o.key), o.new.clone()?)))
                    .collect(),
                gone: ops
                    .iter()
                    .filter(|o| o.new.is_none())
                    .map(|o| key(&o.kind, &o.key))
                    .collect(),
                ..Changes::default()
            },
            ops,
            assign: BTreeMap::new(),
            songs: Vec::new(),
            want: Vec::new(),
        };
        for h in d.sync_receive(PHONE, r, out).unwrap() {
            // one that isn't in the sample is one nobody has
            if let Some(bytes) = pictures.get(&h) {
                d.sync_keep_picture(&h, bytes).unwrap();
            }
        }
        d.sync_done(PHONE, "s", 1).unwrap();
        let want: Items = items_of(&f["after"]).into_iter().collect();
        let got = sample_items(&d, PHONE);
        for k in want.keys().chain(got.keys()) {
            assert_eq!(got.get(k), want.get(k), "{name}: {k:?}");
        }
        if let Some(copy) = f.get("copy") {
            assert_eq!(d.copy(PHONE), items_of(copy).into_iter().collect(), "{name}");
        }
        names.push(name);
    }
    assert!(names.len() >= 24, "{names:?}");
}

// random libraries

const IDS: usize = 8;

fn act(d: &Device, rng: &mut StdRng, n: &mut i64, base: i64, clears: bool) -> u32 {
    *n += 1;
    let id = format!("s{}", rng.random_range(0..IDS));
    d.song(&id);
    let lists = d.db.all_playlists().unwrap();
    let list = (!lists.is_empty()).then(|| lists[rng.random_range(0..lists.len())].id);
    let text = format!("v{n}");
    let prefs = || d.prefs.edit();
    let lines = |k: &str, line: String| {
        let mut l: Vec<String> = d
            .prefs
            .get_string(k)
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect();
        let name = line.split('\t').next().unwrap().to_string();
        l.retain(|x| x.split('\t').next() != Some(&name));
        if *n % 4 != 0 {
            l.push(line);
        }
        prefs().put_string(k, Some(&l.join("\n"))).commit().unwrap();
    };
    match (rng.random_range(0..24), list) {
        (0..3, _) | (3..12, None) => _ = d.playlist(["P", "Q", "R"][rng.random_range(0..3)], &[&id]),
        (3, Some(p)) => d.db.delete_playlist(p).unwrap(),
        (4..7, Some(p)) => d.db.add_to_playlist(p, &id, *n).unwrap(),
        (7, Some(p)) => d.db.remove_from_playlist(p, &id).unwrap(),
        (8, Some(p)) => {
            let mut order = d.order(p);
            let by = usize::from(order.len() > 1);
            order.rotate_left(by);
            d.db.set_playlist_order(p, &order.into_iter().map(SongId).collect::<Vec<_>>())
                .unwrap();
        }
        (9, Some(p)) => d.db.rename_playlist(p, &text).unwrap(),
        (10, Some(p)) => {
            let jpeg = [JPEG, text.as_bytes()].concat();
            let name = d.covers.save(p, &jpeg, *n).unwrap();
            d.db.set_cover(p, Some(&name)).unwrap();
        }
        (11, Some(p)) => {
            let local = format!("local:/{n}");
            d.db.add_to_playlist(p, &local, *n).unwrap();
        }
        (12, _) => d.note(&id, &text, *n),
        (13, _) => d.db.delete_note(&id).unwrap(),
        (14, _) => d
            .trims
            .edit()
            .put_string(&id, (*n % 3 != 0).then_some(text.as_str()))
            .commit()
            .unwrap(),
        (15, _) => prefs().put_string("user_bio", Some(&text)).commit().unwrap(),
        (16, _) => lines("picked_artists", format!("Artist {id}\t{text}\t")),
        (17, _) => {
            let name = format!("{n}.png");
            d.picture(d.paths.artist_logos(), &name, &[PNG, text.as_bytes()].concat());
            lines("artist_names", format!("artist {id}\town\tneon\t{name}\t"));
        }
        (18, _) => d.settings.set_not_suggested(&id, *n % 3 != 0),
        (19, _) if clears => d.db.clear_listening().unwrap(),
        _ => {
            let at = base + *n;
            d.db.record_played(&song(&id), at).unwrap();
            d.db.count_play(&id, at).unwrap();
            d.db.insert_listen(&listen(at, &id, 40)).unwrap();
            return 1;
        }
    }
    0
}

/// What changed between two libraries, by field for a playlist.
fn edits(before: &Items, after: &Items) -> BTreeMap<(Key, String), Value> {
    let fields = |items: &Items| -> BTreeMap<(Key, String), Value> {
        items
            .iter()
            .filter(|(k, _)| {
                !matches!(
                    k.0.as_str(),
                    "play" | "listen" | "history" | "saved" | "order" | "cleared"
                )
            })
            .flat_map(|(k, v)| match v.as_object().filter(|_| k.0 == "playlist") {
                Some(o) => o.iter().map(|(f, v)| ((k.clone(), f.clone()), v.clone())).collect(),
                None => vec![((k.clone(), String::new()), v.clone())],
            })
            .collect()
    };
    let (before, after) = (fields(before), fields(after));
    let keys: BTreeSet<_> = before.keys().chain(after.keys()).collect();
    keys.into_iter()
        .filter(|k| before.get(*k) != after.get(*k))
        .map(|k| (k.clone(), after.get(k).cloned().unwrap_or(Value::Null)))
        .collect()
}

fn field(items: &Items, (k, f): &(Key, String)) -> Value {
    let v = items.get(k).cloned().unwrap_or(Value::Null);
    if f.is_empty() { v } else { v[f.as_str()].clone() }
}

/// What an edit belongs to, so that two sides that touched the same thing are not compared.
fn thing((k, _): &(Key, String)) -> String {
    match k.0.as_str() {
        "playlist" | "member" => k.1.split('/').next().unwrap().into(),
        kind => format!("{kind} {}", k.1),
    }
}

fn with_uids(items: Items, assign: &BTreeMap<String, String>) -> Items {
    let rename = |(kind, k): Key| {
        let head = k.split('/').next().unwrap().to_string();
        let k = assign.get(&head).map_or(k.clone(), |uid| k.replacen(&head, uid, 1));
        (kind, k)
    };
    items.into_iter().map(|(k, v)| (rename(k), v)).collect()
}

/// `sync_with`, checking that the answer alone gives the phone the desktop's copy.
fn sync_checked(phone: &Device, desktop: &Device, peer: &str, between: impl FnOnce()) -> Option<Reply> {
    let r = sync_with(phone, desktop, peer, between)?;
    let by_id = |k: &Key, v: &Value| if k.0 == "cleared" { v["id"].clone() } else { v.clone() };
    let copies = [phone.copy(DESKTOP), desktop.copy(peer)]
        .map(|c| c.iter().map(|(k, v)| (k.clone(), by_id(k, v))).collect::<Items>());
    for k in copies[0].keys().chain(copies[1].keys()) {
        assert_eq!(copies[0].get(k), copies[1].get(k), "{k:?}");
    }
    for op in &r.ops {
        let k = key(&op.kind, &op.key);
        if let Some(new) = &op.new {
            assert_eq!(copies[1].get(&k), Some(&by_id(&k, new)), "{k:?}");
        }
    }
    Some(r)
}

#[test]
fn random_round_trips() {
    const SEED: u64 = 20261224;
    let mut rng = StdRng::seed_from_u64(SEED);
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as i64;
    let (mut raced, mut survived) = (0, 0);
    for run in 0..40 {
        let clears = run % 2 == 0;
        // around a clear, some plays are from before it and some from after
        let mut base = || now + if rng.random_bool(0.5) { 3_600_000 } else { -3_600_000 };
        let bases = [base(), base(), base()];
        // shown when it fails; the clock is part of what decides
        println!("seed {SEED}, run {run}, now {now}, bases {bases:?}");
        let desktop = Device::new();
        let phones = [Device::new(), Device::new()];
        for (phone, peer) in phones.iter().zip([PHONE, PHONE_2]) {
            phone.sync_add_peer(DESKTOP, "pc").unwrap();
            desktop.sync_add_peer(peer, "x").unwrap();
            sync_checked(phone, &desktop, peer, || {}).unwrap();
        }
        let (mut n, mut plays) = (0, 0);
        for _ in 0..rng.random_range(1..4) {
            let turn = rng.random_range(0..2);
            let (phone, peer) = (&phones[turn], [PHONE, PHONE_2][turn]);
            let (other, other_peer) = (&phones[1 - turn], [PHONE_2, PHONE][turn]);
            for _ in 0..rng.random_range(0..8) {
                plays += act(phone, &mut rng, &mut n, bases[turn], clears);
                plays += act(&desktop, &mut rng, &mut n, bases[2], clears);
                plays += act(other, &mut rng, &mut n, bases[1 - turn], clears);
            }
            let start = [phone.items(DESKTOP), desktop.items(peer)];
            let mut end = [Items::new(), Items::new()];
            let done = sync_checked(phone, &desktop, peer, || {
                for _ in 0..rng.random_range(0..5) {
                    plays += act(phone, &mut rng, &mut n, bases[turn], clears);
                    plays += act(&desktop, &mut rng, &mut n, bases[2], clears);
                }
                if rng.random_bool(0.3) {
                    sync_checked(other, &desktop, other_peer, || {});
                }
                end = [phone.items(DESKTOP), desktop.items(peer)];
            });
            let Some(r) = done else { continue };
            // the desktop's own new uids aren't in the reply, so its new playlists are left out
            let phone_edits = edits(
                &with_uids(start[0].clone(), &r.assign),
                &with_uids(end[0].clone(), &r.assign),
            );
            let mut desktop_edits = edits(&start[1], &end[1]);
            desktop_edits.retain(|k, _| !k.0.1.starts_with("new:"));
            let checks = [(phone, DESKTOP, &phone_edits), (&desktop, peer, &desktop_edits)];
            for (d, peer, edits) in checks {
                let after = d.items(peer);
                for (k, v) in edits.iter().filter(|(k, _)| !k.0.1.starts_with("new:")) {
                    raced += 1;
                    assert_eq!(
                        &field(&after, k),
                        v,
                        "run {run}: an edit made during the sync is gone, {k:?}"
                    );
                }
            }
            sync_checked(phone, &desktop, peer, || {});
            let things = |e: &BTreeMap<(Key, String), Value>| e.keys().map(thing).collect::<BTreeSet<_>>();
            let touched = [things(&phone_edits), things(&desktop_edits)];
            for (side, edits) in [&phone_edits, &desktop_edits].into_iter().enumerate() {
                for (k, v) in edits.iter().filter(|(k, _)| !k.0.1.starts_with("new:")) {
                    if !touched[1 - side].contains(&thing(k)) {
                        survived += 1;
                        for (d, peer) in [(phone, DESKTOP), (&desktop, peer)] {
                            assert_eq!(&field(&d.items(peer), k), v, "run {run}: an edit didn't travel, {k:?}");
                        }
                    }
                }
            }
        }
        for round in 0.. {
            assert!(round < 5, "run {run} never settles");
            let a = sync_checked(&phones[0], &desktop, PHONE, || {});
            let b = sync_checked(&phones[1], &desktop, PHONE_2, || {});
            if a.is_none() && b.is_none() {
                break;
            }
        }
        assert_equal(&phones[0], &desktop, PHONE);
        assert_equal(&phones[1], &desktop, PHONE_2);
        for d in [&phones[0], &phones[1], &desktop] {
            assert_eq!(d.count("sync_todo"), 0);
            assert_eq!(staged(d), 0);
            if !clears {
                let total: i64 = d
                    .sql()
                    .query_row("SELECT COALESCE(SUM(count), 0) FROM plays", [], |r| r.get(0))
                    .unwrap();
                assert_eq!(
                    (total, d.count("listens")),
                    (i64::from(plays), i64::from(plays)),
                    "run {run}"
                );
            }
        }
    }
    assert!(raced > 100 && survived > 50, "{raced} {survived}");
}
