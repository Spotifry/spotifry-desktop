//! The music files in a folder, read with their tags into songs for Saved, On this computer.
use crate::source::LOCAL_PREFIX;
use lofty::prelude::*;
use model::{Song, SongId};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::watch;

const AUDIO: [&str; 15] = [
    "mp3", "flac", "m4a", "aac", "ogg", "oga", "opus", "wav", "wma", "aif", "aiff", "ape", "wv", "mka", "alac",
];
const FOLDER_ART: [&str; 4] = ["cover", "folder", "front", "album"];
const ART_WIDTH: u32 = 320;

/// What decides whether an audio file is music: its length, type, place and the flags a system keeps.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioRow {
    pub duration_ms: u64,
    pub mime: Option<String>,
    pub path: Option<String>,
    pub system: bool,
    pub recording: bool,
}

impl AudioRow {
    /// True for clips under 30 seconds, WAV files, recordings and voice notes, and ringtones, notifications and alarms.
    pub fn is_non_music(&self) -> bool {
        let p = self.path.clone().unwrap_or_default().to_lowercase();
        let folder = p.rfind(['/', '\\']).map_or("", |i| &p[..i]);
        let wav = self.mime.as_deref().map(str::to_lowercase);
        self.duration_ms < 30_000
            || self.system
            || self.recording
            || matches!(
                wav.as_deref(),
                Some("audio/x-wav" | "audio/wav" | "audio/wave" | "audio/vnd.wave")
            )
            || p.ends_with(".wav")
            || ["recording", "recorder", "voice"].iter().any(|w| folder.contains(w))
    }
}

/// Up to `max` songs whose name and artist together hold every word of `query`, in list order.
pub fn local_matches(songs: &[Song], query: &str, max: usize) -> Vec<Song> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return Vec::new();
    }
    songs
        .iter()
        .filter(|s| {
            let (t, a) = (s.title.to_lowercase(), s.artist.to_lowercase());
            words.iter().all(|w| t.contains(w) || a.contains(w))
        })
        .take(max)
        .cloned()
        .collect()
}

/// "Artist - Title" from a file name, or just the name as the title. A leading track number is dropped.
pub fn name_parts(name: &str) -> (Option<String>, String) {
    let digits = name.chars().take_while(char::is_ascii_digit).count();
    let rest = &name[digits..];
    let is_sep = |c: char| matches!(c, ' ' | '.' | '_' | '-');
    let clean = if (1..=3).contains(&digits) && rest.starts_with(is_sep) {
        rest.trim_start_matches(is_sep)
    } else {
        name
    }
    .trim();
    match clean.split_once(" - ") {
        Some((a, t)) if !a.trim().is_empty() && !t.trim().is_empty() => {
            (Some(a.trim().to_string()), t.trim().to_string())
        }
        _ => (None, if clean.is_empty() { name } else { clean }.to_string()),
    }
}

/// What one file's tags say, kept with the file's size and time so an unchanged file isn't read again.
#[derive(Debug, Clone, Default)]
struct Tags {
    stamp: String,
    title: Option<String>,
    artist: Option<String>,
    ms: u64,
    art: bool,
}

fn is_audio(p: &Path) -> bool {
    ext(p).is_some_and(|e| AUDIO.contains(&e.as_str()))
}

fn ext(p: &Path) -> Option<String> {
    Some(p.extension()?.to_str()?.to_lowercase())
}

fn read_tags(path: &Path, stamp: String) -> Tags {
    let Ok(file) = lofty::read_from_path(path) else {
        return Tags {
            stamp,
            ..Tags::default()
        };
    };
    let tag = file.primary_tag().or_else(|| file.first_tag());
    let text = |v: Option<std::borrow::Cow<str>>| v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    Tags {
        stamp,
        title: tag.and_then(|t| text(t.title())),
        artist: tag.and_then(|t| text(t.artist())),
        ms: file.properties().duration().as_millis() as u64,
        art: file.tags().iter().any(|t| !t.pictures().is_empty()),
    }
}

fn stamp_of(path: &Path) -> String {
    let Ok(m) = std::fs::metadata(path) else {
        return String::new();
    };
    let ms = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis());
    format!("{}:{ms}", m.len())
}

/// Every audio file under `dir`; each real folder is entered once, so a link back up can't loop.
fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut seen = HashSet::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        if !seen.insert(d.canonicalize().unwrap_or_else(|_| d.clone())) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&d) else { continue };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                if !e.file_name().to_string_lossy().starts_with('.') {
                    stack.push(p);
                }
            } else if is_audio(&p) {
                files.push(p);
            }
        }
    }
    files
}

/// A cover picture lying next to the songs: cover.jpg, folder.png and the like.
fn folder_art(dir: &Path) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && ext(p).is_some_and(|e| matches!(e.as_str(), "jpg" | "jpeg" | "png"))
                && p.file_stem()
                    .is_some_and(|s| FOLDER_ART.contains(&s.to_string_lossy().to_lowercase().as_str()))
        })
        .collect();
    found.sort();
    found.into_iter().next()
}

/// The picture of a file:// cover (an image, or a song with one inside), made 320 wide so a long list stays light.
pub fn art(path: impl AsRef<Path>) -> Option<Vec<u8>> {
    let path = path.as_ref();
    let raw = if is_audio(path) {
        let file = lofty::read_from_path(path).ok()?;
        file.tags()
            .iter()
            .find_map(|t| t.pictures().first().map(|p| p.data().to_vec()))?
    } else {
        std::fs::read(path).ok()?
    };
    let Ok(img) = image::load_from_memory(&raw) else {
        // an image the decoder can't read is handed over as it is
        return (!is_audio(path)).then_some(raw);
    };
    let h = (img.height() as u64 * ART_WIDTH as u64 / img.width().max(1) as u64).max(1) as u32;
    let small = img
        .resize_exact(ART_WIDTH, h, image::imageops::FilterType::Triangle)
        .to_rgb8();
    let mut out = Vec::new();
    small
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Jpeg)
        .ok()?;
    Some(out)
}

type Rows = Vec<(AudioRow, Song)>;

struct Inner {
    cache: PathBuf,
    folder: Mutex<PathBuf>,
    rows: Mutex<Rows>,
    known: Mutex<HashMap<String, Tags>>,
    songs: watch::Sender<Vec<Song>>,
    reading: watch::Sender<bool>,
    hide: watch::Receiver<bool>,
    one_read: tokio::sync::Mutex<()>,
}

impl Inner {
    fn publish(&self) {
        let hide = *self.hide.borrow();
        let songs = self
            .rows
            .lock()
            .unwrap()
            .iter()
            .filter(|(r, _)| !hide || !r.is_non_music())
            .map(|(_, s)| s.clone())
            .collect();
        self.songs.send_replace(songs);
    }

    fn load_cache(&self) {
        let mut known = self.known.lock().unwrap();
        if !known.is_empty() {
            return;
        }
        let Some(Value::Object(o)) = std::fs::read_to_string(&self.cache)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
        else {
            return;
        };
        let s = |t: &Value, k: &str| t[k].as_str().filter(|v| !v.is_empty()).map(String::from);
        for (path, t) in o {
            let Some(stamp) = t["s"].as_str() else { continue };
            let tags = Tags {
                stamp: stamp.into(),
                title: s(&t, "t"),
                artist: s(&t, "a"),
                ms: t["ms"].as_u64().unwrap_or(0),
                art: t["art"].as_bool().unwrap_or(false),
            };
            known.insert(path, tags);
        }
    }

    fn save_cache(&self) {
        let o: Map<String, Value> = self
            .known
            .lock()
            .unwrap()
            .iter()
            .map(|(k, t)| (k.clone(), json!({"s": t.stamp, "t": t.title.clone().unwrap_or_default(), "a": t.artist.clone().unwrap_or_default(), "ms": t.ms, "art": t.art})))
            .collect();
        if let Some(dir) = self.cache.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&self.cache, Value::Object(o).to_string());
    }

    /// Lists the folder and reads the tags of new or changed files, four at a time.
    fn read(&self, dir: &Path) -> Rows {
        self.load_cache();
        let files = walk(dir);
        let next = AtomicUsize::new(0);
        let found: Mutex<Vec<(PathBuf, Tags)>> = Mutex::new(Vec::new());
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    while let Some(f) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let stamp = stamp_of(f);
                        let key = f.to_string_lossy().to_string();
                        // an entry with no length was a failed read: try again
                        let cached = self
                            .known
                            .lock()
                            .unwrap()
                            .get(&key)
                            .filter(|t| t.stamp == stamp && t.ms > 0)
                            .cloned();
                        let tags = cached.unwrap_or_else(|| read_tags(f, stamp));
                        found.lock().unwrap().push((f.clone(), tags));
                    }
                });
            }
        });
        let found = found.into_inner().unwrap();
        *self.known.lock().unwrap() = found
            .iter()
            .map(|(f, t)| (f.to_string_lossy().to_string(), t.clone()))
            .collect();
        self.save_cache();
        let mut rows: Rows = found
            .into_iter()
            .map(|(f, t)| {
                let stem = f
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                let (guess_artist, guess_title) = name_parts(&stem);
                let path = f.to_string_lossy().to_string();
                let cover = f
                    .parent()
                    .and_then(folder_art)
                    .map(|a| format!("file://{}", a.display()))
                    .or_else(|| t.art.then(|| format!("file://{path}")));
                // a computer's .wav files are ordinary music, so the row leaves the extension out
                let row = AudioRow {
                    duration_ms: t.ms,
                    mime: None,
                    path: Some(f.with_extension("").to_string_lossy().to_string()),
                    system: false,
                    recording: false,
                };
                let song = Song {
                    id: SongId(format!("{LOCAL_PREFIX}{path}")),
                    title: t.title.unwrap_or(guess_title),
                    artist: t.artist.or(guess_artist).unwrap_or_else(|| "Unknown artist".into()),
                    duration_sec: (t.ms / 1000) as u32,
                    thumbnail_url: cover,
                    saved_at: None,
                    file_path: None,
                    thumb_path: None,
                    album: None,
                };
                (row, song)
            })
            .collect();
        rows.sort_by_cached_key(|(_, s)| s.title.to_lowercase());
        rows
    }
}

/// The music files in a folder and every folder inside it, A to Z by song name. A song's id is "local:" and the
/// file's path, so it plays straight from the file. Read again when Saved opens and when the folder changes; tags are
/// cached in `music_folder.json`, so a second read only lists the folder.
/// shortcut: no live watching, a file added while the app runs shows when Saved is opened again.
pub struct MusicFolder(Arc<Inner>);

impl MusicFolder {
    /// Must be called inside a tokio runtime: a small task keeps the list in step with the hide setting.
    pub fn new(cache: PathBuf, folder: PathBuf, hide_non_music: watch::Receiver<bool>) -> Self {
        let inner = Arc::new(Inner {
            cache,
            folder: Mutex::new(folder),
            rows: Mutex::new(Vec::new()),
            known: Mutex::new(HashMap::new()),
            songs: watch::channel(Vec::new()).0,
            reading: watch::channel(false).0,
            hide: hide_non_music.clone(),
            one_read: tokio::sync::Mutex::new(()),
        });
        let (weak, mut hide): (Weak<Inner>, _) = (Arc::downgrade(&inner), hide_non_music);
        tokio::spawn(async move {
            while hide.changed().await.is_ok() {
                match weak.upgrade() {
                    Some(i) => i.publish(),
                    None => break,
                }
            }
        });
        Self(inner)
    }

    pub fn folder(&self) -> PathBuf {
        self.0.folder.lock().unwrap().clone()
    }

    /// Takes another folder; the app keeps it with `store::Settings::set_music_folder`. Call `refresh` after.
    pub fn choose(&self, dir: PathBuf) {
        *self.0.folder.lock().unwrap() = dir;
    }

    pub async fn refresh(&self) {
        let _one = self.0.one_read.lock().await;
        self.0.reading.send_replace(true);
        let inner = self.0.clone();
        let dir = self.folder();
        let rows = tokio::task::spawn_blocking(move || inner.read(&dir))
            .await
            .unwrap_or_default();
        *self.0.rows.lock().unwrap() = rows;
        self.0.publish();
        self.0.reading.send_replace(false);
    }

    pub fn songs(&self) -> watch::Receiver<Vec<Song>> {
        self.0.songs.subscribe()
    }

    /// True while a read is running, for the Settings line.
    pub fn reading(&self) -> watch::Receiver<bool> {
        self.0.reading.subscribe()
    }
}
