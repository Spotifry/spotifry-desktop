//! Wi-Fi sync: the library as flat `(kind, key)` items, compared with the copy both devices had after the last sync.

mod apply;
mod check;
mod database;
mod items;
mod merge;
mod outside;
mod state;

pub(crate) use apply::Questions;
pub use apply::{Outgoing, Plan, Reply, Sent};
pub(crate) use items::PictureHashes;
pub use merge::{Loss, Merged, Op, Side, loss, merge};
pub(crate) use outside::{stored_list, write_line};
pub(crate) use state::NoNews;
pub use state::SyncPeer;

use crate::db::songs::songs_by_ids_in;
use crate::{Result, Store, is_path_safe_id};
use model::{Song, SongId};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub type Items = BTreeMap<(String, String), Value>;

/// Kept beside Room's tables in `music.db`, which ignores them; the version stays 9.
pub(crate) const TABLES: &str = "
CREATE TABLE IF NOT EXISTS sync_peers (peer TEXT PRIMARY KEY, name TEXT, syncId TEXT, stamp TEXT, pending TEXT, lastAt INTEGER);
CREATE TABLE IF NOT EXISTS sync_copy (peer TEXT, kind TEXT, key TEXT, value TEXT NOT NULL, PRIMARY KEY (peer, kind, key));
CREATE TABLE IF NOT EXISTS sync_playlists (peer TEXT, uid TEXT, localId INTEGER NOT NULL, PRIMARY KEY (peer, uid));
CREATE TABLE IF NOT EXISTS sync_local (peer TEXT, uid TEXT, count INTEGER NOT NULL, PRIMARY KEY (peer, uid));
CREATE TABLE IF NOT EXISTS sync_todo (id INTEGER PRIMARY KEY, body TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS sync_cleared (id TEXT NOT NULL, at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS sync_key (id TEXT NOT NULL);
";

/// Starts the key that a first sync leaves in each settings file, one per device. A file that lacks it was lost, reset
/// or restored since, so what it doesn't hold was not removed by the user.
pub(crate) const STAMP: &str = "sync_stamp_";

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

/// Serializes to the lists of the message format.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Changes {
    #[serde(with = "item_list")]
    pub set: Items,
    #[serde(with = "key_list")]
    pub gone: BTreeSet<(String, String)>,
    /// Playlists that gained `local:` songs, which keeps the other side from removing them.
    pub keep: BTreeSet<String>,
    #[serde(with = "song_list")]
    pub songs: Vec<Song>,
}

mod item_list {
    use super::Items;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use serde_json::Value;

    #[derive(Serialize, Deserialize)]
    struct Item {
        kind: String,
        key: String,
        value: Value,
    }

    pub fn serialize<S: Serializer>(items: &Items, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(items.iter().map(|((kind, key), value)| Item {
            kind: kind.clone(),
            key: key.clone(),
            value: value.clone(),
        }))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Items, D::Error> {
        let list = Vec::<Item>::deserialize(d)?;
        Ok(list.into_iter().map(|i| ((i.kind, i.key), i.value)).collect())
    }
}

mod key_list {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::collections::BTreeSet;

    #[derive(Serialize, Deserialize)]
    struct Key {
        kind: String,
        key: String,
    }

    pub fn serialize<S: Serializer>(keys: &BTreeSet<(String, String)>, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(keys.iter().map(|(kind, key)| Key {
            kind: kind.clone(),
            key: key.clone(),
        }))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<BTreeSet<(String, String)>, D::Error> {
        let list = Vec::<Key>::deserialize(d)?;
        Ok(list.into_iter().map(|k| (k.kind, k.key)).collect())
    }
}

mod song_list {
    use model::{Song, SongId};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use serde_json::Number;

    #[derive(Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Details {
        id: SongId,
        title: String,
        artist: String,
        /// Any number, as one that doesn't fit counts as 0 instead of refusing the message.
        duration_sec: Number,
        thumbnail_url: Option<String>,
    }

    pub fn serialize<S: Serializer>(songs: &[Song], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(songs.iter().map(|s| Details {
            id: s.id.clone(),
            title: s.title.clone(),
            artist: s.artist.clone(),
            duration_sec: s.duration_sec.into(),
            thumbnail_url: s.thumbnail_url.clone(),
        }))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Song>, D::Error> {
        let list = Vec::<Details>::deserialize(d)?;
        Ok(list
            .into_iter()
            .map(|s| Song {
                id: s.id,
                title: s.title,
                artist: s.artist,
                duration_sec: s.duration_sec.as_u64().and_then(|n| n.try_into().ok()).unwrap_or(0),
                thumbnail_url: s.thumbnail_url,
                saved_at: None,
                file_path: None,
                thumb_path: None,
                album: None,
            })
            .collect())
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Library {
    pub items: Items,
    /// Playlist uid to the number of `local:` songs in it.
    pub local_counts: BTreeMap<String, u32>,
    /// Kinds with a stored entry that can't be read, so nothing of them counts as removed.
    pub unreadable: BTreeSet<&'static str>,
}

/// The year 2100. Past it, sums with times could overflow.
const LAST_TIME: i64 = 4_102_444_800_000;

fn times_fit(kind: &str, key: &str, value: &Value) -> bool {
    let time = match kind {
        "playlist" => &value["createdAt"],
        "member" => &value["addedAt"],
        "saved" => &value["savedAt"],
        "note" => &value["editedAt"],
        "play" => &value["lastPlayedAt"],
        "history" => &value["playedAt"],
        "cleared" => &value["at"],
        "listen" => return key.parse().is_ok_and(|t| (0..=LAST_TIME).contains(&t)),
        _ => return true,
    };
    time.as_i64().is_some_and(|t| (0..=LAST_TIME).contains(&t))
}

/// Android stores these as 32-bit numbers.
fn counts_fit(kind: &str, value: &Value) -> bool {
    let count = match kind {
        "play" => &value["count"],
        "listen" => &value["secondsHeard"],
        _ => return true,
    };
    count.as_i64().is_some_and(|n| (0..=i64::from(i32::MAX)).contains(&n))
}

/// The format's checks; an item that fails them is never sent.
fn passes(kind: &str, key: &str, value: &Value) -> bool {
    let short_text = kind == "profile" && matches!(key, "user_name" | "user_bio");
    let limit = if short_text { MAX_PROFILE_TEXT } else { MAX_TEXT };
    let song = match kind {
        "member" => key.split_once('/').map(|(_, song)| song),
        "listen" => value["songId"].as_str(),
        k => SONG_KEYED.contains(&k).then_some(key),
    };
    let stamp = kind == "trim" && key.starts_with(STAMP);
    !stamp
        && times_fit(kind, key, value)
        && counts_fit(kind, value)
        && song.is_none_or(is_path_safe_id)
        && key.len() <= MAX_TEXT
        && short(value, limit)
}

/// A song this device knows only by its id.
fn is_placeholder(s: &Song) -> bool {
    s.title == s.id.0 && s.artist.is_empty() && s.duration_sec == 0 && s.thumbnail_url.is_none()
}

fn is_short_song(s: &Song) -> bool {
    [Some(&s.title), Some(&s.artist), s.thumbnail_url.as_ref()]
        .into_iter()
        .flatten()
        .all(|t| t.len() <= MAX_TEXT)
}

/// What this device can tell the other about these songs.
fn details_in(c: &Connection, ids: BTreeSet<SongId>) -> rusqlite::Result<Vec<Song>> {
    let mut songs = songs_by_ids_in(c, &ids.into_iter().collect::<Vec<_>>())?;
    songs.retain(|s| !is_placeholder(s) && is_short_song(s));
    for s in &mut songs {
        (s.saved_at, s.file_path, s.thumb_path) = (None, None, None);
    }
    Ok(songs)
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
fn equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            let filled = |o: &serde_json::Map<String, Value>| o.values().filter(|v| !v.is_null()).count();
            filled(a) == filled(b)
                && a.iter()
                    .filter(|(_, v)| !v.is_null())
                    .all(|(k, v)| b.get(k).is_some_and(|w| equal(v, w)))
        }
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| equal(a, b)),
        _ => a == b,
    }
}

fn differs(kind: &str, old: Option<&Value>, new: &Value) -> bool {
    old.is_none_or(|old| match kind {
        // a phone paired after a clear has the desktop's marker with another `at`
        "cleared" => old["id"] != new["id"],
        _ => !equal(old, new),
    })
}

pub fn differences(copy: &Items, now: &Library, local_before: &BTreeMap<String, u32>) -> Changes {
    let marker = ("cleared".to_string(), "listening".to_string());
    let cleared = now
        .items
        .get(&marker)
        .is_some_and(|v| passes("cleared", &marker.1, v) && differs("cleared", copy.get(&marker), v));
    let failed: BTreeSet<&str> = now
        .items
        .iter()
        .filter(|((kind, key), v)| kind == "playlist" && !passes(kind, key, v))
        .map(|((_, uid), _)| uid.as_str())
        .collect();
    // a playlist that fails is left out whole
    let left_out = |(kind, key): &(String, String)| {
        let playlist = matches!(kind.as_str(), "playlist" | "member" | "order");
        playlist && failed.contains(key.split('/').next().unwrap_or_default())
    };
    // a song that is left out is left out of the order too
    let mut orders = Items::new();
    for ((_, key), _) in now
        .items
        .iter()
        .filter(|(k, v)| k.0 == "member" && !passes(&k.0, &k.1, v) && !copy.contains_key(*k))
    {
        let Some((uid, song)) = key.split_once('/') else {
            continue;
        };
        let k = ("order".to_string(), uid.to_string());
        let order = orders.entry(k.clone()).or_insert_with(|| now.items[&k].clone());
        if let Value::Array(songs) = order {
            songs.retain(|s| s != song);
        }
    }
    let set = now
        .items
        .iter()
        .map(|(k, v)| (k, orders.get(k).unwrap_or(v)))
        .filter(|(k, v)| {
            let changed = match k.0.as_str() {
                // each device stamps its own download time
                "saved" => !copy.contains_key(*k),
                // after a clear, an item that isn't listed counts as gone, so list them all
                "play" | "listen" | "history" if cleared => true,
                kind => differs(kind, copy.get(*k), v),
            };
            changed && !left_out(k) && passes(&k.0, &k.1, v)
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let gone = copy
        .keys()
        .filter(|k| !matches!(k.0.as_str(), "saved" | "play" | "listen" | "history" | "cleared"))
        .filter(|k| !now.items.contains_key(*k) && !left_out(k) && !now.unreadable.contains(k.0.as_str()))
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

fn sync_copy_in(c: &Connection, peer: &str) -> rusqlite::Result<Items> {
    let rows: Vec<(String, String, String)> = c
        .prepare("SELECT kind, key, value FROM sync_copy WHERE peer = ?")?
        .query_map([peer], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows
        .into_iter()
        .filter_map(|(kind, key, v)| Some(((kind, key), serde_json::from_str(&v).ok()?)))
        .collect())
}

impl Store {
    /// What this device has to tell `peer` since their last sync.
    pub fn sync_changes(&self, peer: &str) -> Result<Changes> {
        self.cache_pictures()?;
        self.db.snapshot(|c| Ok(self.changes_in(c, peer)?.0))
    }

    /// `sync_changes`, and the library and the copy it saw. The same rules as for `library_in`.
    fn changes_in(&self, c: &Connection, peer: &str) -> rusqlite::Result<(Changes, Library, Items)> {
        let (copy, library, local_before) = self.compared_in(c, peer)?;
        let mut changes = differences(&copy, &library, &local_before);
        // the other side doesn't know a playlist without a uid, so it can't remove it
        changes.keep.retain(|uid| !uid.starts_with("new:"));
        let ids = changes
            .set
            .iter()
            .flat_map(|((kind, key), v)| songs_in(kind, key, v))
            .map(|id| SongId(id.to_string()))
            .collect();
        changes.songs = details_in(c, ids)?;
        Ok((changes, library, copy))
    }
}

#[cfg(test)]
mod tests {
    use super::{Items, equal};
    use crate::{DataPaths, Store};
    use serde_json::json;

    #[test]
    fn an_absent_field_equals_null() {
        let v = json!({"a": 1, "b": [{"c": "x"}, null]});
        assert!(equal(
            &v,
            &json!({"a": 1, "b": [{"c": "x", "d": null}, null], "e": null})
        ));
        for other in [
            json!({"a": 1}),
            json!({"a": 1, "b": null}),
            json!({"a": 1, "b": [{"c": "x"}]}),
            json!({"a": 1, "b": [{"c": "x"}, null], "e": 1}),
            json!({"a": 1, "b": [{"d": "x"}, null]}),
            json!(null),
        ] {
            assert!(!equal(&v, &other) && !equal(&other, &v), "{other}");
        }
    }

    #[test]
    fn an_edit_from_outside_does_not_change_an_open_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(DataPaths::at(dir.path().to_path_buf())).unwrap();
        store.db.create_playlist("P", 1).unwrap();
        let other = rusqlite::Connection::open(store.paths.music_db()).unwrap();
        store
            .db
            .snapshot(|c| {
                let before = store.library_in(c, "p", &Items::new())?;
                other.execute("INSERT INTO playlist_songs VALUES (1, 'a', 0, 1)", [])?;
                assert_eq!(store.library_in(c, "p", &Items::new())?, before);
                Ok(())
            })
            .unwrap();
        assert_eq!(store.sync_library("p").unwrap().items.len(), 3);
    }

    #[test]
    fn pictures_are_hashed_before_the_lock_is_taken() {
        let store = Store::in_memory();
        let p = store.db.create_playlist("P", 1).unwrap();
        std::fs::create_dir_all(store.paths.playlist_covers()).unwrap();
        std::fs::write(store.paths.playlist_covers().join("c.jpg"), [0xFF, 0xD8, 0xFF, 0xE0]).unwrap();
        store.db.set_cover(p, Some("c.jpg")).unwrap();
        store.cache_pictures().unwrap();
        assert_eq!(store.pictures.lock().unwrap().len(), 1);
    }
}
