//! What a sync writes outside the database: settings, trims, the download list, and the stamps that show those files
//! are still the ones the last sync saw.

use super::apply::{Peer, Place, Todo, random_id, same, sync_dir, write_file};
use super::items::line_fields;
use super::merge::{Key, id};
use super::{Items, Op, STAMP};
use crate::{PrefValue, Result, Store, is_plain_file_name};
use model::{add_on_base, station_basics};
use rusqlite::params;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

impl Store {
    /// The copy to compare with, unless a file it covers was lost since.
    pub(super) fn finished_sync(&self, peer: &str, row: &Peer) -> Option<String> {
        let key = format!("{STAMP}{peer}");
        let stamped = |f: &crate::PrefsFile| row.stamp.is_some() && f.get_string(&key) == row.stamp;
        row.sync_id
            .clone()
            .filter(|_| stamped(&self.prefs) && stamped(&self.trims))
    }

    /// Forgets the last sync with `peer`. The stamps come before anything is read, so a file that is lost or restored
    /// at any time from here on lacks its stamp.
    pub(super) fn start_over(&self, peer: &str) -> Result<()> {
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

    /// Writes each record outside the database and deletes it. The caller holds the turn.
    pub(super) fn finish_leftovers(&self) -> Result<()> {
        let rows: Vec<(i64, Vec<u8>)> = self.db.read(|c| {
            c.prepare("SELECT id, CAST(body AS BLOB) FROM sync_todo ORDER BY id")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect()
        })?;
        for (row, body) in rows {
            let todo: Todo = match serde_json::from_slice(&body) {
                Ok(todo) => todo,
                Err(_) => {
                    log::warn!("the last sync's record can't be read, so the next sync starts over");
                    self.set_aside(&body)?;
                    // nothing to write, so only the record goes
                    Todo::default()
                }
            };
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
                self.prefs.update(|map| self.write_settings(map, &settings, &todo))?;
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

    /// Keeps a record that can't be read as a file. What it held is missing here, so every device has to start over, or
    /// it would look like the user's own change.
    fn set_aside(&self, body: &[u8]) -> Result<()> {
        for f in [&self.prefs, &self.trims] {
            f.update(|map| map.retain(|k, _| !k.starts_with(STAMP)))?;
        }
        write_file(&self.paths.root.join(format!("sync_todo_{}.broken", random_id())), body)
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
    fn write_settings(&self, map: &mut BTreeMap<String, PrefValue>, ops: &[&Op], todo: &Todo) {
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
                write_setting(map, op, todo.logos.get(&op.key), todo.from.as_deref());
            }
        }
    }
}

/// A value of another type is one this app can't read, so it stays.
fn put_text(map: &mut BTreeMap<String, PrefValue>, key: &str, new: Option<&Value>) {
    match new.and_then(Value::as_str) {
        Some(s) => _ = map.insert(key.into(), PrefValue::Str(s.into())),
        None => _ = map.remove(key),
    }
}

/// Changes one item. The caller has checked that it still has its old value.
fn write_setting(map: &mut BTreeMap<String, PrefValue>, op: &Op, logo: Option<&String>, from: Option<&str>) {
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
        "artist" => write_line::<3>(
            map,
            "picked_artists",
            |f| f[0].trim().to_lowercase() == key,
            |_| {
                let text = |field: &str| new.map(|v| v[field].as_str().unwrap_or_default());
                Some([text("name")?, text("url")?, text("thumbnailUrl")?].join("\t"))
            },
        ),
        "artistName" => write_line::<5>(
            map,
            "artist_names",
            |f| f[0] == key,
            |stored| {
                let new = new?;
                let hash = |v: Option<&Value>| v.and_then(|v| v["logoFile"].as_str()).map(String::from);
                let file = match hash(Some(new)) {
                    None => "",
                    Some(h) if Some(&h) == hash(op.old.as_ref()).as_ref() => {
                        stored.map_or("", |[_, _, _, file, _]| file)
                    }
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
                // for the Sync page, until the user has seen the add-on
                "from": from,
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
pub(super) fn can_store(map: &BTreeMap<String, PrefValue>, op: &Op) -> bool {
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
        "station" => stored_list(map, "radio_favourites").is_some() && new.is_none_or(|v| station_basics(v).is_some()),
        _ => true,
    }
}

pub(crate) fn stored_list(map: &BTreeMap<String, PrefValue>, setting: &str) -> Option<Vec<Value>> {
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

/// Rewrites, adds or removes one line of `N` fields and leaves the others, also ones that can't be read, exactly as
/// they are.
pub(crate) fn write_line<const N: usize>(
    map: &mut BTreeMap<String, PrefValue>,
    setting: &str,
    is_it: impl Fn(&[String; N]) -> bool,
    line: impl Fn(Option<&[String; N]>) -> Option<String>,
) {
    let stored = match map.get(setting) {
        None => String::new(),
        Some(PrefValue::Str(s)) => s.clone(),
        Some(_) => return,
    };
    let mut lines: Vec<String> = stored.lines().map(String::from).collect();
    let its = |l: &str| line_fields::<N>(l).filter(|f| is_it(f));
    // the first of two lines with one key counts
    let at = lines.iter().enumerate().find_map(|(i, l)| Some((i, its(l)?)));
    let new = line(at.as_ref().map(|(_, fields)| fields));
    match (at, new) {
        (Some((i, _)), Some(l)) => lines[i] = l,
        (None, Some(l)) => lines.push(l),
        (_, None) => lines.retain(|l| its(l).is_none()),
    }
    map.insert(setting.into(), PrefValue::Str(lines.join("\n")));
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
