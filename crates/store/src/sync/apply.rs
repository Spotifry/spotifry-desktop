//! Runs a sync and applies its result: pictures first, then one transaction that also records what belongs outside the
//! database, then those settings, then the record goes. A crash at any point is finished or repeated later.

use super::check::checked;
use super::items::line_entries;
use super::merge::{Key, id, is_playlist_kind, marker, members, number, reordered, songs};
use super::{Changes, Items, Library, Loss, Merged, Op, STAMP, Side, details_in, loss, merge, songs_in, without_nulls};
use crate::db::history::trim_history_in;
use crate::db::playlists::{add_to_playlist_in, all_playlist_songs_in, set_playlist_order_in};
use crate::{
    MAX_COVER_BYTES, PrefValue, Result, Store, StoreError, is_jpeg, is_path_safe_id, is_plain_file_name, is_png,
};
use model::{PlaylistId, Song, SongId, add_on_base};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub sync_id: String,
    pub ops: Vec<Op>,
    pub copy: Changes,
    pub assign: BTreeMap<String, String>,
    pub songs: Vec<Song>,
    pub want: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Plan {
    Same,
    Restart,
    Apply(Box<Reply>),
    AskPhone { token: String, loss: Loss },
    AskHere { loss: Loss },
}

/// What a device had when it read its changes and that `ops` don't tell.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Sent {
    pub cleared: Option<String>,
    /// Playlist uid, or `new:<local id>`, to its number of `local:` songs.
    pub local: BTreeMap<String, u32>,
}

/// The phone's side of a request, for tests.
#[derive(Debug, Clone, PartialEq)]
pub struct Outgoing {
    pub sync_id: Option<String>,
    pub changes: Changes,
    pub sent: Sent,
}

/// A planned sync this device has not applied yet.
#[derive(Serialize, Deserialize)]
struct Pending {
    id: String,
    ops: Vec<Op>,
    /// Its `songs` are the details the other device sent.
    copy: Changes,
    assign: BTreeMap<String, String>,
    sent: Sent,
}

/// What is still to be written outside the database.
#[derive(Default, Serialize, Deserialize)]
struct Todo {
    ops: Vec<Op>,
    /// Artist name key to the file of its new logo.
    logos: BTreeMap<String, String>,
    waiting: Vec<SongId>,
    /// Old and new picture files; the ones nothing uses are deleted.
    files: Vec<(Place, String)>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
enum Place {
    Cover,
    NameLogo,
    ArtistLogo,
}

impl Place {
    fn field(self) -> &'static str {
        match self {
            Place::Cover => "cover",
            Place::NameLogo => "nameLogo",
            Place::ArtistLogo => "logoFile",
        }
    }
}

/// A picture that `ops` bring, and the new file it gets.
struct Picture {
    /// Its op's index in `ops`.
    op: usize,
    hash: String,
    place: Place,
    key: String,
    name: String,
}

impl Pending {
    fn pictures(&self) -> Vec<Picture> {
        let mut out = Vec::new();
        for (n, op) in self.ops.iter().enumerate() {
            let places: &[Place] = match op.kind.as_str() {
                "playlist" => &[Place::Cover, Place::NameLogo],
                "artistName" => &[Place::ArtistLogo],
                _ => &[],
            };
            for place in places {
                let hash = |v: &Option<Value>| v.as_ref().and_then(|v| v[place.field()].as_str()).map(String::from);
                if let Some(new) = hash(&op.new).filter(|new| Some(new) != hash(&op.old).as_ref()) {
                    // the same name after a crash, so a second try leaves no extra file
                    let end = if *place == Place::Cover { "jpg" } else { "png" };
                    out.push(Picture {
                        op: n,
                        hash: new,
                        place: *place,
                        key: op.key.clone(),
                        name: format!("sync-{}-{n}.{end}", self.id),
                    });
                }
            }
        }
        out
    }

    /// Leaves `picture` out: its field keeps the value it has here, in the library and in the copy.
    fn leave_out(&mut self, picture: &Picture) {
        let (op, field) = (&mut self.ops[picture.op], picture.place.field());
        let ours = op.old.as_ref().map_or(Value::Null, |v| v[field].clone());
        if let Some(new) = &mut op.new {
            new[field] = ours.clone();
            // not in `set` when the copy has the new value already
            let copy = self
                .copy
                .set
                .entry(id(&op.kind, &op.key))
                .or_insert_with(|| new.clone());
            copy[field] = ours;
        }
    }
}

fn is_picture(place: Place, bytes: &[u8]) -> bool {
    match place {
        Place::Cover => is_jpeg(bytes),
        Place::NameLogo | Place::ArtistLogo => is_png(bytes),
    }
}

/// A question about removals, kept with its answer until the sync it is about is done.
#[derive(Default)]
pub(crate) struct Question {
    token: String,
    asked: BTreeSet<Key>,
    loss: Loss,
    answer: Option<bool>,
}

/// By device: the question to the phone and the one to this device. Its lock also makes syncs take turns.
pub(crate) type Questions = Arc<Mutex<BTreeMap<String, [Option<Question>; 2]>>>;

enum Decision {
    Remove,
    Keep,
    Ask,
}

/// `ops` are the ones for the side that may be asked.
fn decide(question: &mut Option<Question>, side: Side, ops: &[Op]) -> Decision {
    // plays go away through a clear, which has its own rule
    let removals: BTreeSet<Key> = ops
        .iter()
        .filter(|op| op.new.is_none() && op.kind != "play")
        .map(|op| id(&op.kind, &op.key))
        .collect();
    let loss = loss(ops);
    let covered = question.as_ref().is_some_and(|q| removals.is_subset(&q.asked));
    let answer = question.as_ref().and_then(|q| q.answer);
    match answer {
        Some(true) if covered => return Decision::Remove,
        Some(false) if covered => return Decision::Keep,
        _ => {}
    }
    // after a no, even a few removals more are asked about: the refused ones may be among them
    if !loss.needs_asking() && answer != Some(false) {
        *question = None;
        return Decision::Remove;
    }
    // the answer here comes without a token, so the open question must stay the one on the screen
    let open = question.is_some() && answer.is_none() && (covered || side == Side::Desktop);
    if !open {
        *question = Some(Question {
            token: random_id(),
            asked: removals,
            loss,
            answer: None,
        });
    }
    Decision::Ask
}

fn random_id() -> String {
    format!("{:032x}", rand::random::<u128>())
}

fn to_json(v: &impl Serialize) -> rusqlite::Result<String> {
    serde_json::to_string(v).map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.into()))
}

fn same(a: Option<&Value>, b: Option<&Value>) -> bool {
    a.map(without_nulls) == b.map(without_nulls)
}

/// On disk under its name only when it is whole.
fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let part = path.with_extension("part");
    let mut f = std::fs::File::create(&part)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&part, path)?;
    sync_dir(dir)
}

/// Makes renames in `dir` last through a power cut; Windows has no such call for folders.
fn sync_dir(dir: &Path) -> Result<()> {
    if cfg!(unix) {
        std::fs::File::open(dir)?.sync_all()?;
    }
    Ok(())
}

struct Peer {
    sync_id: Option<String>,
    stamp: Option<String>,
    pending: Option<Pending>,
}

impl Store {
    fn questions(&self) -> MutexGuard<'_, BTreeMap<String, [Option<Question>; 2]>> {
        self.questions.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn sync_peer(&self, peer: &str) -> Result<Peer> {
        let sql = "SELECT syncId, stamp, pending FROM sync_peers WHERE peer = ?";
        let row: Option<(_, _, Option<String>)> = self.db.read(|c| {
            c.query_row(sql, [peer], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .optional()
        })?;
        let (sync_id, stamp, pending) = row.ok_or(StoreError::Sync("this device is not paired"))?;
        Ok(Peer {
            sync_id,
            stamp,
            // one that can't be read was never applied here, so the other device's next id is unknown and it restarts
            pending: pending.and_then(|p| serde_json::from_str(&p).ok()),
        })
    }

    /// The copy to compare with, unless a file it covers was lost since.
    fn finished_sync(&self, peer: &str, row: &Peer) -> Option<String> {
        let key = format!("{STAMP}{peer}");
        let stamped = |f: &crate::PrefsFile| row.stamp.is_some() && f.get_string(&key) == row.stamp;
        row.sync_id
            .clone()
            .filter(|_| stamped(&self.prefs) && stamped(&self.trims))
    }

    /// Forgets the last sync with `peer`. The stamps come before anything is read, so a file that is lost or restored
    /// at any time from here on lacks its stamp.
    fn start_over(&self, peer: &str) -> Result<()> {
        let (key, stamp) = (format!("{STAMP}{peer}"), random_id());
        for f in [&self.prefs, &self.trims] {
            f.edit().put_string(&key, Some(&stamp)).commit()?;
        }
        self.db.write_quietly(|tx| {
            for t in ["sync_copy", "sync_playlists", "sync_local"] {
                tx.execute(&format!("DELETE FROM {t} WHERE peer = ?"), [peer])?;
            }
            tx.execute(
                "UPDATE sync_peers SET syncId = NULL, pending = NULL, stamp = ? WHERE peer = ?",
                params![stamp, peer],
            )
            .map(|_| ())
        })
    }

    pub fn sync_add_peer(&self, peer: &str, name: &str) -> Result<()> {
        self.db.write_quietly(|tx| {
            tx.execute(
                "INSERT INTO sync_peers (peer, name) VALUES (?1, ?2) ON CONFLICT (peer) DO UPDATE SET name = ?2",
                [peer, name],
            )
            .map(|_| ())
        })
    }

    /// Removes everything stored about `peer`. The library stays as it is.
    pub fn sync_forget_peer(&self, peer: &str) -> Result<()> {
        let mut questions = self.questions();
        questions.remove(peer);
        if let Ok(Peer { pending: Some(p), .. }) = self.sync_peer(peer) {
            self.drop_pictures(&p);
        }
        self.db.write_quietly(|tx| {
            for t in ["sync_peers", "sync_copy", "sync_playlists", "sync_local"] {
                tx.execute(&format!("DELETE FROM {t} WHERE peer = ?"), [peer])?;
            }
            Ok(())
        })?;
        for f in [&self.prefs, &self.trims] {
            f.edit().remove(&format!("{STAMP}{peer}")).commit()?;
        }
        self.clean_staged()
    }

    /// Works out one sync. `phone` is what the phone sent with `sync_id`; `answer` is its token and whether to remove.
    pub fn sync_plan(
        &self,
        peer: &str,
        sync_id: Option<&str>,
        phone: Changes,
        answer: Option<(String, bool)>,
        now: i64,
    ) -> Result<Plan> {
        let phone = checked(phone)?;
        let mut all_questions = self.questions();
        self.finish_leftovers()?;
        let mut row = self.sync_peer(peer)?;
        if let Some(p) = row.pending.take_if(|p| Some(p.id.as_str()) == sync_id) {
            self.finish_sync(peer, p, now)?;
            all_questions.remove(peer);
            row = self.sync_peer(peer)?;
        }
        let first = sync_id.is_none();
        if !first && self.finished_sync(peer, &row).as_deref() != sync_id {
            return Ok(Plan::Restart);
        }
        // the phone never applied it
        if let Some(p) = &row.pending {
            self.drop_pictures(p);
        }
        if first {
            all_questions.remove(peer);
            self.start_over(peer)?;
        }
        let questions = all_questions.entry(peer.to_string()).or_default();
        if let (Some((token, remove)), Some(q)) = (answer, &mut questions[0])
            && token == q.token
        {
            q.answer = Some(remove);
        }

        self.cache_pictures()?;
        let mut pending = None;
        let mut plan = self.db.write_quietly(|tx| {
            tx.execute("UPDATE sync_peers SET pending = NULL WHERE peer = ?", [peer])?;
            let (desktop, library) = self.changes_in(tx, peer)?;
            let copy = super::sync_copy_in(tx, peer)?;
            let merged = |ignore: &[Side]| merge(&copy, &phone, &desktop, first, ignore, &mut random_id);
            let mut m = merged(&[]);
            let mut ignore = Vec::new();
            let sides = [
                (Side::Phone, &m.phone, Side::Desktop),
                (Side::Desktop, &m.desktop, Side::Phone),
            ];
            for ((side, ops, other), question) in sides.into_iter().zip(questions.iter_mut()) {
                match (decide(question, side, ops), &question) {
                    (Decision::Keep, _) => ignore.push(other),
                    (Decision::Ask, Some(q)) if side == Side::Phone => {
                        return Ok(Plan::AskPhone {
                            token: q.token.clone(),
                            loss: loss(ops),
                        });
                    }
                    (Decision::Ask, Some(q)) => return Ok(Plan::AskHere { loss: q.loss }),
                    _ => {}
                }
            }
            if !ignore.is_empty() {
                m = merged(&ignore);
            }
            if !first && is_nothing(&m) {
                tx.execute("UPDATE sync_peers SET lastAt = ? WHERE peer = ?", params![now, peer])?;
                return Ok(Plan::Same);
            }
            let ids = m
                .phone
                .iter()
                .filter_map(|op| Some(songs_in(&op.kind, &op.key, op.new.as_ref()?)))
                .flatten()
                .map(|s| SongId(s.to_string()))
                .collect();
            let reply = Reply {
                sync_id: random_id(),
                ops: m.phone,
                copy: m.copy.clone(),
                assign: m.assign_phone,
                songs: details_in(tx, ids)?,
                want: Vec::new(),
            };
            let p = pending.insert(Pending {
                id: reply.sync_id.clone(),
                ops: m.desktop,
                copy: Changes {
                    songs: phone.songs.clone(),
                    ..m.copy
                },
                assign: m.assign_desktop,
                sent: sent(&library),
            });
            store_pending(tx, peer, p)?;
            Ok(Plan::Apply(Box::new(reply)))
        })?;
        match (&mut plan, &pending) {
            (Plan::Apply(reply), Some(p)) => reply.want = self.stage_known(p)?,
            (Plan::Same, _) => _ = all_questions.remove(peer),
            _ => {}
        }
        self.clean_staged()?;
        Ok(plan)
    }

    /// The answer to the last `AskHere`; the next `sync_plan` uses it.
    pub fn sync_answer_here(&self, peer: &str, remove: bool) {
        if let Some([_, Some(q)]) = self.questions().get_mut(peer) {
            q.answer.get_or_insert(remove);
        }
    }

    /// The other device has applied `sync_id` and sent every picture it has: applies this side. Safe to call again.
    pub fn sync_done(&self, peer: &str, sync_id: &str, now: i64) -> Result<()> {
        let mut questions = self.questions();
        self.finish_leftovers()?;
        let row = self.sync_peer(peer)?;
        match row.pending {
            Some(p) if p.id == sync_id => {
                self.finish_sync(peer, p, now)?;
                questions.remove(peer);
                Ok(())
            }
            _ if row.sync_id.as_deref() == Some(sync_id) => Ok(()),
            _ => Err(StoreError::Sync("this sync was replaced by a newer one")),
        }
    }

    /// Writes what a crash left unwritten.
    pub fn sync_finish_leftovers(&self) -> Result<()> {
        let _turn = self.questions();
        self.finish_leftovers()?;
        self.clean_staged()
    }

    /// The bytes of a picture in the library.
    pub fn sync_picture(&self, hash: &str) -> Option<Vec<u8>> {
        self.cache_pictures()
            .inspect_err(|e| log::warn!("sync could not list the pictures: {e}"))
            .ok()?;
        self.library_picture(hash)
    }

    /// Keeps a picture that a planned sync waits for, and refuses any other.
    pub fn sync_keep_picture(&self, hash: &str, bytes: &[u8]) -> Result<()> {
        let _turn = self.questions();
        let mut wanted = self.all_pending()?.into_iter().flat_map(|p| p.pictures());
        let fits = |p: Picture| p.hash == hash && is_picture(p.place, bytes);
        if bytes.len() > MAX_COVER_BYTES || !wanted.any(fits) || format!("{:x}", Sha256::digest(bytes)) != hash {
            return Err(StoreError::Sync(
                "this picture was not asked for, or is not what was asked for",
            ));
        }
        write_file(&self.staged(hash), bytes)
    }

    /// Plays the phone in tests: what it would send. `first` drops what it knew, as after `restart`.
    #[doc(hidden)]
    pub fn sync_send(&self, peer: &str, first: bool) -> Result<Outgoing> {
        let _turn = self.questions();
        self.finish_leftovers()?;
        let sync_id = self.finished_sync(peer, &self.sync_peer(peer)?).filter(|_| !first);
        if sync_id.is_none() {
            self.start_over(peer)?;
        }
        self.cache_pictures()?;
        let (changes, library) = self.db.snapshot(|c| self.changes_in(c, peer))?;
        Ok(Outgoing {
            sync_id,
            changes,
            sent: sent(&library),
        })
    }

    /// Plays the phone in tests: stores the desktop's reply for `sync_done`, and returns the pictures to get first.
    #[doc(hidden)]
    pub fn sync_receive(&self, peer: &str, r: Reply, sent: Sent) -> Result<Vec<String>> {
        let _turn = self.questions();
        let p = Pending {
            id: r.sync_id,
            ops: r.ops,
            copy: Changes {
                songs: r.songs,
                ..r.copy
            },
            assign: r.assign,
            sent,
        };
        self.cache_pictures()?;
        self.db.write_quietly(|tx| store_pending(tx, peer, &p))?;
        self.stage_known(&p)
    }

    // pictures

    fn place(&self, place: Place) -> PathBuf {
        match place {
            Place::Cover => self.paths.playlist_covers(),
            Place::NameLogo => self.paths.playlist_logos(),
            Place::ArtistLogo => self.paths.artist_logos(),
        }
    }

    fn staging(&self) -> PathBuf {
        self.paths.root.join("sync_pictures")
    }

    fn staged(&self, hash: &str) -> PathBuf {
        self.staging().join(hash)
    }

    fn library_picture(&self, hash: &str) -> Option<Vec<u8>> {
        let known = self.pictures.lock().unwrap_or_else(|e| e.into_inner()).clone();
        known
            .into_iter()
            .filter(|(_, (_, _, h))| h.as_deref() == Some(hash))
            .find_map(|(path, _)| {
                std::fs::read(path)
                    .ok()
                    .filter(|b| format!("{:x}", Sha256::digest(b)) == hash)
            })
    }

    fn all_pending(&self) -> Result<Vec<Pending>> {
        let rows: Vec<String> = self.db.read(|c| {
            c.prepare("SELECT pending FROM sync_peers WHERE pending IS NOT NULL")?
                .query_map([], |r| r.get(0))?
                .collect()
        })?;
        Ok(rows.iter().filter_map(|p| serde_json::from_str(p).ok()).collect())
    }

    /// Copies the pictures this device already has, as the user can delete the originals before the sync is done.
    /// Returns the ones that are missing.
    fn stage_known(&self, p: &Pending) -> Result<Vec<String>> {
        let mut missing = BTreeSet::new();
        for picture in p.pictures() {
            if self.staged_picture(&picture).is_some() {
                continue;
            }
            match self.library_picture(&picture.hash) {
                Some(bytes) if is_picture(picture.place, &bytes) => write_file(&self.staged(&picture.hash), &bytes)?,
                _ => _ = missing.insert(picture.hash),
            }
        }
        Ok(missing.into_iter().collect())
    }

    /// A staged file that is damaged counts as missing.
    fn staged_picture(&self, p: &Picture) -> Option<Vec<u8>> {
        std::fs::read(self.staged(&p.hash))
            .ok()
            .filter(|b| is_picture(p.place, b) && format!("{:x}", Sha256::digest(b)) == p.hash)
    }

    /// Deletes the files a sync that was never applied may have made before a crash.
    fn drop_pictures(&self, p: &Pending) {
        for picture in p.pictures() {
            let _ = std::fs::remove_file(self.place(picture.place).join(picture.name));
        }
    }

    /// Deletes staged pictures that no planned sync needs.
    fn clean_staged(&self) -> Result<()> {
        let Ok(dir) = std::fs::read_dir(self.staging()) else {
            return Ok(());
        };
        let pending = self.all_pending()?;
        let needed: BTreeSet<String> = pending.iter().flat_map(Pending::pictures).map(|p| p.hash).collect();
        for f in dir.flatten() {
            if !f.file_name().to_str().is_some_and(|n| needed.contains(n)) {
                let _ = std::fs::remove_file(f.path());
            }
        }
        Ok(())
    }

    // applying

    fn finish_sync(&self, peer: &str, mut p: Pending, now: i64) -> Result<()> {
        self.cache_pictures()?;
        let mut pictures = Vec::new();
        for picture in p.pictures() {
            let file = self.place(picture.place).join(&picture.name);
            if let Some(bytes) = self.staged_picture(&picture) {
                write_file(&file, &bytes)?;
                pictures.push(picture);
            } else {
                // the other device sends all it has before this, so one that never came is one nobody has
                p.leave_out(&picture);
                let _ = std::fs::remove_file(file);
            }
        }
        self.db.write(|tx| {
            let (todo, skipped) = self.apply_in(tx, peer, &p, &pictures)?;
            store_copy(tx, peer, &p, &skipped)?;
            tx.execute(
                "UPDATE sync_peers SET syncId = ?, pending = NULL, lastAt = ? WHERE peer = ?",
                params![p.id, now, peer],
            )?;
            tx.execute("INSERT INTO sync_todo (body) VALUES (?)", [to_json(&todo)?])
                .map(|_| ())
        })?;
        self.finish_leftovers()?;
        self.clean_staged()
    }

    /// The database part. Returns what belongs outside it, and the ops this device can't store.
    fn apply_in(
        &self,
        tx: &Connection,
        peer: &str,
        p: &Pending,
        pictures: &[Picture],
    ) -> rusqlite::Result<(Todo, Vec<Op>)> {
        for (local, uid) in &p.assign {
            // a playlist the user deleted since gets no uid, so its ops are skipped
            tx.execute(
                "INSERT OR REPLACE INTO sync_playlists (peer, uid, localId) SELECT ?1, ?2, id FROM playlists WHERE id = ?3",
                params![peer, uid, local.strip_prefix("new:").and_then(|n| n.parse::<i64>().ok())],
            )?;
        }
        let library = self.library_in(tx, peer)?;
        let now = &library.items;
        for s in &p.copy.songs {
            add_details(tx, s)?;
        }

        let mut todo = Todo {
            files: pictures.iter().map(|p| (p.place, p.name.clone())).collect(),
            ..Todo::default()
        };
        if sent(&library).cleared == p.sent.cleared {
            apply_listening(tx, &p.ops, now)?;
        }
        apply_playlists(tx, peer, p, &library, pictures, &mut todo)?;

        let (prefs, trims) = (self.prefs.all(), self.trims.all());
        let artist_names = line_entries::<5>(prefs.get("artist_names")).0;
        let mut skipped = Vec::new();
        for op in &p.ops {
            let k = id(&op.kind, &op.key);
            match (op.kind.as_str(), &op.new) {
                ("play" | "history" | "listen" | "cleared" | "playlist" | "member" | "order", _) => {}
                ("saved", _) => {
                    if !now.contains_key(&k) {
                        add_placeholder(tx, &op.key)?;
                        todo.waiting.push(SongId(op.key.clone()));
                    }
                }
                ("note", _) if !same(now.get(&k), op.old.as_ref()) => {}
                ("note", Some(v)) => {
                    tx.execute(
                        "INSERT OR REPLACE INTO song_notes (songId, text, editedAt) VALUES (?,?,?)",
                        params![op.key, v["text"].as_str(), number(v, "editedAt")],
                    )?;
                }
                ("note", None) => _ = tx.execute("DELETE FROM song_notes WHERE songId = ?", [&op.key])?,
                (kind, _) if !can_store(if kind == "trim" { &trims } else { &prefs }, op) => skipped.push(op.clone()),
                (kind, _) => {
                    if kind == "artistName" {
                        let old = artist_names.iter().find(|l| l[0] == op.key).map(|l| l[3].clone());
                        todo.files.extend(old.map(|f| (Place::ArtistLogo, f)));
                        let new = pictures
                            .iter()
                            .find(|p| p.place == Place::ArtistLogo && p.key == op.key);
                        todo.logos.extend(new.map(|p| (op.key.clone(), p.name.clone())));
                    }
                    todo.ops.push(op.clone());
                }
            }
        }
        Ok((todo, skipped))
    }

    /// Writes each record outside the database and deletes it. The caller holds the turn.
    fn finish_leftovers(&self) -> Result<()> {
        let rows: Vec<(i64, String)> = self.db.read(|c| {
            c.prepare("SELECT id, body FROM sync_todo ORDER BY id")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect()
        })?;
        for (row, body) in rows {
            let todo: Todo =
                serde_json::from_str(&body).map_err(|_| StoreError::Sync("the last sync's record can't be read"))?;
            let (trims, settings): (Vec<&Op>, Vec<&Op>) = todo.ops.iter().partition(|op| op.kind == "trim");
            if !trims.is_empty() {
                self.trims.update(|map| {
                    for op in trims {
                        let now = map.get(&op.key).map(|v| match v {
                            PrefValue::Str(s) => json!(s),
                            _ => Value::Null,
                        });
                        if same(now.as_ref(), op.old.as_ref()) {
                            put_text(map, &op.key, op.new.as_ref());
                        }
                    }
                })?;
            }
            if !settings.is_empty() {
                self.prefs
                    .update(|map| self.write_settings(map, &settings, &todo.logos))?;
            }
            if !todo.waiting.is_empty() {
                self.restore.add(&todo.waiting)?;
            }
            sync_dir(&self.paths.root)?;
            for (place, name) in &todo.files {
                if is_plain_file_name(name) && !self.is_used(*place, name)? {
                    let _ = std::fs::remove_file(self.place(*place).join(name));
                }
            }
            self.db
                .write_quietly(|tx| tx.execute("DELETE FROM sync_todo WHERE id = ?", [row]).map(|_| ()))?;
        }
        Ok(())
    }

    fn is_used(&self, place: Place, name: &str) -> Result<bool> {
        let column = match place {
            Place::Cover => "cover",
            Place::NameLogo => "nameLogo",
            Place::ArtistLogo => {
                // a list that is lost may come back from its `.broken` file, and needs its logos then
                let stored = self.prefs.get("artist_names");
                return Ok(match &stored {
                    Some(PrefValue::Str(s)) => s.lines().any(|l| l.split('\t').nth(3) == Some(name)),
                    _ => true,
                });
            }
        };
        let sql = format!("SELECT EXISTS (SELECT 1 FROM playlists WHERE {column} = ?)");
        self.db.read(|c| c.query_row(&sql, [name], |r| r.get(0)))
    }

    /// Runs inside the settings file's lock, so it compares with the values it replaces.
    fn write_settings(&self, map: &mut BTreeMap<String, PrefValue>, ops: &[&Op], logos: &BTreeMap<String, String>) {
        let old: BTreeMap<Key, &Value> = ops
            .iter()
            .filter_map(|op| Some((id(&op.kind, &op.key), op.old.as_ref()?)))
            .collect();
        // a logo file that is missing counts as the one it had when the sync was planned
        let before = |kind: &str, key: &str, field: &str| old.get(&id(kind, key)).map(|v| &v[field]);
        let mut now = Items::new();
        self.setting_items(map, &mut now, &before);
        for op in ops {
            let k = id(&op.kind, &op.key);
            if same(now.get(&k), op.old.as_ref()) {
                write_setting(map, op, logos.get(&op.key));
            }
        }
    }
}

fn is_nothing(m: &Merged) -> bool {
    m.phone.is_empty() && m.desktop.is_empty() && m.copy == Changes::default()
}

fn sent(library: &Library) -> Sent {
    let cleared = library.items.get(&marker()).and_then(|v| v["id"].as_str());
    Sent {
        cleared: cleared.map(String::from),
        local: library.local_counts.clone(),
    }
}

fn store_pending(tx: &Connection, peer: &str, p: &Pending) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE sync_peers SET pending = ? WHERE peer = ?",
        params![to_json(p)?, peer],
    )
    .map(|_| ())
}

/// The copy is stored in full, also when ops were skipped: the next comparison then finds what was kept.
/// Only an op this device can't store leaves its item as it is here, which reports neither a removal nor an edit.
fn store_copy(tx: &Connection, peer: &str, p: &Pending, skipped: &[Op]) -> rusqlite::Result<()> {
    let mut remove = tx.prepare("DELETE FROM sync_copy WHERE peer = ? AND kind = ? AND key = ?")?;
    for (kind, key) in &p.copy.gone {
        remove.execute([peer, kind, key])?;
    }
    let mut write = tx.prepare("INSERT OR REPLACE INTO sync_copy (peer, kind, key, value) VALUES (?,?,?,?)")?;
    for ((kind, key), v) in &p.copy.set {
        write.execute([peer, kind, key, &v.to_string()])?;
    }
    for op in skipped {
        match &op.old {
            Some(v) => write.execute([peer, &op.kind, &op.key, &v.to_string()])?,
            None => remove.execute([peer, &op.kind, &op.key])?,
        };
    }
    // the counts that were sent, so a `local:` song added since still keeps its playlist
    tx.execute("DELETE FROM sync_local WHERE peer = ?", [peer])?;
    for (uid, n) in &p.sent.local {
        let uid = p.assign.get(uid).unwrap_or(uid);
        tx.execute(
            "INSERT OR REPLACE INTO sync_local (peer, uid, count) VALUES (?,?,?)",
            params![peer, uid, n],
        )?;
    }
    Ok(())
}

/// Details from the other device fill only a row that is missing or a placeholder.
fn add_details(tx: &Connection, s: &Song) -> rusqlite::Result<()> {
    add_placeholder(tx, &s.id.0)?;
    tx.execute(
        "UPDATE songs SET title=?2, artist=?3, durationSec=?4, thumbnailUrl=?5 \
         WHERE id=?1 AND title=id AND artist='' AND durationSec=0 AND thumbnailUrl IS NULL",
        params![s.id.0, s.title, s.artist, s.duration_sec, s.thumbnail_url],
    )
    .map(|_| ())
}

/// A row to hang a playlist song or a download on until its details arrive.
fn add_placeholder(tx: &Connection, song: &str) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO songs (id, title, artist, durationSec) VALUES (?1, ?1, '', 0)",
        [song],
    )
    .map(|_| ())
}

fn apply_listening(tx: &Connection, ops: &[Op], now: &Items) -> rusqlite::Result<()> {
    let clear = ops
        .iter()
        .find(|op| op.kind == "cleared")
        .and_then(|op| op.new.as_ref());
    // a first sync hands over the marker with `at` 0, and removes nothing
    let cut = clear.map(|v| number(v, "at")).filter(|at| *at > 0);
    if let Some(v) = clear {
        if let Some(at) = cut {
            tx.execute("DELETE FROM history WHERE playedAt <= ?", [at])?;
            tx.execute("DELETE FROM listens WHERE startedAt <= ?", [at])?;
        }
        tx.execute("DELETE FROM sync_cleared", [])?;
        tx.execute(
            "INSERT INTO sync_cleared (id, at) VALUES (?,?)",
            params![v["id"].as_str(), number(v, "at")],
        )?;
    }
    // a row the clear removed counts as not there
    let left = |op: &Op, time: fn(&str, &Value) -> i64| {
        now.get(&id(&op.kind, &op.key))
            .filter(|v| cut.is_none_or(|at| time(&op.key, v) > at))
    };
    for op in ops {
        match (op.kind.as_str(), &op.new) {
            ("play", new) => {
                let row = now.get(&id("play", &op.key));
                let count = |v: Option<&Value>| v.map_or(0, |v| number(v, "count"));
                let (had, has) = (count(op.old.as_ref()), count(row));
                let total = (has + count(new.as_ref()) - had).clamp(0, i64::from(i32::MAX));
                if total == 0 {
                    tx.execute("DELETE FROM plays WHERE songId = ?", [&op.key])?;
                    continue;
                }
                let last = |v: Option<&Value>| v.and_then(|v| v["lastPlayedAt"].as_i64());
                let added = last(row).filter(|_| has > had);
                let last = added.or(last(new.as_ref())).or(last(row)).unwrap_or(0);
                tx.execute(
                    "INSERT OR REPLACE INTO plays (songId, count, lastPlayedAt) VALUES (?,?,?)",
                    params![op.key, total, last],
                )?;
            }
            ("history", Some(new)) => {
                let played = |v: &Value| number(v, "playedAt");
                if left(op, |_, v| number(v, "playedAt")).is_none_or(|v| played(new) > played(v)) {
                    tx.execute(
                        "INSERT OR REPLACE INTO history (songId, playedAt) VALUES (?,?)",
                        params![op.key, played(new)],
                    )?;
                }
            }
            ("listen", Some(new)) => {
                let row = left(op, |key, _| key.parse().unwrap_or(0));
                let heard = |v: &Value| number(v, "secondsHeard");
                let write = row.is_none_or(|v| {
                    heard(new) > heard(v) || (heard(new) == heard(v) && same(Some(v), op.old.as_ref()))
                });
                if write {
                    // never over a `local:` song's row, which the other device doesn't know about
                    tx.execute(
                        "INSERT INTO listens (startedAt, songId, secondsHeard, skipped) VALUES (?1,?2,?3,?4) \
                         ON CONFLICT (startedAt) DO UPDATE SET songId=?2, secondsHeard=?3, skipped=?4 \
                         WHERE songId NOT LIKE 'local:%'",
                        params![
                            op.key.parse::<i64>().unwrap_or(0),
                            new["songId"].as_str(),
                            heard(new),
                            new["skipped"].as_bool()
                        ],
                    )?;
                }
            }
            _ => {}
        }
    }
    trim_history_in(tx)
}

#[derive(Default)]
struct PlaylistOps<'a> {
    playlist: Option<&'a Op>,
    members: Vec<&'a Op>,
    order: Option<&'a Op>,
}

const FIELDS: [&str; 7] = [
    "name",
    "createdAt",
    "nameStyle",
    "nameShow",
    "logoTint",
    "cover",
    "nameLogo",
];

fn apply_playlists(
    tx: &Connection,
    peer: &str,
    p: &Pending,
    library: &Library,
    pictures: &[Picture],
    todo: &mut Todo,
) -> rusqlite::Result<()> {
    let now = &library.items;
    let local_ids: BTreeMap<String, i64> = tx
        .prepare("SELECT s.uid, p.id FROM sync_playlists s JOIN playlists p ON p.id = s.localId WHERE s.peer = ?")?
        .query_map([peer], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    // every song by playlist, with the ones that never leave this device
    let mut rows: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    for r in all_playlist_songs_in(tx)? {
        rows.entry(r.playlist_id.0).or_default().push(r.song_id.0);
    }
    let sent_local: BTreeMap<&String, u32> = p
        .sent
        .local
        .iter()
        .map(|(uid, n)| (p.assign.get(uid).unwrap_or(uid), *n))
        .collect();
    let mut by_uid: BTreeMap<&str, PlaylistOps> = BTreeMap::new();
    for op in p.ops.iter().filter(|op| is_playlist_kind(&op.kind)) {
        let ops = by_uid.entry(op.key.split('/').next().unwrap_or_default()).or_default();
        match op.kind.as_str() {
            "playlist" => ops.playlist = Some(op),
            "member" => ops.members.push(op),
            _ => ops.order = Some(op),
        }
    }

    for (uid, ops) in by_uid {
        let nothing = Value::Null;
        let (old, new) = ops.playlist.map_or((&nothing, &nothing), |op| {
            (op.old.as_ref().unwrap_or(&nothing), op.new.as_ref().unwrap_or(&nothing))
        });
        let removed = ops.playlist.is_some_and(|op| op.new.is_none());
        let created = ops.playlist.is_some_and(|op| op.old.is_none() && op.new.is_some());
        let row = match local_ids.get(uid) {
            Some(row) => *row,
            None if created => {
                tx.execute("INSERT INTO playlists (name, createdAt) VALUES ('', 0)", [])?;
                let row = tx.last_insert_rowid();
                tx.execute(
                    "INSERT OR REPLACE INTO sync_playlists (peer, uid, localId) VALUES (?,?,?)",
                    params![peer, uid, row],
                )?;
                row
            }
            None => continue,
        };
        let exists = local_ids.contains_key(uid);
        let value = now.get(&id("playlist", uid)).unwrap_or(&nothing);
        let files = |todo: &mut Todo| {
            tx.query_row("SELECT cover, nameLogo FROM playlists WHERE id = ?", [row], |r| {
                let names: [Option<String>; 2] = [r.get(0)?, r.get(1)?];
                let places = [Place::Cover, Place::NameLogo].into_iter().zip(names);
                todo.files.extend(places.filter_map(|(place, n)| Some((place, n?))));
                Ok(())
            })
        };

        if removed {
            let key = uid.to_string();
            let same_local = library.local_counts.get(uid).unwrap_or(&0) == sent_local.get(&key).unwrap_or(&0);
            if same_local && is_as_sent(now, uid, &ops) {
                files(todo)?;
                tx.execute("DELETE FROM playlists WHERE id = ?", [row])?;
                tx.execute("DELETE FROM sync_playlists WHERE peer = ? AND uid = ?", [peer, uid])?;
            }
            continue;
        }
        if ops.playlist.is_some() {
            files(todo)?;
        }
        for f in FIELDS.iter().filter(|_| ops.playlist.is_some()) {
            if exists && (value[*f] != old[*f] || value[*f] == new[*f]) {
                continue;
            }
            let place = match *f {
                "cover" => Some(Place::Cover),
                "nameLogo" => Some(Place::NameLogo),
                _ => None,
            };
            let sql = format!("UPDATE playlists SET {f} = ? WHERE id = ?");
            if let Some(place) = place {
                let file = pictures.iter().find(|p| p.place == place && p.key == uid);
                tx.execute(&sql, params![file.map(|p| &p.name), row])?;
            } else {
                match &new[*f] {
                    Value::Bool(b) => tx.execute(&sql, params![b, row])?,
                    Value::Number(n) => tx.execute(&sql, params![n.as_i64(), row])?,
                    v => tx.execute(&sql, params![v.as_str(), row])?,
                };
            }
        }

        let before = rows.get(&row).map_or(&[][..], Vec::as_slice);
        for op in ops.members {
            let Some((_, song)) = op.key.split_once('/') else {
                continue;
            };
            if !same(now.get(&id("member", &op.key)), op.old.as_ref()) {
                continue;
            }
            match &op.new {
                Some(v) => {
                    let at = number(v, "addedAt");
                    add_placeholder(tx, song)?;
                    add_to_playlist_in(tx, PlaylistId(row), song, at)?;
                    tx.execute(
                        "UPDATE playlist_songs SET addedAt = ? WHERE playlistId = ? AND songId = ?",
                        params![at, row, song],
                    )?;
                }
                None => {
                    tx.execute(
                        "DELETE FROM playlist_songs WHERE playlistId = ? AND songId = ?",
                        params![row, song],
                    )?;
                }
            }
        }
        if let Some(Op {
            old, new: Some(new), ..
        }) = ops.order
            && !reordered(old.as_ref(), now.get(&id("order", uid)))
        {
            let after: Vec<String> = tx
                .prepare("SELECT songId FROM playlist_songs WHERE playlistId = ? ORDER BY position")?
                .query_map([row], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            set_playlist_order_in(tx, PlaylistId(row), &placed(before, &after, &songs(Some(new))))?;
        }
    }
    Ok(())
}

/// Whether a playlist that is to be removed is still what it was when this device's changes were read.
fn is_as_sent(now: &Items, uid: &str, ops: &PlaylistOps) -> bool {
    let old = |op: Option<&Op>| op.and_then(|op| op.old.clone());
    let order = id("order", uid);
    let had: BTreeMap<&str, Option<&Value>> = ops
        .members
        .iter()
        .map(|op| (op.key.as_str(), op.old.as_ref()))
        .collect();
    let has: BTreeMap<&str, Option<&Value>> = members(now, uid).map(|k| (k.1.as_str(), now.get(k))).collect();
    same(now.get(&id("playlist", uid)), old(ops.playlist).as_ref())
        && songs(now.get(&order)) == songs(old(ops.order).as_ref())
        && has == had
}

/// The songs of `after` in the order `new`, then the ones it doesn't name. A song that never leaves this device keeps
/// its position number from `before`.
fn placed(before: &[String], after: &[String], new: &[&str]) -> Vec<SongId> {
    let stays_here = |s: &str| !is_path_safe_id(s);
    let mut left: Vec<&str> = after.iter().map(String::as_str).filter(|s| !stays_here(s)).collect();
    let mut order = Vec::new();
    for s in new {
        if let Some(i) = left.iter().position(|l| l == s) {
            order.push(left.remove(i));
        }
    }
    order.extend(left);
    for (i, s) in before.iter().enumerate().filter(|(_, s)| stays_here(s)) {
        order.insert(i.min(order.len()), s);
    }
    order.into_iter().map(|s| SongId(s.to_string())).collect()
}

// settings

/// A value of another type is one this app can't read, so it stays.
fn put_text(map: &mut BTreeMap<String, PrefValue>, key: &str, new: Option<&Value>) {
    match new.and_then(Value::as_str) {
        Some(s) => _ = map.insert(key.into(), PrefValue::Str(s.into())),
        None => _ = map.remove(key),
    }
}

/// Changes one item. The caller has checked that it still has its old value.
fn write_setting(map: &mut BTreeMap<String, PrefValue>, op: &Op, logo: Option<&String>) {
    let (key, new) = (op.key.as_str(), op.new.as_ref());
    match op.kind.as_str() {
        "profile" if is_text(map, key) => put_text(map, key, new),
        "lyricsPick" if is_text(map, &format!("lyrics_pick_{key}")) => {
            put_text(map, &format!("lyrics_pick_{key}"), new);
        }
        "lyricsShift" => {
            let name = format!("lyrics_shift_{key}");
            match (map.get(&name), new.and_then(Value::as_i64)) {
                (None | Some(PrefValue::Int(_)), Some(ms)) => _ = map.insert(name, PrefValue::Int(ms as i32)),
                (Some(PrefValue::Int(_)), None) => _ = map.remove(&name),
                _ => {}
            }
        }
        "notSuggested" => {
            let stored = map
                .entry("not_suggested".into())
                .or_insert_with(|| PrefValue::Set(Vec::new()));
            if let PrefValue::Set(songs) = stored {
                songs.retain(|s| s != key);
                songs.extend(new.map(|_| key.to_string()));
            }
        }
        "artist" => write_line(
            map,
            "picked_artists",
            |f| f[0].trim().to_lowercase() == key,
            |_| {
                let text = |field: &str| new.map(|v| v[field].as_str().unwrap_or_default());
                Some([text("name")?, text("url")?, text("thumbnailUrl")?].join("\t"))
            },
        ),
        "artistName" => write_line(
            map,
            "artist_names",
            |f| f[0] == key,
            |stored| {
                let new = new?;
                let hash = |v: Option<&Value>| v.and_then(|v| v["logoFile"].as_str()).map(String::from);
                let file = match hash(Some(new)) {
                    None => "",
                    Some(h) if Some(&h) == hash(op.old.as_ref()).as_ref() => stored.map_or("", |f| f[3]),
                    Some(_) => logo.map_or("", String::as_str),
                };
                let text = |field: &str| new[field].as_str().unwrap_or_default();
                let tint = new["tint"].as_bool().map_or("", |t| if t { "1" } else { "0" });
                Some([key, text("show"), text("style"), file, tint].join("\t"))
            },
        ),
        "addOn" => write_entry(map, "add_ons", "base", key, |list, at| match (at, new) {
            (Some(i), Some(v)) => list[i]["name"] = v["name"].clone(),
            (None, Some(v)) => list.push(json!({
                // short and safe, as the app drops an add-on whose key isn't
                "key": format!("s{:.12x}", Sha256::digest(key)),
                "base": key, "name": v["name"], "version": "", "on": false, "wifiOnly": false,
            })),
            (_, None) => list.retain(|o| o["base"] != key),
        }),
        "station" => write_entry(map, "radio_favourites", "stationuuid", key, |list, at| {
            match (at, new) {
                (Some(i), Some(v)) => list[i] = v.clone(),
                (None, Some(v)) => list.insert(0, v.clone()),
                (_, None) => list.retain(|o| o["stationuuid"] != key),
            }
        }),
        _ => {}
    }
}

/// Whether an op that passed the checks has a place here: the setting can be read, and the text fits how it is stored.
fn can_store(map: &BTreeMap<String, PrefValue>, op: &Op) -> bool {
    let key = op.key.as_str();
    let one_field = |s: &str| !s.contains(['\t', '\n', '\r']);
    let fields_fit = |v: &Value| {
        let mut fields = v.as_object().into_iter().flat_map(|o| o.values());
        fields.all(|v| v.as_str().is_none_or(one_field))
    };
    let new = op.new.as_ref();
    match op.kind.as_str() {
        "trim" | "profile" => is_text(map, key),
        "lyricsPick" => is_text(map, &format!("lyrics_pick_{key}")),
        "lyricsShift" => matches!(map.get(&format!("lyrics_shift_{key}")), None | Some(PrefValue::Int(_))),
        "notSuggested" => matches!(map.get("not_suggested"), None | Some(PrefValue::Set(_))),
        "artist" => {
            // lowercasing can differ between the platforms, and here the name alone gives the key
            let fits = |v: &Value| fields_fit(v) && v["name"].as_str().is_some_and(|n| n.trim().to_lowercase() == key);
            is_text(map, "picked_artists") && new.is_none_or(fits)
        }
        "artistName" => is_text(map, "artist_names") && one_field(key) && new.is_none_or(fields_fit),
        "addOn" => stored_list(map, "add_ons").is_some() && (new.is_none() || add_on_base(key).is_some()),
        "station" => stored_list(map, "radio_favourites").is_some(),
        _ => true,
    }
}

fn stored_list(map: &BTreeMap<String, PrefValue>, setting: &str) -> Option<Vec<Value>> {
    match map.get(setting) {
        None => Some(Vec::new()),
        Some(PrefValue::Str(s)) if s.trim().is_empty() => Some(Vec::new()),
        Some(PrefValue::Str(s)) => serde_json::from_str(s).ok(),
        Some(_) => None,
    }
}

fn is_text(map: &BTreeMap<String, PrefValue>, key: &str) -> bool {
    matches!(map.get(key), None | Some(PrefValue::Str(_)))
}

/// Rewrites, adds or removes one line and leaves the others exactly as they are.
fn write_line(
    map: &mut BTreeMap<String, PrefValue>,
    setting: &str,
    is_it: impl Fn(&[&str]) -> bool,
    line: impl Fn(Option<&[&str]>) -> Option<String>,
) {
    let stored = match map.get(setting) {
        None => String::new(),
        Some(PrefValue::Str(s)) => s.clone(),
        Some(_) => return,
    };
    let mut lines: Vec<String> = stored.lines().map(String::from).collect();
    let fields = |l: &str| l.split('\t').map(String::from).collect::<Vec<_>>();
    // the first of two lines with one key counts
    let at = lines.iter().position(|l| is_it(&refs(&fields(l))));
    let new = match at {
        Some(i) => line(Some(&refs(&fields(&lines[i])))),
        None => line(None),
    };
    match (at, new) {
        (Some(i), Some(l)) => lines[i] = l,
        (None, Some(l)) => lines.push(l),
        (_, None) => lines.retain(|l| !is_it(&refs(&fields(l)))),
    }
    map.insert(setting.into(), PrefValue::Str(lines.join("\n")));
}

fn refs(fields: &[String]) -> Vec<&str> {
    fields.iter().map(String::as_str).collect()
}

/// Changes a stored JSON list, given where the entry with this `key` is.
fn write_entry(
    map: &mut BTreeMap<String, PrefValue>,
    setting: &str,
    field: &str,
    key: &str,
    change: impl FnOnce(&mut Vec<Value>, Option<usize>),
) {
    let Some(mut list) = stored_list(map, setting) else {
        return;
    };
    let at = list.iter().position(|o: &Value| o[field] == key);
    change(&mut list, at);
    map.insert(setting.into(), PrefValue::Str(json!(list).to_string()));
}
