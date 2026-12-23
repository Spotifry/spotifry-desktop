//! Checks what the other device sent. One bad item refuses the whole message.

use super::{Changes, is_short_song, passes};
use crate::{Result, StoreError, is_path_safe_id};
use serde_json::Value;

enum Field {
    Text,
    MaybeText,
    Int,
    Bool,
    MaybeBool,
    /// A picture hash or null.
    Picture,
}

fn is_hash(s: &str) -> bool {
    is_hex(s, 64)
}

fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_uid(s: &str) -> bool {
    is_hex(s, 32)
}

/// A playlist that has no uid yet, which only an item in `set` can have.
fn is_new(s: &str) -> bool {
    s.strip_prefix("new:")
        .is_some_and(|n| n.parse::<i64>().is_ok_and(|i| i >= 0 && i.to_string() == n))
}

/// Exactly these fields: an unknown one would never equal what this app stores.
fn has_fields(v: &Value, fields: &[(&str, Field)]) -> bool {
    let Some(o) = v.as_object() else {
        return false;
    };
    let known = o.keys().all(|k| fields.iter().any(|(name, _)| name == k));
    known
        && fields.iter().all(|(name, field)| {
            let v = &v[*name];
            match field {
                Field::Text => v.is_string(),
                Field::MaybeText => v.is_string() || v.is_null(),
                Field::Int => v.is_i64(),
                Field::Bool => v.is_boolean(),
                Field::MaybeBool => v.is_boolean() || v.is_null(),
                Field::Picture => v.is_null() || v.as_str().is_some_and(is_hash),
            }
        })
}

/// Android stores these as 32-bit numbers.
fn is_count(v: &Value) -> bool {
    v.as_i64().is_some_and(|n| (0..=i64::from(i32::MAX)).contains(&n))
}

fn is_valid(kind: &str, key: &str, v: &Value) -> bool {
    use Field::*;
    let fields = |fields: &[(&str, Field)]| has_fields(v, fields);
    let shape = match kind {
        "playlist" => fields(&[
            ("name", Text),
            ("createdAt", Int),
            ("nameStyle", MaybeText),
            ("nameShow", MaybeText),
            ("logoTint", Bool),
            ("cover", Picture),
            ("nameLogo", Picture),
        ]),
        "member" => fields(&[("addedAt", Int)]),
        "order" => v
            .as_array()
            .is_some_and(|a| a.iter().all(|s| s.as_str().is_some_and(is_path_safe_id))),
        "saved" => fields(&[("savedAt", Int)]),
        "note" => fields(&[("text", Text), ("editedAt", Int)]),
        "play" => fields(&[("count", Int), ("lastPlayedAt", Int)]) && is_count(&v["count"]),
        "listen" => {
            fields(&[("songId", Text), ("secondsHeard", Int), ("skipped", Bool)]) && is_count(&v["secondsHeard"])
        }
        "history" => fields(&[("playedAt", Int)]),
        "cleared" => fields(&[("id", Text), ("at", Int)]),
        "artist" => {
            fields(&[("name", Text), ("url", Text), ("thumbnailUrl", MaybeText)])
                && v["name"].as_str().is_some_and(|n| !n.trim().is_empty())
        }
        "artistName" => fields(&[
            ("show", MaybeText),
            ("style", Text),
            ("logoFile", Picture),
            ("tint", MaybeBool),
        ]),
        "notSuggested" => *v == true,
        "addOn" => fields(&[("name", Text), ("base", Text)]) && v["base"] == key,
        "station" => v["stationuuid"] == key,
        "lyricsShift" => v.as_i64().is_some_and(|n| i32::try_from(n).is_ok()),
        "trim" | "profile" | "lyricsPick" => v.is_string(),
        _ => false,
    };
    shape && passes(kind, key, v)
}

fn is_key(kind: &str, key: &str, uid: fn(&str) -> bool) -> bool {
    match kind {
        "playlist" | "order" => uid(key),
        "member" => key
            .split_once('/')
            .is_some_and(|(u, song)| uid(u) && is_path_safe_id(song)),
        "saved" | "note" | "trim" | "play" | "history" | "notSuggested" | "lyricsShift" | "lyricsPick" => {
            is_path_safe_id(key)
        }
        "listen" => key.parse::<i64>().is_ok_and(|n| n.to_string() == key),
        "cleared" => key == "listening",
        "profile" => matches!(key, "user_name" | "user_bio" | "user_frame"),
        "artist" | "artistName" => !key.trim().is_empty(),
        "addOn" | "station" => true,
        _ => false,
    }
}

/// Drops song details that are too long: the format never refuses a message for those.
pub(super) fn checked(mut c: Changes) -> Result<Changes> {
    let set_ok = c
        .set
        .iter()
        .all(|((kind, key), v)| is_key(kind, key, |u| is_uid(u) || is_new(u)) && is_valid(kind, key, v));
    let gone_ok = c.gone.iter().all(|(kind, key)| {
        let removable = !matches!(kind.as_str(), "saved" | "play" | "listen" | "history" | "cleared");
        removable && is_key(kind, key, is_uid)
    });
    if !set_ok || !gone_ok || !c.songs.iter().all(|s| is_path_safe_id(&s.id.0)) {
        return Err(StoreError::Sync("the other device sent something this app can't use"));
    }
    c.songs.retain(is_short_song);
    Ok(c)
}
