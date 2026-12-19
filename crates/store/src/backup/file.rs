//! `backup.json` plus pictures in a zip, in the layout the phone writes and reads.

use crate::{
    PrefValue, Result, StoreError, clean_note,
    db::{HistoryEntry, Listen, PlayCount, SongNote, is_path_safe_id},
};
use model::{Song, SongId};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::io::{Read, Seek, Write};

/// The newest file layout this app reads.
pub const BACKUP_FORMAT: i64 = 1;
pub const MAX_JSON_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_COVER_BYTES: usize = 4 * 1024 * 1024;
pub const NOT_A_BACKUP: &str = "This file is damaged or isn't a Spotifry backup. Nothing was changed.";
pub const NEWER_BACKUP: &str = "This backup was made by a newer Spotifry. Update the app, then try again.";
const ENTRY: &str = "backup.json";
const COVERS: &str = "covers/";
const NAME_LOGOS: &str = "name_logos/";
const ARTIST_LOGOS: &str = "artist_logos/";

#[derive(Debug, Clone, PartialEq)]
pub struct BackupPlaylistSong {
    pub song_id: String,
    pub added_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BackupPlaylist {
    pub name: String,
    pub created_at: i64,
    pub order: Option<String>,
    pub songs: Vec<BackupPlaylistSong>,
    /// A JPEG.
    pub cover: Option<Vec<u8>>,
    pub name_style: Option<String>,
    pub name_show: Option<String>,
    pub logo_tint: bool,
    /// A PNG.
    pub name_logo: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct BackupFile {
    pub app_version: String,
    pub created_at: i64,
    pub songs: Vec<Song>,
    pub playlists: Vec<BackupPlaylist>,
    pub history: Vec<HistoryEntry>,
    pub plays: Vec<PlayCount>,
    pub listens: Vec<Listen>,
    pub settings: BTreeMap<String, PrefValue>,
    pub trims: BTreeMap<String, String>,
    pub notes: Vec<SongNote>,
    /// Favourite artists' own logos (PNGs) by file name.
    pub artist_logos: BTreeMap<String, Vec<u8>>,
}

fn bad() -> StoreError {
    StoreError::Backup(NOT_A_BACKUP.into())
}

pub fn is_png(b: &[u8]) -> bool {
    b.len() > 8 && b.starts_with(&[0x89, 0x50, 0x4E, 0x47])
}

pub fn is_jpeg(b: &[u8]) -> bool {
    b.len() > 3 && b.starts_with(&[0xFF, 0xD8, 0xFF])
}

/// A plain file name, so a crafted backup can't write outside the logos folder.
pub fn is_plain_file_name(n: &str) -> bool {
    !n.trim().is_empty() && !n.contains(['/', '\\']) && n != "." && n != ".."
}

pub fn backup_file_name(today: jiff::civil::Date) -> String {
    format!("spotifry-backup-{today}.zip")
}

fn cover_entry(i: usize) -> String {
    format!("{COVERS}{i}.jpg")
}

fn name_logo_entry(i: usize) -> String {
    format!("{NAME_LOGOS}{i}.png")
}

impl BackupFile {
    /// "12 playlists, 340 songs, 5 trims", plus the add-ons it brings, named before a restore.
    pub fn summary(&self) -> String {
        let plural = |n: usize, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
        let counts = format!(
            "{}, {}, {}",
            plural(self.playlists.len(), "playlist"),
            plural(self.songs.len(), "song"),
            plural(self.trims.len(), "trim")
        );
        let Some(PrefValue::Str(raw)) = self.settings.get("add_ons") else {
            return counts;
        };
        let Ok(Value::Array(list)) = serde_json::from_str::<Value>(raw) else {
            return counts;
        };
        let names: Vec<String> = list
            .iter()
            .filter_map(Value::as_object)
            .map(|o| {
                let name = o.get("name").and_then(Value::as_str).unwrap_or("").trim();
                let name = if name.is_empty() { "unnamed" } else { name };
                match o.get("base").and_then(Value::as_str).and_then(host_of) {
                    Some(h) => format!("{name} ({h})"),
                    None => name.to_string(),
                }
            })
            .collect();
        match names.len() {
            0 => counts,
            1 => format!("{counts}, and this add-on: {}", names[0]),
            _ => format!("{counts}, and these add-ons: {}", names.join(", ")),
        }
    }

    pub fn encode(&self) -> String {
        let playlists: Vec<Value> = self
            .playlists
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let mut o = Map::new();
                o.insert("name".into(), json!(p.name));
                o.insert("createdAt".into(), json!(p.created_at));
                o.insert("order".into(), json!(p.order));
                if p.cover.is_some() {
                    o.insert("cover".into(), json!(cover_entry(i)));
                }
                o.insert("nameStyle".into(), json!(p.name_style));
                o.insert("nameShow".into(), json!(p.name_show));
                o.insert("logoTint".into(), json!(p.logo_tint));
                if p.name_logo.is_some() {
                    o.insert("nameLogo".into(), json!(name_logo_entry(i)));
                }
                let songs: Vec<Value> = p
                    .songs
                    .iter()
                    .map(|s| json!({"songId": s.song_id, "addedAt": s.added_at}))
                    .collect();
                o.insert("songs".into(), Value::Array(songs));
                Value::Object(o)
            })
            .collect();
        // `Raw` values (kinds this app can't read) never go into a backup.
        let settings: Map<String, Value> = self
            .settings
            .iter()
            .filter(|(_, v)| !matches!(v, PrefValue::Raw(_)))
            .map(|(k, v)| (k.clone(), pref_json(v)))
            .collect();
        json!({
            "format": BACKUP_FORMAT,
            "appVersion": self.app_version,
            "createdAt": self.created_at,
            "songs": self.songs.iter().map(|s| json!({
                "id": s.id.0, "title": s.title, "artist": s.artist, "durationSec": s.duration_sec,
                "thumbnailUrl": s.thumbnail_url, "savedAt": s.saved_at,
            })).collect::<Vec<_>>(),
            "playlists": playlists,
            "history": self.history.iter().map(|h| json!({"songId": h.song_id.0, "playedAt": h.played_at})).collect::<Vec<_>>(),
            "plays": self.plays.iter().map(|p| json!({"songId": p.song_id.0, "count": p.count, "lastPlayedAt": p.last_played_at})).collect::<Vec<_>>(),
            "listens": self.listens.iter().map(|l| json!({
                "startedAt": l.started_at, "songId": l.song_id.0, "secondsHeard": l.seconds_heard, "skipped": l.skipped,
            })).collect::<Vec<_>>(),
            "settings": settings,
            "trims": self.trims,
            "notes": self.notes.iter().map(|n| json!({"songId": n.song_id.0, "text": n.text, "editedAt": n.edited_at})).collect::<Vec<_>>(),
            "artistLogos": self.artist_logos.keys().collect::<Vec<_>>(),
        })
        .to_string()
    }
}

fn pref_json(v: &PrefValue) -> Value {
    let value = match v {
        PrefValue::Bool(b) => json!(b),
        PrefValue::Int(i) => json!(i),
        PrefValue::Long(l) => json!(l),
        PrefValue::Float(f) => json!(f64::from(*f)),
        PrefValue::Str(s) => json!(s),
        PrefValue::Set(s) => json!(s),
        PrefValue::Raw(r) => return r.clone(),
    };
    json!({"type": v.type_name(), "value": value})
}

fn pref_from(o: &Value) -> Option<PrefValue> {
    let v = o.get("value")?;
    Some(match o.get("type")?.as_str()? {
        "boolean" => PrefValue::Bool(v.as_bool()?),
        "int" => PrefValue::Int(i32::try_from(v.as_i64()?).ok()?),
        "long" => PrefValue::Long(v.as_i64()?),
        "float" => PrefValue::Float(v.as_f64()? as f32),
        "string" => PrefValue::Str(v.as_str()?.to_string()),
        "set" => PrefValue::Set(
            v.as_array()?
                .iter()
                .map(|s| s.as_str().map(String::from))
                .collect::<Option<_>>()?,
        ),
        _ => return None, // a type from a newer app
    })
}

/// The host of `http(s)://host[:port]/...`, if there is one.
fn host_of(url: &str) -> Option<&str> {
    let rest = url.split_once("://")?.1;
    let auth = rest.split(['/', '?', '#']).next()?;
    let auth = auth.rsplit('@').next()?;
    let host = if auth.starts_with('[') {
        auth
    } else {
        auth.split(':').next()?
    };
    (!host.is_empty()).then_some(host)
}

// Readers in the style of org.json's opt*: a missing or wrongly typed field gets its default.
fn opt_str(o: &Value, k: &str) -> String {
    o.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

fn opt_str_or_none(o: &Value, k: &str) -> Option<String> {
    o.get(k).and_then(Value::as_str).map(String::from)
}

fn opt_i64(o: &Value, k: &str) -> i64 {
    o.get(k)
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
        .unwrap_or(0)
}

fn req_str(o: &Value, k: &str) -> Result<String> {
    o.get(k).and_then(Value::as_str).map(String::from).ok_or_else(bad)
}

fn req_i64(o: &Value, k: &str) -> Result<i64> {
    o.get(k).and_then(Value::as_i64).ok_or_else(bad)
}

fn list<T>(o: &Value, k: &str, item: impl Fn(&Value) -> Result<T>) -> Result<Vec<T>> {
    match o.get(k) {
        None | Some(Value::Null) => Ok(vec![]),
        Some(Value::Array(a)) => a.iter().map(item).collect(),
        Some(_) => Err(bad()),
    }
}

/// Reads the JSON; anything malformed is `NOT_A_BACKUP`. `files` are the pictures in the zip by entry name.
pub fn decode_backup(text: &str, files: &BTreeMap<String, Vec<u8>>) -> Result<BackupFile> {
    let o: Value = serde_json::from_str(text).map_err(|_| bad())?;
    if !o.is_object() {
        return Err(bad());
    }
    let format = o.get("format").ok_or_else(bad)?.as_i64().ok_or_else(bad)?;
    if format > BACKUP_FORMAT {
        return Err(StoreError::Backup(NEWER_BACKUP.into()));
    }
    let picture = |p: &Value, k: &str, ok: fn(&[u8]) -> bool| {
        p.get(k)
            .and_then(Value::as_str)
            .and_then(|n| files.get(n))
            .filter(|b| ok(b))
            .cloned()
    };
    let settings = match o.get("settings") {
        Some(Value::Object(m)) => m
            .iter()
            .filter_map(|(k, v)| pref_from(v).map(|v| (k.clone(), v)))
            .collect(),
        _ => BTreeMap::new(),
    };
    let trims = match o.get("trims") {
        Some(Value::Object(m)) => m
            .iter()
            .map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string())).ok_or_else(bad))
            .collect::<Result<_>>()?,
        _ => BTreeMap::new(),
    };
    let artist_logos = match o.get("artistLogos") {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(Value::as_str)
            .filter(|n| is_plain_file_name(n))
            .filter_map(|n| {
                files
                    .get(&format!("{ARTIST_LOGOS}{n}"))
                    .filter(|b| is_png(b))
                    .map(|b| (n.to_string(), b.clone()))
            })
            .collect(),
        _ => BTreeMap::new(),
    };
    Ok(BackupFile {
        app_version: opt_str(&o, "appVersion"),
        created_at: opt_i64(&o, "createdAt"),
        songs: list(&o, "songs", |s| {
            let id = req_str(s, "id")?;
            // the id becomes a file name when the song is downloaded again
            if !is_path_safe_id(&id) {
                return Err(bad());
            }
            Ok(Song {
                id: SongId(id),
                title: opt_str(s, "title"),
                artist: opt_str(s, "artist"),
                duration_sec: u32::try_from(opt_i64(s, "durationSec")).unwrap_or(0),
                thumbnail_url: opt_str_or_none(s, "thumbnailUrl"),
                saved_at: s.get("savedAt").and_then(Value::as_i64),
                file_path: None,
                thumb_path: None,
                album: None,
            })
        })?,
        playlists: list(&o, "playlists", |p| {
            Ok(BackupPlaylist {
                name: req_str(p, "name")?,
                created_at: opt_i64(p, "createdAt"),
                order: opt_str_or_none(p, "order"),
                songs: list(p, "songs", |s| {
                    Ok(BackupPlaylistSong {
                        song_id: req_str(s, "songId")?,
                        added_at: opt_i64(s, "addedAt"),
                    })
                })?,
                cover: picture(p, "cover", is_jpeg),
                name_style: opt_str_or_none(p, "nameStyle"),
                name_show: opt_str_or_none(p, "nameShow"),
                logo_tint: p.get("logoTint").and_then(Value::as_bool).unwrap_or(true),
                name_logo: picture(p, "nameLogo", is_png),
            })
        })?,
        history: list(&o, "history", |h| {
            Ok(HistoryEntry {
                song_id: SongId(req_str(h, "songId")?),
                played_at: req_i64(h, "playedAt")?,
            })
        })?,
        plays: list(&o, "plays", |p| {
            Ok(PlayCount {
                song_id: SongId(req_str(p, "songId")?),
                count: u32::try_from(req_i64(p, "count")?).map_err(|_| bad())?,
                last_played_at: req_i64(p, "lastPlayedAt")?,
            })
        })?,
        listens: list(&o, "listens", |l| {
            Ok(Listen {
                started_at: req_i64(l, "startedAt")?,
                song_id: SongId(req_str(l, "songId")?),
                seconds_heard: u32::try_from(opt_i64(l, "secondsHeard")).unwrap_or(0),
                skipped: l.get("skipped").and_then(Value::as_bool).unwrap_or(false),
            })
        })?,
        settings,
        trims,
        // cleaned again: the file may have been edited by hand
        notes: list(&o, "notes", |n| {
            Ok(SongNote {
                song_id: SongId(req_str(n, "songId")?),
                text: clean_note(&opt_str(n, "text")),
                edited_at: opt_i64(n, "editedAt"),
            })
        })?
        .into_iter()
        .filter(|n| !n.text.is_empty())
        .collect(),
        artist_logos,
    })
}

/// `backup.json` first, then the pictures; deflated, no zip64.
pub fn write_backup(backup: &BackupFile, out: impl Write + Seek) -> Result<()> {
    let zip_err = |e: zip::result::ZipError| StoreError::Io(std::io::Error::other(e));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(false);
    let mut zip = zip::ZipWriter::new(out);
    let mut put = |name: &str, bytes: &[u8]| -> Result<()> {
        zip.start_file(name, opts).map_err(zip_err)?;
        zip.write_all(bytes)?;
        Ok(())
    };
    put(ENTRY, backup.encode().as_bytes())?;
    for (i, p) in backup.playlists.iter().enumerate() {
        if let Some(b) = &p.cover {
            put(&cover_entry(i), b)?;
        }
        if let Some(b) = &p.name_logo {
            put(&name_logo_entry(i), b)?;
        }
    }
    for (n, b) in &backup.artist_logos {
        put(&format!("{ARTIST_LOGOS}{n}"), b)?;
    }
    zip.finish().map_err(zip_err)?;
    Ok(())
}

/// The backup in a zip; `Backup(..)` with a message to show for anything else. Changes nothing.
pub fn read_backup(input: impl Read + Seek) -> Result<BackupFile> {
    let mut zip = zip::ZipArchive::new(input).map_err(|_| bad())?;
    let mut text: Option<Vec<u8>> = None;
    let mut files = BTreeMap::new();
    let mut picture_bytes = 0usize;
    for i in 0..zip.len() {
        let Ok(entry) = zip.by_index(i) else { continue };
        let name = entry.name().to_string();
        if name == ENTRY && text.is_none() {
            let mut buf = Vec::new();
            entry
                .take(MAX_JSON_BYTES as u64 + 1)
                .read_to_end(&mut buf)
                .map_err(|_| bad())?;
            text = Some(buf);
        } else if [COVERS, NAME_LOGOS, ARTIST_LOGOS].iter().any(|p| name.starts_with(p))
            && picture_bytes < MAX_JSON_BYTES
        {
            let mut buf = Vec::new();
            if entry.take(MAX_COVER_BYTES as u64 + 1).read_to_end(&mut buf).is_ok() && buf.len() <= MAX_COVER_BYTES {
                picture_bytes += buf.len();
                files.insert(name, buf);
            }
        }
    }
    let text = text.filter(|t| t.len() <= MAX_JSON_BYTES).ok_or_else(bad)?;
    decode_backup(std::str::from_utf8(&text).map_err(|_| bad())?, &files)
}
