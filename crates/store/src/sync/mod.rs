//! Wi-Fi sync: the library as flat `(kind, key)` items, compared with the copy both devices had after the last sync.

mod items;

use crate::{Result, Store, is_path_safe_id};
use model::{Song, SongId};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub type Items = BTreeMap<(String, String), Value>;

/// Kept beside Room's tables in `music.db`, which ignores them; the version stays 9.
pub(crate) const TABLES: &str = "
CREATE TABLE IF NOT EXISTS sync_peers (peer TEXT PRIMARY KEY, name TEXT, syncId TEXT, pending TEXT, lastAt INTEGER);
CREATE TABLE IF NOT EXISTS sync_copy (peer TEXT, kind TEXT, key TEXT, value TEXT NOT NULL, PRIMARY KEY (peer, kind, key));
CREATE TABLE IF NOT EXISTS sync_playlists (peer TEXT, uid TEXT, localId INTEGER NOT NULL, PRIMARY KEY (peer, uid));
CREATE TABLE IF NOT EXISTS sync_local (peer TEXT, uid TEXT, count INTEGER NOT NULL, PRIMARY KEY (peer, uid));
CREATE TABLE IF NOT EXISTS sync_todo (id INTEGER PRIMARY KEY, body TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS sync_cleared (id TEXT NOT NULL, at INTEGER NOT NULL);
";

/// Kinds whose key is a song id.
const SONG_KEYED: [&str; 8] = [
    "saved",
    "note",
    "trim",
    "play",
    "history",
    "notSuggested",
    "lyricsShift",
    "lyricsPick",
];
const MAX_TEXT: usize = 16 * 1024;
const MAX_PROFILE_TEXT: usize = 4 * 1024;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Changes {
    pub set: Items,
    pub gone: BTreeSet<(String, String)>,
    /// Playlists that gained `local:` songs, which keeps the other side from removing them.
    pub keep: BTreeSet<String>,
    pub songs: Vec<Song>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Library {
    pub items: Items,
    /// Playlist uid to the number of `local:` songs in it.
    pub local_counts: BTreeMap<String, u32>,
}

/// The format's checks; an item that fails them is never sent.
fn passes(kind: &str, key: &str, value: &Value) -> bool {
    let limit = if kind == "profile" { MAX_PROFILE_TEXT } else { MAX_TEXT };
    let song = match kind {
        "member" => key.split_once('/').map(|(_, song)| song),
        "listen" => value["songId"].as_str(),
        k => SONG_KEYED.contains(&k).then_some(key),
    };
    song.is_none_or(is_path_safe_id) && key.len() <= MAX_TEXT && short(value, limit)
}

fn short(v: &Value, limit: usize) -> bool {
    match v {
        Value::String(s) => s.len() <= limit,
        Value::Array(a) => a.iter().all(|v| short(v, limit)),
        Value::Object(o) => o.values().all(|v| short(v, limit)),
        _ => true,
    }
}

/// An absent field equals null.
fn without_nulls(v: &Value) -> Value {
    match v {
        Value::Object(o) => o
            .iter()
            .filter(|(_, v)| !v.is_null())
            .map(|(k, v)| (k.clone(), without_nulls(v)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
        Value::Array(a) => a.iter().map(without_nulls).collect(),
        v => v.clone(),
    }
}

fn differs(old: Option<&Value>, new: &Value) -> bool {
    old.is_none_or(|old| without_nulls(old) != without_nulls(new))
}

pub fn differences(copy: &Items, now: &Library, local_before: &BTreeMap<String, u32>) -> Changes {
    let marker = ("cleared".to_string(), "listening".to_string());
    let cleared = now.items.get(&marker).is_some_and(|v| differs(copy.get(&marker), v));
    let set = now
        .items
        .iter()
        .filter(|(k, v)| {
            let changed = match k.0.as_str() {
                // each device stamps its own download time
                "saved" => !copy.contains_key(*k),
                // after a clear, an item that isn't listed counts as gone, so list them all
                "play" | "listen" | "history" if cleared => true,
                _ => differs(copy.get(*k), v),
            };
            changed && passes(&k.0, &k.1, v)
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let gone = copy
        .keys()
        .filter(|k| !matches!(k.0.as_str(), "saved" | "play" | "listen" | "history" | "cleared"))
        .filter(|k| !now.items.contains_key(*k))
        .cloned()
        .collect();
    let keep = now
        .local_counts
        .iter()
        .filter(|(uid, n)| **n > local_before.get(*uid).copied().unwrap_or(0))
        .map(|(uid, _)| uid.clone())
        .collect();
    Changes {
        set,
        gone,
        keep,
        songs: Vec::new(),
    }
}

/// The song ids an item names.
fn songs_in<'a>(kind: &str, key: &'a str, value: &'a Value) -> Vec<&'a str> {
    match kind {
        "member" => key.split_once('/').map(|(_, song)| song).into_iter().collect(),
        "listen" => value["songId"].as_str().into_iter().collect(),
        "order" => value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect(),
        k if SONG_KEYED.contains(&k) => vec![key],
        _ => Vec::new(),
    }
}

impl Store {
    fn sync_copy(&self, peer: &str) -> Result<Items> {
        let rows: Vec<(String, String, String)> = self.db.read(|c| {
            c.prepare("SELECT kind, key, value FROM sync_copy WHERE peer = ?")?
                .query_map([peer], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect()
        })?;
        Ok(rows
            .into_iter()
            .filter_map(|(kind, key, v)| Some(((kind, key), serde_json::from_str(&v).ok()?)))
            .collect())
    }

    /// What this device has to tell `peer` since their last sync.
    pub fn sync_changes(&self, peer: &str) -> Result<Changes> {
        let local_before: BTreeMap<String, u32> = self.db.read(|c| {
            c.prepare("SELECT uid, count FROM sync_local WHERE peer = ?")?
                .query_map([peer], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect()
        })?;
        let mut changes = differences(&self.sync_copy(peer)?, &self.sync_library(peer)?, &local_before);
        let ids: BTreeSet<SongId> = changes
            .set
            .iter()
            .flat_map(|((kind, key), v)| songs_in(kind, key, v))
            .map(|id| SongId(id.to_string()))
            .collect();
        changes.songs = self.db.songs_by_ids(&ids.into_iter().collect::<Vec<_>>())?;
        for s in &mut changes.songs {
            (s.saved_at, s.file_path, s.thumb_path) = (None, None, None);
        }
        Ok(changes)
    }
}
