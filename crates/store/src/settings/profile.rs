//! Who the listener is: name, bio, picture, frame, picked artists and how artist names look.

use super::{FrameId, Settings, commit};
use crate::name_look::{NameLook, decode_artist_names, encode_artist_names};
use crate::sync::write_line;
use crate::text::{BIO_MAX, NAME_MAX, clean_name};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickedArtist {
    pub name: String,
    pub url: String,
    pub thumbnail_url: Option<String>,
}

impl PickedArtist {
    /// Same artist, whether picked from the starter list (name only) or from a search.
    pub fn key(&self) -> String {
        self.name.trim().to_lowercase()
    }
}

fn flat(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ")
}

impl Settings {
    pub fn name(&self) -> String {
        self.prefs.get_string("user_name").unwrap_or_default()
    }
    pub fn set_name(&self, n: &str) {
        commit(
            self.prefs
                .edit()
                .put_string("user_name", Some(&clean_name(n, NAME_MAX))),
        );
    }
    pub fn bio(&self) -> String {
        self.prefs.get_string("user_bio").unwrap_or_default()
    }
    pub fn set_bio(&self, b: &str) {
        commit(self.prefs.edit().put_string("user_bio", Some(&clean_name(b, BIO_MAX))));
    }
    pub fn frame(&self) -> FrameId {
        FrameId::from_id(&self.prefs.get_string("user_frame").unwrap_or_default())
    }
    pub fn set_frame(&self, f: FrameId) {
        commit(self.prefs.edit().put_string("user_frame", Some(f.id())));
    }
    pub fn photo(&self) -> Option<String> {
        self.prefs.get_string("user_photo")
    }
    pub fn set_photo(&self, file: Option<&str>) {
        commit(self.prefs.edit().put_string("user_photo", file));
    }
    pub fn banner(&self) -> Option<String> {
        self.prefs.get_string("user_banner")
    }
    pub fn set_banner(&self, file: Option<&str>) {
        commit(self.prefs.edit().put_string("user_banner", file));
    }

    pub fn picked_artists(&self) -> Vec<PickedArtist> {
        self.prefs
            .get_string("picked_artists")
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.split('\t').collect();
                (f.len() == 3 && !f[0].trim().is_empty()).then(|| PickedArtist {
                    name: f[0].to_string(),
                    url: f[1].to_string(),
                    thumbnail_url: Some(f[2]).filter(|t| !t.is_empty()).map(String::from),
                })
            })
            .collect()
    }
    /// Applies the edit that turned `before` into `after`, and leaves artists a sync added or removed meanwhile.
    pub fn change_picked_artists(&self, before: &[PickedArtist], after: &[PickedArtist]) {
        let missing_in = |list: &[PickedArtist], a: &PickedArtist| list.iter().all(|x| x.key() != a.key());
        self.update(|map| {
            let mut line = |a: &PickedArtist, new: Option<String>| {
                write_line::<3>(
                    map,
                    "picked_artists",
                    |f| f[0].trim().to_lowercase() == a.key(),
                    |stored| {
                        new.as_ref()
                            .map(|new| stored.map_or_else(|| new.clone(), |s| s.join("\t")))
                    },
                );
            };
            for a in before.iter().filter(|a| missing_in(after, a)) {
                line(a, None);
            }
            for a in after.iter().filter(|a| missing_in(before, a)) {
                let thumb = a.thumbnail_url.as_deref().unwrap_or("");
                line(a, Some([&a.name, &a.url, thumb].map(flat).join("\t")));
            }
        });
    }

    pub fn artist_names(&self) -> BTreeMap<String, NameLook> {
        decode_artist_names(self.prefs.get_string("artist_names").as_deref())
    }
    pub fn set_artist_name(&self, key: &str, look: NameLook) {
        let line = encode_artist_names(&[(key.to_string(), look)].into());
        let stored_key = line.split('\t').next().unwrap_or_default();
        self.update(|map| write_line::<5>(map, "artist_names", |f| f[0] == stored_key, |_| Some(line.clone())));
    }

    pub fn fanart_key(&self) -> Option<String> {
        self.prefs.get_string("fanart_key")
    }
    pub fn set_fanart_key(&self, k: &str) {
        commit(self.prefs.edit().put_string("fanart_key", Some(k.trim())));
    }
}
