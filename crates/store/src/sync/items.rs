//! Lists the library as sync items. Text and settings go out as stored, never cleaned or typed.

use super::{Items, Library, SONG_KEYED, STAMP, sync_copy_in};
use crate::db::history::{all_history_in, all_notes_in};
use crate::db::playlists::{all_playlist_songs_in, all_playlists_in};
use crate::db::songs::all_songs_in;
use crate::{
    LOCAL_PREFIX, MAX_COVER_BYTES, PrefValue, Result, Store, is_jpeg, is_path_safe_id, is_plain_file_name, is_png,
};
use model::PlaylistId;
use rusqlite::Connection;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// Hashes of picture files by path, with the size and time they had; `None` for a file that can't be sent.
pub(crate) type PictureHashes = Arc<Mutex<HashMap<PathBuf, (u64, SystemTime, Option<String>)>>>;

/// Picture files with the size and time they had; `None` for one that isn't there.
pub(crate) type PictureStates = Vec<(PathBuf, Option<(u64, SystemTime)>)>;

pub(super) fn file_state(path: &Path) -> Option<(u64, SystemTime)> {
    let meta = std::fs::metadata(path).ok().filter(std::fs::Metadata::is_file)?;
    Some((meta.len(), meta.modified().ok()?))
}

/// The readable entries of a stored setting, and whether any of it couldn't be read.
fn entries<T>(stored: Option<&PrefValue>, read: impl Fn(&str) -> Option<Vec<Option<T>>>) -> (Vec<T>, bool) {
    let all = match stored {
        None => Some(Vec::new()),
        Some(PrefValue::Str(s)) if s.trim().is_empty() => Some(Vec::new()),
        Some(PrefValue::Str(s)) => read(s),
        Some(_) => None,
    };
    let Some(all) = all else {
        return (Vec::new(), true);
    };
    let lost = all.iter().any(Option::is_none);
    (all.into_iter().flatten().collect(), lost)
}

fn json_entries<T>(raw: &str, read: impl Fn(Value) -> Option<T>) -> Option<Vec<Option<T>>> {
    let list: Vec<Value> = serde_json::from_str(raw).ok()?;
    Some(list.into_iter().map(read).collect())
}

/// Tab-separated lines of `N` fields with a name in the first.
pub(super) fn line_entries<const N: usize>(stored: Option<&PrefValue>) -> (Vec<[String; N]>, bool) {
    entries(stored, |raw| {
        Some(
            raw.lines()
                .filter(|l| !l.trim().is_empty())
                .map(line_fields::<N>)
                .collect(),
        )
    })
}

/// `None` for a line that can't be read.
pub(super) fn line_fields<const N: usize>(line: &str) -> Option<[String; N]> {
    let fields: Vec<String> = line.split('\t').map(String::from).collect();
    fields.try_into().ok().filter(|f: &[String; N]| !f[0].trim().is_empty())
}

/// The first item under a key counts.
fn put(items: &mut Items, kind: &str, key: impl Into<String>, value: Value) {
    items.entry((kind.to_string(), key.into())).or_insert(value);
}

impl Store {
    /// The hash of `dir/name`, read from disk only when its size or time changed.
    pub(super) fn picture_hash(&self, dir: &Path, name: &str, ok: fn(&[u8]) -> bool) -> Option<String> {
        let path = dir.join(Some(name).filter(|n| is_plain_file_name(n))?);
        let (len, time) = file_state(&path).filter(|(len, _)| *len <= MAX_COVER_BYTES as u64)?;
        let cache = || self.pictures.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, _, hash)) = cache().get(&path).filter(|c| (c.0, c.1) == (len, time)) {
            return hash.clone();
        }
        let bytes = std::fs::read(&path).ok()?;
        let hash = ok(&bytes).then(|| format!("{:x}", Sha256::digest(bytes)));
        cache().insert(path, (len, time, hash.clone()));
        hash
    }

    /// The hash of `dir/name`, or `before` when the file can't be sent.
    fn picture(&self, dir: &Path, name: Option<&str>, ok: fn(&[u8]) -> bool, before: Option<&Value>) -> Value {
        let Some(name) = name.filter(|n| !n.is_empty()) else {
            return Value::Null;
        };
        self.picture_hash(dir, name, ok)
            .map(Value::from)
            .or_else(|| before.cloned())
            .unwrap_or(Value::Null)
    }

    /// Hashes the library's pictures, so that `library_in` only has to stat them under the database lock. Returns each
    /// file as it was before it was read.
    pub(crate) fn cache_pictures(&self) -> Result<PictureStates> {
        let mut states = Vec::new();
        let mut look = |dir: PathBuf, name: &str, ok| {
            let path = dir.join(name);
            states.push((path.clone(), file_state(&path)));
            self.picture_hash(&dir, name, ok);
        };
        for p in self.db.all_playlists()? {
            if let Some(n) = p.cover {
                look(self.paths.playlist_covers(), &n, is_jpeg);
            }
            if let Some(n) = p.name_logo {
                look(self.paths.playlist_logos(), &n, is_png);
            }
        }
        for [.., file, _] in line_entries::<5>(self.prefs.get("artist_names").as_ref()).0 {
            look(self.paths.artist_logos(), &file, is_png);
        }
        Ok(states)
    }

    /// `peer` is the phone's key id; it decides the playlist uids and the hashes of missing pictures.
    pub fn sync_library(&self, peer: &str) -> Result<Library> {
        self.cache_pictures()?;
        self.db.snapshot(|c| self.library_in(c, peer, &sync_copy_in(c, peer)?))
    }

    /// `sync_library` on a connection the caller holds; it must not call back into `self.db`, which is locked.
    /// Call `cache_pictures` before taking the lock. `copy` is `sync_copy_in` for the same peer.
    pub(crate) fn library_in(&self, c: &Connection, peer: &str, copy: &Items) -> rusqlite::Result<Library> {
        let before = |kind: &str, key: &str, field: &str| copy.get(&(kind.into(), key.into())).map(|v| &v[field]);
        let mut items = Items::new();
        let mut local_counts = BTreeMap::new();

        let uids: HashMap<i64, String> = c
            .prepare("SELECT localId, uid FROM sync_playlists WHERE peer = ?")?
            .query_map([peer], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut rows: HashMap<PlaylistId, Vec<_>> = HashMap::new();
        for r in all_playlist_songs_in(c)? {
            rows.entry(r.playlist_id).or_default().push(r);
        }
        for p in all_playlists_in(c)? {
            let uid = uids.get(&p.id.0).cloned().unwrap_or_else(|| format!("new:{}", p.id.0));
            let cover = before("playlist", &uid, "cover");
            let logo = before("playlist", &uid, "nameLogo");
            let value = json!({
                "name": p.name,
                "createdAt": p.created_at,
                "nameStyle": p.name_style,
                "nameShow": p.name_show,
                "logoTint": p.logo_tint,
                "cover": self.picture(&self.paths.playlist_covers(), p.cover.as_deref(), is_jpeg, cover),
                "nameLogo": self.picture(&self.paths.playlist_logos(), p.name_logo.as_deref(), is_png, logo),
            });
            put(&mut items, "playlist", &uid, value);
            let mut order = Vec::new();
            for r in rows.remove(&p.id).unwrap_or_default() {
                if r.song_id.is_local() {
                    *local_counts.entry(uid.clone()).or_insert(0) += 1;
                } else if is_path_safe_id(&r.song_id.0) {
                    put(
                        &mut items,
                        "member",
                        format!("{uid}/{}", r.song_id.0),
                        json!({"addedAt": r.added_at}),
                    );
                    order.push(r.song_id.0);
                }
            }
            put(&mut items, "order", uid, json!(order));
        }

        for s in all_songs_in(c)?.into_iter().filter(|s| s.file_path.is_some()) {
            put(&mut items, "saved", s.id.0, json!({"savedAt": s.saved_at.unwrap_or(0)}));
        }
        for n in all_notes_in(c)? {
            put(
                &mut items,
                "note",
                n.song_id.0,
                json!({"text": n.text, "editedAt": n.edited_at}),
            );
        }
        // counts are read as stored: `passes` leaves out a damaged one
        let plays: Vec<(String, i64, i64)> = c
            .prepare("SELECT songId, count, lastPlayedAt FROM plays")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (song, count, last) in plays {
            put(&mut items, "play", song, json!({"count": count, "lastPlayedAt": last}));
        }
        let listens: Vec<(i64, String, i64, bool)> = c
            .prepare("SELECT startedAt, songId, secondsHeard, skipped FROM listens")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (at, song, seconds, skipped) in listens.into_iter().filter(|l| !l.1.starts_with(LOCAL_PREFIX)) {
            let value = json!({"songId": song, "secondsHeard": seconds, "skipped": skipped});
            put(&mut items, "listen", at.to_string(), value);
        }
        for h in all_history_in(c)? {
            put(&mut items, "history", h.song_id.0, json!({"playedAt": h.played_at}));
        }
        let cleared: Vec<(String, i64)> = c
            .prepare("SELECT id, at FROM sync_cleared")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (id, at) in cleared {
            put(&mut items, "cleared", "listening", json!({"id": id, "at": at}));
        }

        let mut unreadable = self.setting_items(&self.prefs.all(), &mut items, &before);
        for (song, v) in self.trims.all() {
            match v {
                _ if song.starts_with(STAMP) => {}
                PrefValue::Str(s) => put(&mut items, "trim", song, json!(s)),
                // a `local:` trim never syncs, so it can't hold removals back
                _ if song.starts_with(LOCAL_PREFIX) => {}
                _ => _ = unreadable.insert("trim"),
            }
        }

        items.retain(|(kind, key), _| !(SONG_KEYED.contains(&kind.as_str()) && key.starts_with(LOCAL_PREFIX)));
        Ok(Library {
            items,
            local_counts,
            unreadable,
        })
    }

    /// Returns the kinds that have a setting, or an entry of one, that can't be read.
    pub(super) fn setting_items<'a>(
        &self,
        prefs: &BTreeMap<String, PrefValue>,
        items: &mut Items,
        before: &impl Fn(&str, &str, &str) -> Option<&'a Value>,
    ) -> BTreeSet<&'static str> {
        let mut unreadable = BTreeSet::new();
        for key in ["user_name", "user_bio", "user_frame"] {
            match prefs.get(key) {
                Some(PrefValue::Str(v)) => put(items, "profile", key, json!(v)),
                Some(_) => _ = unreadable.insert("profile"),
                None => {}
            }
        }
        let (artists, lost) = line_entries::<3>(prefs.get("picked_artists"));
        if lost {
            unreadable.insert("artist");
        }
        for [name, url, thumb] in artists {
            let thumb = Some(thumb).filter(|t| !t.is_empty());
            let key = name.trim().to_lowercase();
            put(
                items,
                "artist",
                key,
                json!({"name": name, "url": url, "thumbnailUrl": thumb}),
            );
        }
        let (looks, lost) = line_entries::<5>(prefs.get("artist_names"));
        if lost {
            unreadable.insert("artistName");
        }
        let logos = self.paths.artist_logos();
        for [key, show, style, file, tint] in looks {
            let show = Some(show).filter(|s| !s.is_empty());
            let tint = match tint.as_str() {
                "1" => Some(true),
                "0" => Some(false),
                _ => None,
            };
            let logo = self.picture(&logos, Some(&file), is_png, before("artistName", &key, "logoFile"));
            let value = json!({"show": show, "style": style, "logoFile": logo, "tint": tint});
            put(items, "artistName", key, value);
        }
        match prefs.get("not_suggested") {
            Some(PrefValue::Set(songs)) => {
                for song in songs {
                    put(items, "notSuggested", song, json!(true));
                }
            }
            Some(_) => _ = unreadable.insert("notSuggested"),
            None => {}
        }
        let add_ons = entries(prefs.get("add_ons"), |raw| {
            json_entries(raw, |o| {
                let (base, name) = (o["base"].as_str()?, o["name"].as_str()?);
                Some((base.to_string(), json!({"name": name, "base": base})))
            })
        });
        let stations = entries(prefs.get("radio_favourites"), |raw| {
            json_entries(raw, |o| Some((o["stationuuid"].as_str()?.to_string(), o)))
        });
        for (kind, (list, lost)) in [("addOn", add_ons), ("station", stations)] {
            if lost {
                unreadable.insert(kind);
            }
            for (key, value) in list {
                put(items, kind, key, value);
            }
        }
        for (key, v) in prefs {
            for (prefix, kind) in [("lyrics_shift_", "lyricsShift"), ("lyrics_pick_", "lyricsPick")] {
                let Some(song) = key.strip_prefix(prefix) else {
                    continue;
                };
                match (kind, v) {
                    ("lyricsShift", PrefValue::Int(ms)) => put(items, kind, song, json!(ms)),
                    ("lyricsPick", PrefValue::Str(s)) => put(items, kind, song, json!(s)),
                    _ if song.starts_with(LOCAL_PREFIX) => {}
                    _ => _ = unreadable.insert(kind),
                }
            }
        }
        unreadable
    }
}
