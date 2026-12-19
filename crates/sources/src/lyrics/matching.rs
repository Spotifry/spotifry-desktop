//! Is a lyrics site's search hit the song that is playing? Every pick here is strict: wrong words in time are worse than none.

use super::{Lyrics, from_entry};
use crate::text::{nearly_same_title, plain, title_for_lyrics, words};
use model::Song;
use regex::Regex;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::LazyLock;

fn re(p: &str) -> Regex {
    Regex::new(p).expect("fixed pattern")
}

static ISRC: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-Z]{2}[A-Z0-9]{3}\d{7}$"));
static BRACKETED: LazyLock<Regex> = LazyLock::new(|| re(r"[(\[][^)\]]*[)\]]"));
static BRACKETS: LazyLock<Regex> = LazyLock::new(|| re(r"[(（].*?[)）]"));
static ARTIST_SPLIT: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\s*(?:,|&|;|/|\s+and\s+|\s+x\s+|\s+with\s+|\s+feat\.?\s+|\s+ft\.?\s+)\s*"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| re(r"\s+"));
static TEMPO: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b(slowed|sped\s*up|speed\s*up|nightcore)\b"));
static TEMPO_GROUP: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\s*[(\[][^)\]]*\b(slowed|sped|speed|nightcore)\b[^)\]]*[)\]]"));
static TEMPO_WORDS: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\s*[-–|]?\s*\b(slowed|sped\s*up|speed\s*up|nightcore)\b(\s*(\+|and|&)\s*reverb)?"));

const VERSION_WORDS: [&str; 21] = [
    "live",
    "remix",
    "remixed",
    "mix",
    "acoustic",
    "unplugged",
    "instrumental",
    "karaoke",
    "cappella",
    "acapella",
    "demo",
    "edit",
    "version",
    "cover",
    "sped",
    "slowed",
    "reverb",
    "nightcore",
    "lofi",
    "orchestral",
    "extended",
];

fn items(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str()?.trim().parse().ok())
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

/// A key that is there but unreadable counts as a length that fits nothing.
fn secs(h: &Value, key: &str) -> Option<f64> {
    h.get(key).map(|d| num(d).unwrap_or(f64::NAN))
}

fn gap(sec: f64, duration_sec: i64) -> f64 {
    (sec - duration_sec as f64).abs()
}

fn nearest<'a>(hits: impl Iterator<Item = &'a Value>, dist: impl Fn(&Value) -> f64) -> Option<&'a Value> {
    hits.min_by(|a, b| dist(a).total_cmp(&dist(b)))
}

/// "Song (Live) - 2011 Remaster" gives "song".
fn core_of(t: &str) -> String {
    let outside = BRACKETED.replace_all(t, " ");
    let head = outside.split(" - ").next().unwrap_or("");
    let core = plain(head);
    if core.is_empty() { plain(t) } else { core }
}

fn version_of(t: &str) -> HashSet<String> {
    let groups: Vec<&str> = BRACKETED.find_iter(t).map(|m| m.as_str()).collect();
    let after = t.split_once(" - ").map_or("", |(_, r)| r);
    plain(&format!("{} {after}", groups.join(" ")))
        .split(' ')
        .filter(|w| VERSION_WORDS.contains(w))
        .map(String::from)
        .collect()
}

fn artists_of(a: &str) -> HashSet<String> {
    ARTIST_SPLIT.split(a).map(plain).filter(|p| !p.is_empty()).collect()
}

/// The one test every lyrics source's hit must pass: same title outside its brackets, same version words, a shared
/// artist, length within 3 seconds.
pub fn same_recording(
    hit_title: &str,
    hit_artists: &str,
    hit_sec: Option<f64>,
    title: &str,
    artist: &str,
    duration_sec: i64,
) -> bool {
    let artists = artists_of(artist);
    core_of(hit_title) == core_of(title)
        && version_of(hit_title) == version_of(title)
        && (artists.is_empty() || artists_of(hit_artists).iter().any(|a| artists.contains(a)))
        && hit_sec.is_none_or(|s| duration_sec <= 0 || gap(s, duration_sec) <= 3.0)
}

/// The ISRC (recording code) of the lrc.red hit that is this recording, or None if none is sure to be.
pub fn best_hit(hits: &Value, title: &str, artist: &str, duration_sec: i64) -> Option<String> {
    let found = items(hits).iter().filter(|h| {
        let name = str_of(h, "title");
        !name.is_empty()
            && ISRC.is_match(str_of(h, "isrc"))
            && same_recording(
                name,
                str_of(h, "artist"),
                secs(h, "duration"),
                title,
                artist,
                duration_sec,
            )
    });
    let best = nearest(found, |h| secs(h, "duration").map_or(0.0, |s| gap(s, duration_sec)));
    best.map(|h| str_of(h, "isrc").to_string())
}

/// The id of the NetEase search hit that is this recording (nearest in length), or None. Hits give "name",
/// "artists", "duration" in ms.
pub fn netease_id(hits: &Value, title: &str, artist: &str, duration_sec: i64) -> Option<i64> {
    let found = items(hits).iter().filter(|h| {
        let names: Vec<&str> = items(&h["artists"]).iter().map(|a| str_of(a, "name")).collect();
        let sec = secs(h, "duration").map(|ms| ms / 1000.0);
        same_recording(str_of(h, "name"), &names.join(","), sec, title, artist, duration_sec)
    });
    let best = nearest(found, |h| {
        gap(num(&h["duration"]).unwrap_or(0.0) / 1000.0, duration_sec)
    })?;
    best["id"].as_i64().filter(|&id| id > 0)
}

/// The id of the Deezer search hit that is this recording (nearest in length), or None. Hits give "title",
/// "title_short", "artist.name", "duration" in seconds.
pub fn deezer_id(hits: &Value, title: &str, artist: &str, duration_sec: i64) -> Option<i64> {
    let found = items(hits).iter().filter(|h| {
        let by = str_of(&h["artist"], "name");
        let sec = secs(h, "duration");
        ["title", "title_short"]
            .iter()
            .any(|k| same_recording(str_of(h, k), by, sec, title, artist, duration_sec))
    });
    let best = nearest(found, |h| gap(num(&h["duration"]).unwrap_or(0.0), duration_sec))?;
    best["id"].as_i64().filter(|&id| id > 0)
}

fn same(a: &str, b: &str) -> bool {
    let keep = |s: &str| {
        s.to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
    };
    keep(a) == keep(b)
}

fn without_brackets(s: &str) -> String {
    BRACKETS.replace_all(s, "").into_owned()
}

fn shares_word(ours: &HashSet<String>, theirs: &str) -> bool {
    words(theirs).iter().any(|w| ours.contains(w))
}

/// The file hashes of KuGou song-search hits that are this song (same title, an artist sharing a word, length within
/// 8 s), the nearest first, up to 3.
pub fn kugou_hashes(lists: &Value, title: &str, artist: &str, duration_sec: i64) -> Vec<String> {
    let ours = words(artist);
    let length = |h: &Value| h.get("Duration").and_then(num).unwrap_or(0.0);
    let mut found: Vec<&Value> = items(lists)
        .iter()
        .filter(|h| {
            let ori = str_of(h, "OriSongName");
            let name = if ori.trim().is_empty() {
                str_of(h, "SongName")
            } else {
                ori
            };
            same(&without_brackets(name), &without_brackets(title))
                && shares_word(&ours, str_of(h, "SingerName"))
                && (duration_sec <= 0 || gap(length(h), duration_sec) <= 8.0)
        })
        .collect();
    found.sort_by(|a, b| gap(length(a), duration_sec).total_cmp(&gap(length(b), duration_sec)));
    found
        .into_iter()
        .map(|h| str_of(h, "FileHash"))
        .filter(|h| !h.trim().is_empty())
        .take(3)
        .map(String::from)
        .collect()
}

/// KuGou's lyric-search candidates that are this song (same title, an artist sharing a word, length within 5 s), the
/// nearest in length first, up to 3.
pub fn kugou_pick(candidates: &Value, title: &str, artist: &str, duration_sec: i64) -> Vec<Value> {
    let ours = words(artist);
    let length = |h: &Value| num(&h["duration"]).unwrap_or(0.0) / 1000.0;
    let mut found: Vec<&Value> = items(candidates)
        .iter()
        .filter(|h| {
            same(&without_brackets(str_of(h, "song")), &without_brackets(title))
                && shares_word(&ours, str_of(h, "singer"))
                && (duration_sec <= 0 || gap(length(h), duration_sec) <= 5.0)
        })
        .collect();
    found.sort_by(|a, b| gap(length(a), duration_sec).total_cmp(&gap(length(b), duration_sec)));
    found.into_iter().take(3).cloned().collect()
}

/// Untimed text that is one line said over and over (6+ lines, 90%+ the same) is a bad upload; only trusted for an
/// exact match.
pub fn is_junk(l: &Lyrics) -> bool {
    let Lyrics::Plain(lines) = l else { return false };
    let mut counts = std::collections::HashMap::new();
    for line in lines {
        *counts.entry(line.trim().to_lowercase()).or_insert(0usize) += 1;
    }
    let most = counts.values().max().copied().unwrap_or(0);
    lines.len() >= 6 && most as f64 >= lines.len() as f64 * 0.9
}

fn first_usable(mut hits: Vec<&Value>) -> Option<Lyrics> {
    // stable: timed entries first, the search's own order kept inside each group
    hits.sort_by_key(|h| h["syncedLyrics"].is_null());
    hits.into_iter().find_map(|h| from_entry(h).filter(|l| !is_junk(l)))
}

/// The search hit nearest in length (within 5 s) whose title is ours, spelled a little differently at most: "Satru"
/// must not take "Satru 2" just because the music video is as long as that one.
pub fn pick_closest(results: &Value, duration_sec: i64, title: &str) -> Option<Lyrics> {
    first_usable(
        items(results)
            .iter()
            .filter(|h| {
                let sec = h.get("duration").and_then(num).unwrap_or(0.0);
                gap(sec, duration_sec) <= 5.0 && nearly_same_title(&title_for_lyrics(str_of(h, "trackName"), ""), title)
            })
            .collect(),
    )
}

/// From a title-only search: the same title, a length within 3 s, and an artist sharing a word with `artist`.
pub fn pick_same_title(results: &Value, title: &str, artist: &str, duration_sec: i64) -> Option<Lyrics> {
    let ours = words(artist);
    first_usable(
        items(results)
            .iter()
            .filter(|h| {
                let sec = h.get("duration").and_then(num).unwrap_or(0.0);
                str_of(h, "trackName").trim().to_lowercase() == title.trim().to_lowercase()
                    && gap(sec, duration_sec) <= 3.0
                    && shares_word(&ours, str_of(h, "artistName"))
            })
            .collect(),
    )
}

/// A slowed, sped-up or nightcore upload: the same words at another tempo.
pub fn changed_tempo(song: &Song) -> bool {
    TEMPO.is_match(&format!("{} {}", song.title, song.artist))
}

/// The title without its tempo words: "Cinderella (Slowed + Reverb)" is "Cinderella".
pub fn without_tempo(title: &str) -> String {
    let t = TEMPO_GROUP.replace_all(title, " ");
    let t = TEMPO_WORDS.replace_all(&t, " ");
    let t = SPACES.replace_all(&t, " ");
    t.trim().trim_end_matches(['-', '–', '|']).trim().to_string()
}
