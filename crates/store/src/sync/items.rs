//! Lists the library as sync items. Text and settings go out as stored, never cleaned or typed.

use super::{Items, Library, SONG_KEYED};
use crate::{
    LOCAL_PREFIX, MAX_COVER_BYTES, PrefValue, Result, Store, is_jpeg, is_path_safe_id, is_plain_file_name, is_png,
};
use model::PlaylistId;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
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

fn json_list(raw: Option<PrefValue>) -> Vec<Value> {
    match raw {
        Some(PrefValue::Str(s)) => serde_json::from_str(&s).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// The first item under a key counts.
fn put(items: &mut Items, kind: &str, key: impl Into<String>, value: Value) {
    items.entry((kind.to_string(), key.into())).or_insert(value);
}

impl Store {
    /// `peer` is the phone's key id; it decides the playlist uids and the hashes of missing pictures.
    pub fn sync_library(&self, peer: &str) -> Result<Library> {
        let copy = self.sync_copy(peer)?;
        let before = |kind: &str, key: &str, field: &str| copy.get(&(kind.into(), key.into())).map(|v| &v[field]);
        let mut items = Items::new();
        let mut local_counts = BTreeMap::new();

        let uids: HashMap<i64, String> = self.db.read(|c| {
            c.prepare("SELECT localId, uid FROM sync_playlists WHERE peer = ?")?
                .query_map([peer], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect()
        })?;
        let mut rows: HashMap<PlaylistId, Vec<_>> = HashMap::new();
        for r in self.db.all_playlist_songs()? {
            rows.entry(r.playlist_id).or_default().push(r);
        }
        for p in self.db.all_playlists()? {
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

        for s in self.db.all_songs()?.into_iter().filter(|s| s.file_path.is_some()) {
            put(&mut items, "saved", s.id.0, json!({"savedAt": s.saved_at.unwrap_or(0)}));
        }
        for n in self.db.all_notes()? {
            put(
                &mut items,
                "note",
                n.song_id.0,
                json!({"text": n.text, "editedAt": n.edited_at}),
            );
        }
        for p in self.db.all_plays()? {
            put(
                &mut items,
                "play",
                p.song_id.0,
                json!({"count": p.count, "lastPlayedAt": p.last_played_at}),
            );
        }
        for l in self.db.plain_listens()?.into_iter().filter(|l| !l.song_id.is_local()) {
            let value = json!({"songId": l.song_id.0, "secondsHeard": l.seconds_heard, "skipped": l.skipped});
            put(&mut items, "listen", l.started_at.to_string(), value);
        }
        for h in self.db.all_history()? {
            put(&mut items, "history", h.song_id.0, json!({"playedAt": h.played_at}));
        }
        let cleared: Vec<(String, i64)> = self.db.read(|c| {
            c.prepare("SELECT id, at FROM sync_cleared")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect()
        })?;
        for (id, at) in cleared {
            put(&mut items, "cleared", "listening", json!({"id": id, "at": at}));
        }

        for (song, v) in self.trims.all() {
            if let PrefValue::Str(s) = v {
                put(&mut items, "trim", song, json!(s));
            }
        }
        self.setting_items(&mut items, &before);

        items.retain(|(kind, key), _| !(SONG_KEYED.contains(&kind.as_str()) && key.starts_with(LOCAL_PREFIX)));
        Ok(Library { items, local_counts })
    }

    fn setting_items<'a>(&self, items: &mut Items, before: &impl Fn(&str, &str, &str) -> Option<&'a Value>) {
        let prefs = self.prefs.all();
        let text = |key: &str| match prefs.get(key) {
            Some(PrefValue::Str(s)) => Some(s.as_str()),
            _ => None,
        };
        for key in ["user_name", "user_bio", "user_frame"] {
            if let Some(v) = text(key) {
                put(items, "profile", key, json!(v));
            }
        }
        for line in text("picked_artists").unwrap_or_default().lines() {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() == 3 && !f[0].trim().is_empty() {
                let thumb = Some(f[2]).filter(|t| !t.is_empty());
                let value = json!({"name": f[0], "url": f[1], "thumbnailUrl": thumb});
                put(items, "artist", f[0].trim().to_lowercase(), value);
            }
        }
        let logos = self.paths.artist_logos();
        for line in text("artist_names").unwrap_or_default().lines() {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() == 5 && !f[0].trim().is_empty() {
                let tint = match f[4] {
                    "1" => Some(true),
                    "0" => Some(false),
                    _ => None,
                };
                let logo = picture(&logos, Some(f[3]), is_png, before("artistName", f[0], "logoFile"));
                let value = json!({"show": f[1], "style": f[2], "logoFile": logo, "tint": tint});
                put(items, "artistName", f[0], value);
            }
        }
        if let Some(PrefValue::Set(songs)) = prefs.get("not_suggested") {
            for song in songs {
                put(items, "notSuggested", song, json!(true));
            }
        }
        for o in json_list(prefs.get("add_ons").cloned()) {
            if let (Some(base), Some(name)) = (o["base"].as_str(), o["name"].as_str()) {
                put(items, "addOn", base, json!({"name": name, "base": base}));
            }
        }
        for o in json_list(prefs.get("radio_favourites").cloned()) {
            if let Some(uuid) = o["stationuuid"].as_str().map(String::from) {
                put(items, "station", uuid, o);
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
    }
}
