//! Lists the library as sync items. Text and settings go out as stored, never cleaned or typed.

use super::{Items, Library, SONG_KEYED, sync_copy_in};
use crate::db::history::{all_history_in, all_notes_in, all_plays_in, plain_listens_in};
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
use std::path::Path;

/// The hash of `dir/name`, or `before` when the file can't be sent.
fn picture(dir: &Path, name: Option<&str>, ok: fn(&[u8]) -> bool, before: Option<&Value>) -> Value {
    let Some(name) = name.filter(|n| !n.is_empty()) else {
        return Value::Null;
    };
    is_plain_file_name(name)
        .then(|| std::fs::read(dir.join(name)).ok())
        .flatten()
        .filter(|b| b.len() <= MAX_COVER_BYTES && ok(b))
        .map(|b| format!("{:x}", Sha256::digest(b)).into())
        .or_else(|| before.cloned())
        .unwrap_or(Value::Null)
}

/// The entries `read` takes from a stored setting; `None` when the setting holds something it can't read.
fn entries<T>(stored: Option<&PrefValue>, read: impl Fn(&str) -> Option<Vec<T>>) -> Option<Vec<T>> {
    match stored {
        None => Some(Vec::new()),
        Some(PrefValue::Str(s)) if s.trim().is_empty() => Some(Vec::new()),
        Some(PrefValue::Str(s)) => read(s),
        Some(_) => None,
    }
}

/// A JSON list; one where no entry can be read is unreadable too.
fn json_entries<T>(raw: &str, read: impl Fn(Value) -> Option<T>) -> Option<Vec<T>> {
    let list: Vec<Value> = serde_json::from_str(raw).ok()?;
    let empty = list.is_empty();
    let out: Vec<T> = list.into_iter().filter_map(read).collect();
    (empty || !out.is_empty()).then_some(out)
}

/// Tab-separated lines of `N` fields with a name in the first; text with no such line is unreadable.
fn line_entries<const N: usize>(stored: Option<&PrefValue>) -> Option<Vec<[String; N]>> {
    entries(stored, |raw| {
        let out: Vec<[String; N]> = raw
            .lines()
            .filter_map(|l| <[String; N]>::try_from(l.split('\t').map(String::from).collect::<Vec<_>>()).ok())
            .filter(|f| !f[0].trim().is_empty())
            .collect();
        (!out.is_empty()).then_some(out)
    })
}

/// The first item under a key counts.
fn put(items: &mut Items, kind: &str, key: impl Into<String>, value: Value) {
    items.entry((kind.to_string(), key.into())).or_insert(value);
}

impl Store {
    /// `peer` is the phone's key id; it decides the playlist uids and the hashes of missing pictures.
    pub fn sync_library(&self, peer: &str) -> Result<Library> {
        self.db.snapshot(|c| self.library_in(c, peer))
    }

    /// `sync_library` on a connection the caller holds; it must not call back into `self.db`, which is locked.
    pub(crate) fn library_in(&self, c: &Connection, peer: &str) -> rusqlite::Result<Library> {
        let copy = sync_copy_in(c, peer)?;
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
                "cover": picture(&self.paths.playlist_covers(), p.cover.as_deref(), is_jpeg, cover),
                "nameLogo": picture(&self.paths.playlist_logos(), p.name_logo.as_deref(), is_png, logo),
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
        for p in all_plays_in(c)? {
            put(
                &mut items,
                "play",
                p.song_id.0,
                json!({"count": p.count, "lastPlayedAt": p.last_played_at}),
            );
        }
        for l in plain_listens_in(c)?.into_iter().filter(|l| !l.song_id.is_local()) {
            let value = json!({"songId": l.song_id.0, "secondsHeard": l.seconds_heard, "skipped": l.skipped});
            put(&mut items, "listen", l.started_at.to_string(), value);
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

        for (song, v) in self.trims.all() {
            if let PrefValue::Str(s) = v {
                put(&mut items, "trim", song, json!(s));
            }
        }
        let unreadable = self.setting_items(&mut items, &before);

        items.retain(|(kind, key), _| !(SONG_KEYED.contains(&kind.as_str()) && key.starts_with(LOCAL_PREFIX)));
        Ok(Library {
            items,
            local_counts,
            unreadable,
        })
    }

    /// Returns the kinds whose setting can't be read.
    fn setting_items<'a>(
        &self,
        items: &mut Items,
        before: &impl Fn(&str, &str, &str) -> Option<&'a Value>,
    ) -> BTreeSet<&'static str> {
        let prefs = self.prefs.all();
        let mut unreadable = BTreeSet::new();
        for key in ["user_name", "user_bio", "user_frame"] {
            match prefs.get(key) {
                Some(PrefValue::Str(v)) => put(items, "profile", key, json!(v)),
                Some(_) => _ = unreadable.insert("profile"),
                None => {}
            }
        }
        match line_entries::<3>(prefs.get("picked_artists")) {
            Some(lines) => {
                for [name, url, thumb] in lines {
                    let thumb = Some(thumb).filter(|t| !t.is_empty());
                    let key = name.trim().to_lowercase();
                    put(
                        items,
                        "artist",
                        key,
                        json!({"name": name, "url": url, "thumbnailUrl": thumb}),
                    );
                }
            }
            None => _ = unreadable.insert("artist"),
        }
        match line_entries::<5>(prefs.get("artist_names")) {
            Some(lines) => {
                let logos = self.paths.artist_logos();
                for [key, show, style, file, tint] in lines {
                    let show = Some(show).filter(|s| !s.is_empty());
                    let tint = match tint.as_str() {
                        "1" => Some(true),
                        "0" => Some(false),
                        _ => None,
                    };
                    let logo = picture(&logos, Some(&file), is_png, before("artistName", &key, "logoFile"));
                    let value = json!({"show": show, "style": style, "logoFile": logo, "tint": tint});
                    put(items, "artistName", key, value);
                }
            }
            None => _ = unreadable.insert("artistName"),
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
        for (kind, list) in [("addOn", add_ons), ("station", stations)] {
            match list {
                Some(list) => {
                    for (key, value) in list {
                        put(items, kind, key, value);
                    }
                }
                None => _ = unreadable.insert(kind),
            }
        }
        for (key, v) in &prefs {
            if let (Some(song), PrefValue::Int(ms)) = (key.strip_prefix("lyrics_shift_"), v) {
                put(items, "lyricsShift", song, json!(ms));
            }
            if let (Some(song), PrefValue::Str(s)) = (key.strip_prefix("lyrics_pick_"), v) {
                put(items, "lyricsPick", song, json!(s));
            }
        }
        unreadable
    }
}
