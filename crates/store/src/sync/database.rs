//! The database part of applying a sync. It runs in one transaction.

use super::apply::{Pending, Picture, Place, Todo, same, sent};
use super::items::line_entries;
use super::merge::{id, is_playlist_kind, marker, members, number, reordered, songs};
use super::outside::can_store;
use super::{Items, Library, Op, passes};
use crate::db::history::trim_history_in;
use crate::db::playlists::{add_to_playlist_in, all_playlist_songs_in, set_playlist_order_in};
use crate::{Store, is_path_safe_id};
use model::{PlaylistId, Song, SongId};
use rusqlite::{Connection, params};
use serde_json::Value;
use std::collections::BTreeMap;

impl Store {
    /// The database part. Returns what belongs outside it, and the ops this device can't store.
    pub(super) fn apply_in(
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
        let library = self.library_in(tx, peer, &super::sync_copy_in(tx, peer)?)?;
        let now = &library.items;
        for s in &p.copy.songs {
            add_details(tx, s)?;
        }

        let mut todo = Todo {
            files: pictures.iter().map(|p| (p.place, p.name.clone())).collect(),
            from: tx.query_row("SELECT name FROM sync_peers WHERE peer = ?", [peer], |r| r.get(0))?,
            ..Todo::default()
        };
        // a marker that came during the sync wins, unless the one in `ops` is a later clear
        let at = |v: Option<&Value>| v.map_or(0, |v| number(v, "at"));
        let clear = p
            .ops
            .iter()
            .find(|op| op.kind == "cleared")
            .and_then(|op| op.new.as_ref());
        if sent(&library).cleared == p.sent.cleared || at(clear) > at(now.get(&marker())) {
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
}

/// The copy is stored in full, also when ops were skipped: the next comparison then finds what was kept.
/// Only an op this device can't store leaves its item as it is here, which reports neither a removal nor an edit.
pub(super) fn store_copy(tx: &Connection, peer: &str, p: &Pending, skipped: &[Op]) -> rusqlite::Result<()> {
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
    store_local(tx, peer, &p.sent.local, &p.assign)
}

/// `local` holds the counts that were sent, so a `local:` song added since still keeps its playlist.
pub(super) fn store_local(
    tx: &Connection,
    peer: &str,
    local: &BTreeMap<String, u32>,
    assign: &BTreeMap<String, String>,
) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM sync_local WHERE peer = ?", [peer])?;
    for (uid, n) in local {
        let uid = assign.get(uid).unwrap_or(uid);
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
                // a damaged count was never sent, so it counts as none
                let row = now.get(&id("play", &op.key)).filter(|v| passes("play", &op.key, v));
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
