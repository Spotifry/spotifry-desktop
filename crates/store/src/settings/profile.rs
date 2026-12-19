//! Who the listener is: name, bio, picture, frame, picked artists and how artist names look.

use super::{FrameId, Settings, commit};
use crate::name_look::{NameLook, decode_artist_names, encode_artist_names};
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
    pub fn set_picked_artists(&self, list: &[PickedArtist]) {
        let s = list
            .iter()
            .map(|a| {
                format!(
                    "{}\t{}\t{}",
                    flat(&a.name),
                    flat(&a.url),
                    flat(a.thumbnail_url.as_deref().unwrap_or(""))
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        commit(self.prefs.edit().put_string("picked_artists", Some(&s)));
    }

    pub fn artist_names(&self) -> BTreeMap<String, NameLook> {
        decode_artist_names(self.prefs.get_string("artist_names").as_deref())
    }
    pub fn set_artist_name(&self, key: &str, look: NameLook) {
        let mut m = self.artist_names();
        m.insert(key.to_string(), look);
        commit(
            self.prefs
                .edit()
                .put_string("artist_names", Some(&encode_artist_names(&m))),
        );
    }

    pub fn fanart_key(&self) -> Option<String> {
        self.prefs.get_string("fanart_key")
    }
    pub fn set_fanart_key(&self, k: &str) {
        commit(self.prefs.edit().put_string("fanart_key", Some(k.trim())));
    }
}
