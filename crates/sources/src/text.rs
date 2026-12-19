//! Title and artist matching: is this result the same recording, and what to search lyrics sites for.

use model::Song;
use regex::{Captures, Regex};
use std::collections::HashSet;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

fn re(p: &str) -> Regex {
    Regex::new(p).expect("fixed pattern")
}

fn re_i(p: &str) -> Regex {
    Regex::new(&format!("(?i){p}")).expect("fixed pattern")
}

const MAX_LENGTH_DIFF_SEC: i64 = 3;

/// Another recording or arrangement. A group with one of these words stays in the title.
static VERSION: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"\b(8d|cover|covers|karaoke|tribute|remix|remixes|instrumental|live|acoustic|unplugged|reprise|lofi|nightcore|slowed|reverb|sped|demo|version|edit|mix|techno|ambient|extended|radio|club|dub|piano|orchestra|orchestral|mashup|bootleg|session|sessions)\b",
    )
});
/// Words on a group that say nothing about the recording.
static EXTRA: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"\b(feat|ft|featuring|with|official|lyric|lyrics|audio|video|mv|hd|hq|visuali[sz]er|remaster|remastered|from)\b",
    )
});
/// Words only about the upload, dropped even next to a version word.
static NOISE: LazyLock<Regex> =
    LazyLock::new(|| re(r"\b(official|lyric|lyrics|audio|video|music|mv|hd|hq|visuali[sz]er)\b"));
static GROUP: LazyLock<Regex> = LazyLock::new(|| re(r"[(\[][^)\]]*[)\]]|\s[-–—|]\s.*$"));
static TRAILING_FEAT_MATCH: LazyLock<Regex> = LazyLock::new(|| re_i(r"\s(feat\.?|ft\.?|featuring)\s.*$"));
static ACCENTS: LazyLock<Regex> = LazyLock::new(|| re("[\u{300}-\u{36f}]+"));
static NOT_WORD: LazyLock<Regex> = LazyLock::new(|| re(r"[^\p{L}\p{M}\p{N}]+"));
static ARTIST_JOINS: LazyLock<Regex> = LazyLock::new(|| re_i(r",|&|/|;|\s(feat\.?|ft\.?|featuring|x|vs\.?|with)\s"));

/// Lowercase, no Latin accents, words and digits only. Indic vowel signs survive.
pub fn plain(s: &str) -> String {
    let nfd: String = s.to_lowercase().nfd().collect();
    let bare = ACCENTS.replace_all(&nfd, "");
    NOT_WORD.replace_all(&bare, " ").trim().to_string()
}

pub fn clean_title(title: &str) -> String {
    let grouped = GROUP.replace_all(title, |m: &Captures| {
        let group = plain(&m[0]);
        if !VERSION.is_match(&group) {
            if EXTRA.is_match(&group) {
                String::new()
            } else {
                m[0].to_string()
            }
        } else {
            // "(Remix / Lyric Video)": the version stays, the video words go
            format!(" {}", NOISE.replace_all(&group, " "))
        }
    });
    plain(&TRAILING_FEAT_MATCH.replace(&grouped, ""))
}

/// Without spaces, so the channel ArijitSinghVEVO is Arijit Singh.
pub fn artist_names(artist: &str) -> HashSet<String> {
    let a = artist.strip_suffix(" - Topic").unwrap_or(artist);
    let a = a.strip_suffix("VEVO").unwrap_or(a);
    ARTIST_JOINS
        .split(a)
        .map(|p| plain(p).replace(' ', ""))
        .filter(|p| !p.is_empty())
        .collect()
}

/// "Artist - Song": the song, when the part before the dash names one of `names`.
fn without_artist<'a>(title: &'a str, names: &HashSet<String>) -> &'a str {
    match title.split_once(" - ") {
        Some((head, rest)) if !head.is_empty() && !artist_names(head).is_disjoint(names) => rest,
        _ => title,
    }
}

/// The title to search other services with: no "Artist - " in front, no extras.
pub fn search_title(song: &Song) -> String {
    clean_title(without_artist(&song.title, &artist_names(&song.artist)))
}

/// Only a sure match: length within 3 s, same cleaned title, an artist in common, and no version word that our title lacks.
pub fn is_same_recording(song: &Song, title: &str, artists: &[String], album: &str, duration_sec: i64) -> bool {
    let ours = i64::from(song.duration_sec);
    if ours <= 0 || (ours - duration_sec).abs() > MAX_LENGTH_DIFF_SEC {
        return false;
    }
    let own_artists = artist_names(&song.artist);
    let theirs: HashSet<String> = artists.iter().flat_map(|a| artist_names(a)).collect();
    let all: HashSet<String> = own_artists.union(&theirs).cloned().collect();
    let own = clean_title(without_artist(&song.title, &all));
    if own.is_empty() || own != clean_title(title) || own_artists.is_disjoint(&theirs) {
        return false;
    }
    let own_versions: HashSet<String> = VERSION
        .find_iter(&plain(&song.title))
        .map(|m| m.as_str().to_string())
        .collect();
    let rest = plain(&format!("{} {album}", artists.join(" ")));
    VERSION.find_iter(&rest).all(|m| own_versions.contains(m.as_str()))
}

static TAGS: LazyLock<Regex> = LazyLock::new(|| re("<[^>]*>"));
static ENTITY: LazyLock<Regex> = LazyLock::new(|| re("&(#[xX][0-9a-fA-F]{1,6}|#[0-9]{1,7}|amp|lt|gt|quot|apos|nbsp);"));

/// Web codes ("&#x27;", "&amp;") turned back into characters, in one pass; unknown ones stay.
pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    ENTITY
        .replace_all(s, |m: &Captures| {
            let e = &m[1];
            match e {
                "amp" => "&".to_string(),
                "lt" => "<".to_string(),
                "gt" => ">".to_string(),
                "quot" => "\"".to_string(),
                "apos" => "'".to_string(),
                "nbsp" => "\u{a0}".to_string(),
                _ => {
                    let code = match e.as_bytes()[1] {
                        b'x' | b'X' => u32::from_str_radix(&e[2..], 16).ok(),
                        _ => e[1..].parse().ok(),
                    };
                    code.filter(|&c| c != 0)
                        .and_then(char::from_u32)
                        .map_or_else(|| m[0].to_string(), String::from)
                }
            }
        })
        .into_owned()
}

/// A source's text without tags and with entities decoded.
pub fn plain_text(s: &str) -> String {
    decode_entities(&TAGS.replace_all(s, ""))
}

/// Lowercase runs of letters and digits, three or longer.
pub fn words(s: &str) -> HashSet<String> {
    let lower = s.to_lowercase();
    lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 3)
        .map(String::from)
        .collect()
}

static SPACES: LazyLock<Regex> = LazyLock::new(|| re(r"\s+"));
static ARTIST_LABEL: LazyLock<Regex> =
    LazyLock::new(|| re_i(r"\s*[-–|]?\s*\b(official(\s+(channel|artist))?|vevo)\s*$"));
static HASHTAGS: LazyLock<Regex> = LazyLock::new(|| re(r"\s#[\p{L}\p{N}_]+"));
static TRAILING_FEAT: LazyLock<Regex> = LazyLock::new(|| re_i(r"\s+(feat|ft|featuring)\.?\s+.*$"));
static TITLE_NOISE: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    vec![
        re_i(r"\s*[(\[]\s*(feat|ft|featuring|with)\b[^)\]]*[)\]]"),
        re_i(
            r"\s*[(\[]\s*(official\s*)?(music\s*)?(video|audio|visuali[sz]er|lyrics?\s*video|lyrics?|m/?v|hd|hq|4k|full\s*song)\s*[)\]]",
        ),
        re_i(r"\s*[(\[]\s*official\s*[)\]]"),
        // everything after a pipe is the uploader's packaging
        re(r"\s*[|｜].*$"),
    ]
});

fn trim_ends(s: &str) -> &str {
    s.trim().trim_end_matches([',', '-', '–', '—']).trim()
}

fn lyric_words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .map(String::from)
        .collect()
}

/// The name a lyrics site has filed a song under: credits and packaging come off, anything naming another recording stays.
pub fn title_for_lyrics(title: &str, artist: &str) -> String {
    let mut name = HASHTAGS.replace_all(title, " ").into_owned();
    for r in TITLE_NOISE.iter() {
        name = r.replace_all(&name, " ").into_owned();
    }
    name = trim_ends(&SPACES.replace_all(&name, " ")).to_string();
    // "Artist - Song" drops the part before the dash only when it names the artist; done before a trailing "feat." is cut
    if let Some(dash) = name.find(" - ").filter(|&d| d > 0) {
        let ours: Vec<String> = lyric_words(artist)
            .into_iter()
            .filter(|w| w.chars().count() >= 3)
            .collect();
        let left = lyric_words(&name[..dash]);
        let right = lyric_words(&name[dash + 3..]);
        if ours.iter().any(|w| left.contains(w)) {
            name = name[dash + 3..].trim().to_string();
        } else if ours.iter().any(|w| right.contains(w)) {
            name = name[..dash].trim().to_string();
        }
    }
    let name = TRAILING_FEAT.replace_all(&name, " ");
    let name = trim_ends(&SPACES.replace_all(&name, " ")).to_string();
    if name.trim().is_empty() {
        title.trim().to_string()
    } else {
        name
    }
}

/// "Artist - Song" from a channel named after neither: the song and the artist as the title gives them.
pub fn artist_in_title(title: &str, artist: &str) -> Option<(String, String)> {
    let name = title_for_lyrics(title, artist);
    let dash = name.find(" - ").filter(|&d| d > 0)?;
    let song = name[dash + 3..].trim();
    (!song.is_empty()).then(|| (song.to_string(), name[..dash].trim().to_string()))
}

/// The artist without channel labels: "Nella Kharisma Official" and "Artist - Topic" become the artist.
pub fn artist_for_lyrics(artist: &str) -> String {
    let a = artist.strip_suffix(" - Topic").unwrap_or(artist);
    let a = ARTIST_LABEL.replace(a, "");
    let a = a.trim();
    if a.is_empty() {
        artist.trim().to_string()
    } else {
        a.to_string()
    }
}

/// Same title after cleaning, allowing two typos, but the numbers must match ("Satru" is not "Satru 2").
pub fn nearly_same_title(a: &str, b: &str) -> bool {
    let keep = |s: &str| -> Vec<char> { s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect() };
    let (x, y) = (keep(a), keep(b));
    let digits = |v: &[char]| -> Vec<char> { v.iter().copied().filter(char::is_ascii_digit).collect() };
    if digits(&x) != digits(&y) {
        return false;
    }
    if x == y {
        return true;
    }
    if x.len().abs_diff(y.len()) > 2 || x.len() < 4 {
        return false;
    }
    let mut row: Vec<usize> = (0..=y.len()).collect();
    for i in 1..=x.len() {
        let mut next = vec![i; y.len() + 1];
        for j in 1..=y.len() {
            next[j] = (row[j] + 1)
                .min(next[j - 1] + 1)
                .min(row[j - 1] + usize::from(x[i - 1] != y[j - 1]));
        }
        row = next;
    }
    row[y.len()] <= 2
}
