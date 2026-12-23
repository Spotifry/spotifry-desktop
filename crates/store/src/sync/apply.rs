//! Runs a sync and applies its result: pictures first, then one transaction that also records what belongs outside the
//! database, then those settings, then the record goes. A crash at any point is finished or repeated later.

use super::check::checked;
use super::database::{store_copy, store_local};
use super::merge::{Key, id, marker};
use super::{Changes, Library, Loss, Merged, Op, STAMP, Side, details_in, equal, loss, merge, songs_in};
use crate::{BADGES_SEEN_ALL, MAX_COVER_BYTES, Result, Store, StoreError, is_jpeg, is_png};
use model::{Song, SongId};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

const NOT_PAIRED: &str = "this device is not paired";
const REPLACED: &str = "this sync was replaced by a newer one";

#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub sync_id: String,
    pub ops: Vec<Op>,
    /// Its `set` leaves out the rows that `ops` hold.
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
pub(super) struct Pending {
    pub(super) id: String,
    pub(super) ops: Vec<Op>,
    /// Its `songs` are the details the other device sent.
    pub(super) copy: Changes,
    pub(super) assign: BTreeMap<String, String>,
    pub(super) sent: Sent,
}

/// What is still to be written outside the database.
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Todo {
    pub(super) ops: Vec<Op>,
    /// Artist name key to the file of its new logo.
    pub(super) logos: BTreeMap<String, String>,
    pub(super) waiting: Vec<SongId>,
    /// Old and new picture files; the ones nothing uses are deleted.
    pub(super) files: Vec<(Place, String)>,
    /// The other device's name, kept with an add-on that is new here.
    #[serde(default)]
    pub(super) from: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(super) enum Place {
    Cover,
    NameLogo,
    ArtistLogo,
}

impl Place {
    fn of(kind: &str) -> &'static [Place] {
        match kind {
            "playlist" => &[Place::Cover, Place::NameLogo],
            "artistName" => &[Place::ArtistLogo],
            _ => &[],
        }
    }

    fn field(self) -> &'static str {
        match self {
            Place::Cover => "cover",
            Place::NameLogo => "nameLogo",
            Place::ArtistLogo => "logoFile",
        }
    }
}

/// A picture that `ops` bring, and the new file it gets.
pub(super) struct Picture {
    /// Its op's index in `ops`.
    pub(super) op: usize,
    pub(super) hash: String,
    pub(super) place: Place,
    pub(super) key: String,
    pub(super) name: String,
}

impl Pending {
    fn pictures(&self) -> Vec<Picture> {
        let mut out = Vec::new();
        for (n, op) in self.ops.iter().enumerate() {
            for place in Place::of(&op.kind) {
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

pub(super) fn random_id() -> String {
    format!("{:032x}", rand::random::<u128>())
}

pub(super) fn to_json(v: &impl Serialize) -> rusqlite::Result<String> {
    serde_json::to_string(v).map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.into()))
}

pub(super) fn same(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => equal(a, b),
        _ => a == b,
    }
}

/// On disk under its name only when it is whole.
pub(super) fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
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
pub(super) fn sync_dir(dir: &Path) -> Result<()> {
    if cfg!(unix) {
        std::fs::File::open(dir)?.sync_all()?;
    }
    Ok(())
}

pub(super) struct Peer {
    pub(super) sync_id: Option<String>,
    pub(super) stamp: Option<String>,
    pub(super) pending: Option<Pending>,
}

impl Store {
    pub(super) fn questions(&self) -> MutexGuard<'_, BTreeMap<String, [Option<Question>; 2]>> {
        self.questions.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn sync_peer(&self, peer: &str) -> Result<Peer> {
        let sql = "SELECT syncId, stamp, pending FROM sync_peers WHERE peer = ?";
        let row: Option<(_, _, Option<String>)> = self.db.read(|c| {
            c.query_row(sql, [peer], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .optional()
        })?;
        let (sync_id, stamp, pending) = row.ok_or(StoreError::Sync(NOT_PAIRED))?;
        Ok(Peer {
            sync_id,
            stamp,
            // one that can't be read was never applied here, so the other device's next id is unknown and it restarts
            pending: pending.and_then(|p| serde_json::from_str(&p).ok()),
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
        self.sync_plan_with(peer, sync_id, phone, answer, now, || {})
    }

    /// `meanwhile` runs during the merge, for tests.
    #[doc(hidden)]
    pub fn sync_plan_with(
        &self,
        peer: &str,
        sync_id: Option<&str>,
        phone: Changes,
        answer: Option<(String, bool)>,
        now: i64,
        meanwhile: impl FnOnce(),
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
        let (base, desktop, library, copy) = self.db.write_quietly(|tx| {
            tx.execute("UPDATE sync_peers SET pending = NULL WHERE peer = ?", [peer])?;
            let (desktop, library, copy) = self.changes_in(tx, peer)?;
            Ok((base_in(tx, peer)?, desktop, library, copy))
        })?;
        // merged with the database free for the app: what it writes from here on is like an edit after the plan
        meanwhile();
        let merged = |ignore: &[Side]| merge(&copy, &phone, &desktop, first, ignore, &mut random_id);
        let mut m = merged(&[]);
        let mut ignore = Vec::new();
        let mut asks = None;
        let sides = [
            (Side::Phone, &m.phone, Side::Desktop),
            (Side::Desktop, &m.desktop, Side::Phone),
        ];
        for ((side, ops, other), question) in sides.into_iter().zip(questions.iter_mut()) {
            match (decide(question, side, ops), &question) {
                (Decision::Keep, _) => ignore.push(other),
                (Decision::Ask, Some(q)) => {
                    asks = Some(match side {
                        Side::Phone => Plan::AskPhone {
                            token: q.token.clone(),
                            loss: loss(ops),
                        },
                        Side::Desktop => Plan::AskHere { loss: q.loss },
                    });
                    break;
                }
                _ => {}
            }
        }
        if asks.is_none() && !ignore.is_empty() {
            m = merged(&ignore);
        }

        let mut pending = None;
        let mut songs = BTreeSet::new();
        let mut plan = match asks {
            Some(asks) => asks,
            None if !first && is_nothing(&m) => Plan::Same,
            None => {
                songs = m
                    .phone
                    .iter()
                    .filter_map(|op| Some(songs_in(&op.kind, &op.key, op.new.as_ref()?)))
                    .flatten()
                    .map(|s| SongId(s.to_string()))
                    .collect();
                let reply = Reply {
                    sync_id: random_id(),
                    copy: without_sent(&m.copy, &m.phone),
                    ops: m.phone,
                    assign: m.assign_phone,
                    songs: Vec::new(),
                    want: Vec::new(),
                };
                pending = Some(Pending {
                    id: reply.sync_id.clone(),
                    ops: m.desktop,
                    copy: Changes {
                        songs: phone.songs,
                        ..m.copy
                    },
                    assign: m.assign_desktop,
                    sent: sent(&library),
                });
                Plan::Apply(Box::new(reply))
            }
        };
        let json = pending.as_ref().map(to_json).transpose()?;
        let refused = self.db.write_quietly(|tx| {
            let refused = refused_in(tx, peer, sync_id, base.as_ref())?;
            match (&mut plan, &json) {
                _ if refused.is_some() => {}
                (Plan::Same, _) => {
                    tx.execute("UPDATE sync_peers SET lastAt = ? WHERE peer = ?", params![now, peer])?;
                    store_local(tx, peer, &library.local_counts, &BTreeMap::new())?;
                }
                (Plan::Apply(reply), Some(json)) => {
                    reply.songs = details_in(tx, songs)?;
                    store_pending(tx, peer, json)?;
                }
                _ => {}
            }
            Ok(refused)
        })?;
        if let Some(refused) = refused {
            return refused;
        }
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
            _ => Err(StoreError::Sync(REPLACED)),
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
        let (changes, library, _) = self.db.snapshot(|c| self.changes_in(c, peer))?;
        Ok(Outgoing {
            sync_id,
            changes,
            sent: sent(&library),
        })
    }

    /// Plays the phone in tests: stores the desktop's reply for `sync_done`, and returns the pictures to get first.
    #[doc(hidden)]
    pub fn sync_receive(&self, peer: &str, mut r: Reply, out: Outgoing) -> Result<Vec<String>> {
        let _turn = self.questions();
        let mut had = self.db.read(|c| super::sync_copy_in(c, peer))?;
        had.extend(out.changes.set);
        for op in &mut r.ops {
            let k = id(&op.kind, &op.key);
            // after a picture nobody has, the desktop's copy, and so `old`, can hold another one than this device had
            if let (Some(old), Some(had)) = (&mut op.old, had.get(&k)) {
                for field in Place::of(&op.kind).iter().map(|p| p.field()) {
                    old[field] = had[field].clone();
                }
            }
            if let Some(new) = op.new.as_ref().filter(|_| !r.copy.gone.contains(&k)) {
                r.copy.set.entry(k).or_insert_with(|| new.clone());
            }
        }
        let p = Pending {
            id: r.sync_id,
            ops: r.ops,
            copy: Changes {
                songs: r.songs,
                ..r.copy
            },
            assign: r.assign,
            sent: out.sent,
        };
        self.cache_pictures()?;
        let json = to_json(&p)?;
        self.db.write_quietly(|tx| store_pending(tx, peer, &json))?;
        self.stage_known(&p)
    }

    // pictures

    pub(super) fn place(&self, place: Place) -> PathBuf {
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

    pub(super) fn all_pending(&self) -> Result<Vec<Pending>> {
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
    pub(super) fn drop_pictures(&self, p: &Pending) {
        for picture in p.pictures() {
            let _ = std::fs::remove_file(self.place(picture.place).join(picture.name));
        }
    }

    /// Deletes staged pictures that no planned sync needs.
    pub(super) fn clean_staged(&self) -> Result<()> {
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
        if self.sync_peer(peer)?.sync_id.is_none() {
            // before the listens arrive: badges earned on the other device aren't news here
            self.prefs
                .edit()
                .put_string("badges_seen", Some(BADGES_SEEN_ALL))
                .commit()?;
        }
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
}

/// `copy` without the rows that `ops` hold too: with both, the first answer for a large library is too big for the phone.
fn without_sent(copy: &Changes, ops: &[Op]) -> Changes {
    let sent: HashMap<_, _> = ops
        .iter()
        .filter_map(|op| Some(((&op.kind, &op.key), op.new.as_ref()?)))
        .collect();
    let set = copy
        .set
        .iter()
        .filter(|((kind, key), v)| sent.get(&(kind, key)) != Some(v));
    Changes {
        set: set.map(|(k, v)| (k.clone(), v.clone())).collect(),
        gone: copy.gone.clone(),
        ..Changes::default()
    }
}

fn is_nothing(m: &Merged) -> bool {
    m.phone.is_empty() && m.desktop.is_empty() && m.copy == Changes::default()
}

pub(super) fn sent(library: &Library) -> Sent {
    let cleared = library.items.get(&marker()).and_then(|v| v["id"].as_str());
    Sent {
        cleared: cleared.map(String::from),
        local: library.local_counts.clone(),
    }
}

fn store_pending(tx: &Connection, peer: &str, json: &str) -> rusqlite::Result<()> {
    tx.execute("UPDATE sync_peers SET pending = ? WHERE peer = ?", [json, peer])
        .map(|_| ())
}

/// What a plan rests on besides the library.
struct Base {
    sync_id: Option<String>,
    stamp: Option<String>,
    /// This device's.
    key: Option<String>,
}

fn base_in(c: &Connection, peer: &str) -> rusqlite::Result<Option<Base>> {
    let sql = "SELECT syncId, stamp, (SELECT id FROM sync_key) FROM sync_peers WHERE peer = ?";
    c.query_row(sql, [peer], |r| {
        Ok(Base {
            sync_id: r.get(0)?,
            stamp: r.get(1)?,
            key: r.get(2)?,
        })
    })
    .optional()
}

/// The answer to a plan that no longer fits, because of what happened since `base` was read.
fn refused_in(
    c: &Connection,
    peer: &str,
    sync_id: Option<&str>,
    base: Option<&Base>,
) -> rusqlite::Result<Option<Result<Plan>>> {
    let now = base_in(c, peer)?;
    let (Some(now), Some(base)) = (now, base) else {
        return Ok(Some(Err(StoreError::Sync(NOT_PAIRED))));
    };
    Ok(if now.key != base.key {
        Some(Err(StoreError::Sync(NOT_PAIRED)))
    } else if now.sync_id.as_deref() != sync_id || now.stamp != base.stamp {
        Some(Ok(Plan::Restart))
    } else if unfinished_in(c, peer)? {
        Some(Err(StoreError::Sync(REPLACED)))
    } else {
        None
    })
}

/// Whether a planned sync with `peer`, or a record of any sync, still waits to be applied.
pub(super) fn unfinished_in(c: &Connection, peer: &str) -> rusqlite::Result<bool> {
    let sql = "SELECT EXISTS (SELECT 1 FROM sync_todo) \
               OR EXISTS (SELECT 1 FROM sync_peers WHERE peer = ? AND pending IS NOT NULL)";
    c.query_row(sql, [peer], |r| r.get(0))
}
