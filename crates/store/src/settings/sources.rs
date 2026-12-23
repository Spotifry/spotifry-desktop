//! Lossless sources, add-ons and lyrics. The add-on and order values are JSON text that
//! this crate keeps exactly as written; the sources module parses and writes them.

use super::{Settings, commit};
use crate::PrefValue;
use std::collections::{BTreeMap, BTreeSet};

const LYRICS_SHIFT: &str = "lyrics_shift_";
const LYRICS_PICK: &str = "lyrics_pick_";
const LYRICS_SHIFT_MAX: i32 = 5_000;

macro_rules! raw {
    ($get:ident, $set:ident, $key:literal) => {
        pub fn $get(&self) -> Option<String> {
            self.prefs.get_string($key)
        }
        pub fn $set(&self, json: &str) {
            commit(self.prefs.edit().put_string($key, Some(json)));
        }
    };
}

impl Settings {
    pub fn monochrome(&self) -> bool {
        self.prefs.get_bool("monochrome", false)
    }
    pub fn set_monochrome(&self, on: bool) {
        commit(self.prefs.edit().put_bool("monochrome", on));
    }
    pub fn jiosaavn(&self) -> bool {
        self.prefs.get_bool("jiosaavn", false)
    }
    pub fn set_jiosaavn(&self, on: bool) {
        commit(self.prefs.edit().put_bool("jiosaavn", on));
    }
    pub fn add_ons_raw(&self) -> Option<String> {
        self.prefs.get_string("add_ons")
    }
    /// The one way to edit the list: a copy read earlier would undo what a sync wrote since.
    pub fn change_add_ons(&self, change: impl FnOnce(&mut Vec<serde_json::Value>)) {
        self.prefs.change_list("add_ons", change);
    }
    raw!(add_on_names_raw, set_add_on_names_raw, "add_on_names");
    raw!(lossless_order_raw, set_lossless_order_raw, "lossless_order");

    /// Lyrics sources the listener turned off; all on unless listed.
    pub fn lyrics_off(&self) -> BTreeSet<String> {
        self.prefs
            .get_string("lyrics_off")
            .unwrap_or_default()
            .split(',')
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect()
    }
    pub fn set_lyrics_source(&self, name: &str, on: bool) {
        let mut off = self.lyrics_off();
        if on {
            off.remove(name);
        } else {
            off.insert(name.to_string());
        }
        let joined = off.into_iter().collect::<Vec<_>>().join(",");
        commit(self.prefs.edit().put_string("lyrics_off", Some(&joined)));
    }

    /// Lyrics sources in the order the listener put them; empty until they move one.
    pub fn lyrics_order(&self) -> Vec<String> {
        let raw = self.prefs.get_string("lyrics_order").unwrap_or_default();
        raw.split(',').filter(|s| !s.is_empty()).map(String::from).collect()
    }
    pub fn set_lyrics_order(&self, names: &[&str]) {
        commit(self.prefs.edit().put_string("lyrics_order", Some(&names.join(","))));
    }

    /// By song id: milliseconds the lyrics run earlier (negative: later). Songs on time are not kept.
    pub fn lyrics_shifts(&self) -> BTreeMap<String, i32> {
        self.prefs
            .all()
            .into_iter()
            .filter_map(|(k, v)| match (k.strip_prefix(LYRICS_SHIFT), v) {
                (Some(id), PrefValue::Int(ms)) => Some((id.to_string(), ms)),
                _ => None,
            })
            .collect()
    }
    /// Kept within 5000 either way; 0 forgets the song.
    pub fn set_lyrics_shift(&self, song_id: &str, ms: i32) {
        let key = format!("{LYRICS_SHIFT}{song_id}");
        let ms = ms.clamp(-LYRICS_SHIFT_MAX, LYRICS_SHIFT_MAX);
        let e = self.prefs.edit();
        commit(if ms == 0 { e.remove(&key) } else { e.put_int(&key, ms) });
    }

    pub fn lyrics_picks(&self) -> BTreeMap<String, String> {
        self.prefs
            .all()
            .into_iter()
            .filter_map(|(k, v)| match (k.strip_prefix(LYRICS_PICK), v) {
                (Some(id), PrefValue::Str(s)) => Some((id.to_string(), s)),
                _ => None,
            })
            .collect()
    }
    pub fn set_lyrics_pick(&self, song_id: &str, source: Option<&str>) {
        let key = format!("{LYRICS_PICK}{song_id}");
        commit(self.prefs.edit().put_string(&key, source));
    }
}
