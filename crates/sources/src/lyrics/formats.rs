//! Readers for every lyrics format the sites send.

use super::{LRCLIB, LyricLine, LyricWord, Lyrics};
use crate::text::decode_entities;
use base64::Engine;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use regex::Regex;
use serde_json::Value;
use std::io::Read;
use std::sync::LazyLock;

macro_rules! re {
    ($p:expr) => {{
        static R: LazyLock<Regex> = LazyLock::new(|| Regex::new($p).unwrap());
        &*R
    }};
}

fn num(s: &str) -> Option<i64> {
    s.parse().ok()
}

/// "27.39" seconds as milliseconds.
fn secs_ms(s: &str) -> Option<i64> {
    s.parse::<f64>().ok().map(|f| (f * 1000.0) as i64)
}

fn sorted(mut lines: Vec<LyricLine>) -> Vec<LyricLine> {
    lines.sort_by_key(|l| l.at_ms);
    lines
}

/// A JSON number as a whole, the way a lenient reader gives it; None when absent.
fn long(v: &Value, key: &str) -> Option<i64> {
    let n = v.get(key)?;
    n.as_i64().or_else(|| n.as_f64().map(|f| f as i64))
}

/// A JSON string, or a number written out; empty when absent.
fn text(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// "[01:23.45] words" lines; lines with no words are dropped.
pub fn parse_lrc(text: &str) -> Vec<LyricLine> {
    let line = re!(r"^\[(\d+):(\d+(?:\.\d+)?)\]\s*(.*)$");
    sorted(
        text.lines()
            .filter_map(|src| {
                let m = line.captures(src.trim())?;
                let words = m[3].trim();
                if words.is_empty() {
                    return None;
                }
                Some(LyricLine::line(num(&m[1])? * 60_000 + secs_ms(&m[2])?, words))
            })
            .collect(),
    )
}

/// "1:02.345", "62.345" or "1:01:02.3" to milliseconds.
pub fn clock(t: &str) -> Option<i64> {
    let mut acc = 0.0;
    for part in t.split(':') {
        acc = acc * 60.0 + part.parse::<f64>().ok()?;
    }
    Some((acc * 1000.0) as i64)
}

fn attr(attrs: &str, name: &str) -> Option<String> {
    let r = match name {
        "begin" => re!(r#"\bbegin="([^"]*)""#),
        _ => re!(r#"\bend="([^"]*)""#),
    };
    r.captures(attrs).map(|m| m[1].to_string())
}

/// Apple Music's lyrics format (TTML): a `<p>` per line with its start, and inside it a `<span>` per word (or per
/// syllable: spans with no space between are one word, "good" + "bye"). Background singing is left out.
pub fn parse_ttml(ttml: &str) -> Vec<LyricLine> {
    let Some(body) = ttml.split_once("<body").map(|x| x.1).filter(|b| !b.is_empty()) else {
        return Vec::new();
    };
    let body =
        re!(r#"<span[^>]*ttm:role="x-(?:bg|translation|roman)[^"]*"[^>]*>(?:\s*<span[^>]*>[^<]*</span>)*[^<]*</span>"#)
            .replace_all(body, "");
    let lines = re!(r"(?s)<p\b([^>]*)>(.*?)</p>")
        .captures_iter(&body)
        .filter_map(|p| {
            let at = clock(&attr(&p[1], "begin")?)?;
            let inner = &p[2];
            let words: Vec<LyricWord> = re!(r"<span\b([^>]*)>([^<]*)</span>(\s*)")
                .captures_iter(inner)
                .filter_map(|s| {
                    let start = clock(&attr(&s[1], "begin")?)?;
                    let end = attr(&s[1], "end").and_then(|e| clock(&e)).unwrap_or(start);
                    let gap = if s[3].is_empty() { "" } else { " " };
                    Some(LyricWord {
                        start_ms: start,
                        end_ms: end,
                        text: decode_entities(&s[2]) + gap,
                    })
                })
                .collect();
            let line = if words.is_empty() {
                decode_entities(&re!(r"<[^>]+>").replace_all(inner, ""))
            } else {
                words.iter().map(|w| w.text.as_str()).collect()
            };
            let line = line.trim();
            (!line.is_empty()).then(|| LyricLine {
                at_ms: at,
                text: line.to_string(),
                words,
            })
        })
        .collect();
    sorted(lines)
}

/// QQ Music's karaoke format, inside an XML wrapper: "[lineStartMs,lengthMs]word (startMs,lengthMs)word (...)".
/// Each word keeps the space after it. Credit lines ("Composed by：…") and the title line are dropped. If the entry
/// has plain "[mm:ss.xx]" lines instead, those are used, timed by line.
pub fn parse_qrc(raw: &str) -> Vec<LyricLine> {
    // the lyrics may hold bare quote marks ("stay with me"), so the text runs to the tag's end, not the first quote
    let body = re!(r#"(?s)LyricContent="(.*?)"\s*/>"#)
        .captures(raw)
        .map_or_else(|| raw.to_string(), |m| decode_entities(&m[1]));
    let lines = sorted(
        body.lines()
            .filter_map(|src| {
                let m = re!(r"^\[(\d+),(\d+)\](.*)$").captures(src.trim())?;
                let words: Vec<LyricWord> = re!(r"([^()]*)\((\d+),(\d+)\)")
                    .captures_iter(&m[3])
                    .filter(|w| !w[1].is_empty())
                    .filter_map(|w| {
                        let at = num(&w[2])?;
                        Some(LyricWord {
                            start_ms: at,
                            end_ms: at + num(&w[3])?,
                            text: w[1].to_string(),
                        })
                    })
                    .collect();
                let line: String = words.iter().map(|w| w.text.as_str()).collect();
                let line = line.trim();
                if line.is_empty() || line.contains('：') || (&m[1] == "0" && line.contains(" - ")) {
                    return None;
                }
                Some(LyricLine {
                    at_ms: num(&m[1])?.min(words[0].start_ms),
                    text: line.to_string(),
                    words,
                })
            })
            .collect(),
    );
    if lines.is_empty() { parse_lrc(&body) } else { lines }
}

/// Lastwave's lines: "start", "end", "text", and "words" (each "text" keeps its space, "end" may be missing: then it
/// ends where the next word starts). Background singing ("isBg") is left out, as from the other sources.
pub fn lastwave_lines(lines: &Value) -> Vec<LyricLine> {
    let out = lines
        .as_array()
        .into_iter()
        .flatten()
        .filter(|l| l["isBg"] != true && !text(l, "text").trim().is_empty())
        .map(|l| {
            let ws: Vec<&Value> = l["words"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|w| !text(w, "text").is_empty())
                .collect();
            let start = long(l, "start").unwrap_or(0);
            let line_end = long(l, "end").unwrap_or(start);
            let words: Vec<LyricWord> = ws
                .iter()
                .enumerate()
                .map(|(n, w)| {
                    let at = long(w, "start").unwrap_or(0);
                    let next = ws.get(n + 1).map_or(line_end, |x| long(x, "start").unwrap_or(0));
                    LyricWord {
                        start_ms: at,
                        end_ms: at.max(long(w, "end").unwrap_or(next)),
                        text: text(w, "text"),
                    }
                })
                .collect();
            LyricLine {
                at_ms: start.min(words.first().map_or(i64::MAX, |w| w.start_ms)),
                text: text(l, "text").trim().to_string(),
                words,
            }
        })
        .collect();
    sorted(out)
}

/// The timed lines of a Unison entry, or None when it is empty or plain text.
pub fn unison_lines(text: &str, format: &str, sync_type: &str) -> Option<Vec<LyricLine>> {
    if text.trim().is_empty() || sync_type.eq_ignore_ascii_case("plain") {
        return None;
    }
    let lines = if format.eq_ignore_ascii_case("ttml") {
        parse_ttml(text)
    } else {
        parse_lrc(text)
    };
    (!lines.is_empty()).then_some(lines)
}

/// The first value under `key` anywhere in `v`.
fn find_key<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(o) => o.get(key).or_else(|| o.values().find_map(|x| find_key(x, key))),
        Value::Array(a) => a.iter().find_map(|x| find_key(x, key)),
        _ => None,
    }
}

/// The timed lines of YouTube Music's Android lyrics answer, or None when it has none.
pub fn youtube_timed(json: &str) -> Option<Vec<LyricLine>> {
    let json: Value = serde_json::from_str(json).ok()?;
    let lines: Vec<LyricLine> = find_key(&json, "timedLyricsData")?
        .as_array()?
        .iter()
        .filter_map(|l| {
            let at = text(&l["cueRange"], "startTimeMilliseconds").parse().ok()?;
            Some(LyricLine::line(at, text(l, "lyricLine")))
        })
        .collect();
    (!lines.is_empty()).then_some(lines)
}

/// The words of YouTube Music's web lyrics page, without the "Source:" line, or None.
pub fn youtube_plain(json: &str) -> Option<Vec<String>> {
    let json: Value = serde_json::from_str(json).ok()?;
    let shelf = find_key(&json, "musicDescriptionShelfRenderer").filter(|s| s.is_object())?;
    let all: String = shelf["description"]["runs"]
        .as_array()?
        .iter()
        .map(|r| text(r, "text"))
        .collect();
    // a trailing newline keeps its empty last line, as the app on the phone does
    let lines: Vec<String> = all
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
        .map(String::from)
        .collect();
    lines.iter().any(|l| !l.trim().is_empty()).then_some(lines)
}

/// The timed lines of a SimpMusic entry list's best entry: nearest in length, within 3 s.
pub fn simpmusic_lines(entries: &Value, duration_sec: i64) -> Option<Vec<LyricLine>> {
    let mut near: Vec<(f64, &Value)> = entries
        .as_array()?
        .iter()
        .filter_map(|e| {
            let d = e.get("durationSeconds").and_then(Value::as_f64);
            if duration_sec > 0 && d.is_some_and(|d| (d - duration_sec as f64).abs() > 3.0) {
                return None;
            }
            Some(((d.unwrap_or(0.0) - duration_sec as f64).abs(), e))
        })
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    near.into_iter()
        .find_map(|(_, e)| Some(parse_rich_sync(&text(e, "richSyncLyrics"))).filter(|l| !l.is_empty()))
}

/// SimpMusic's word format, one line each: "[00:27.39] <00:27.39>I <00:27.54>been <00:27.74>tryna <00:28.07>call".
/// A word ends where the next begins (the last, at the next line). Tags like {agent:v1} and {bg} are left out.
pub fn parse_rich_sync(raw: &str) -> Vec<LyricLine> {
    let mut timed: Vec<(i64, Vec<(i64, String)>)> = raw
        .lines()
        .filter_map(|src| {
            let m = re!(r"^\[(\d+):(\d+(?:\.\d+)?)\]\s*(.*)$").captures(src.trim())?;
            let line = num(&m[1])? * 60_000 + secs_ms(&m[2])?;
            let rest = re!(r"\{[^}]*\}").replace_all(&m[3], "");
            let mut words: Vec<(i64, String)> = Vec::new();
            for w in re!(r"<(\d+):(\d+(?:\.\d+)?)>([^<]*)").captures_iter(&rest) {
                let t = &w[3];
                if t.trim().is_empty() {
                    // some entries give a space as its own blank tag between two words: it belongs to the word before it
                    if let Some(last) = words.last_mut().filter(|l| !l.1.ends_with(' ')) {
                        last.1.push(' ');
                    }
                } else {
                    words.push((num(&w[1])? * 60_000 + secs_ms(&w[2])?, t.to_string()));
                }
            }
            (!words.is_empty()).then_some((line, words))
        })
        .collect();
    timed.sort_by_key(|t| t.0);
    (0..timed.len())
        .map(|i| {
            let (line, words) = &timed[i];
            let last_end = timed.get(i + 1).map_or(words[words.len() - 1].0 + 1_000, |n| n.0);
            let ws: Vec<LyricWord> = words
                .iter()
                .enumerate()
                .map(|(n, (at, t))| {
                    let end = words.get(n + 1).map_or(last_end, |w| w.0);
                    LyricWord {
                        start_ms: *at,
                        end_ms: (*at).max(end),
                        text: t.clone(),
                    }
                })
                .collect();
            let joined: String = ws.iter().map(|w| w.text.as_str()).collect();
            LyricLine {
                at_ms: (*line).min(ws[0].start_ms),
                text: joined.trim().to_string(),
                words: ws,
            }
        })
        .collect()
}

/// NetEase's word format, one line each: "[lineStartMs,lengthMs](wordStartMs,wordLengthMs,0)word (..." Credit lines at
/// the top ("作词 : …", "Lyrics by: …") are dropped; lines that are not in this format (metadata) are skipped.
pub fn parse_yrc(raw: &str) -> Vec<LyricLine> {
    let lines = sorted(
        raw.lines()
            .filter_map(|src| {
                let m = re!(r"^\[(\d+),(\d+)\](.*)$").captures(src.trim())?;
                let words: Vec<LyricWord> = re!(r"\((\d+),(\d+),\d+\)([^()]*)")
                    .captures_iter(&m[3])
                    .filter(|w| !w[3].trim().is_empty())
                    .filter_map(|w| {
                        let at = num(&w[1])?;
                        Some(LyricWord {
                            start_ms: at,
                            end_ms: at + num(&w[2])?,
                            text: w[3].to_string(),
                        })
                    })
                    .collect();
                let line: String = words.iter().map(|w| w.text.as_str()).collect();
                let line = line.trim();
                (!line.is_empty()).then(|| LyricLine {
                    at_ms: num(&m[1]).unwrap_or(0).min(words[0].start_ms),
                    text: line.to_string(),
                    words,
                })
            })
            .collect(),
    );
    let credits = lines
        .iter()
        .take_while(|l| l.text.contains(':') || l.text.contains('：'))
        .count();
    lines.into_iter().skip(credits).collect()
}

/// Deezer's lines of bare words: the words keep their timing and get their spaces back. A song whose lyrics run well
/// past its length is another version, so it is dropped.
pub fn deezer_lines(lines: &Value, duration_sec: i64) -> Vec<LyricLine> {
    let out = sorted(
        lines
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|l| {
                let raw: Vec<&Value> = l["words"]
                    .as_array()?
                    .iter()
                    .filter(|w| !text(w, "word").trim().is_empty())
                    .collect();
                if raw.is_empty() {
                    return None;
                }
                let words: Vec<LyricWord> = raw
                    .iter()
                    .enumerate()
                    .map(|(n, w)| {
                        let t = text(w, "word").trim().to_string();
                        let spaced = raw
                            .get(n + 1)
                            .is_some_and(|x| space_between(&t, text(x, "word").trim()));
                        LyricWord {
                            start_ms: long(w, "start").unwrap_or(0),
                            end_ms: long(w, "end").unwrap_or(0),
                            text: if spaced { format!("{t} ") } else { t },
                        }
                    })
                    .collect();
                Some(LyricLine {
                    at_ms: words[0].start_ms,
                    text: words.iter().map(|w| w.text.as_str()).collect(),
                    words,
                })
            })
            .collect(),
    );
    let last = out.iter().flat_map(|l| l.words.iter().map(|w| w.end_ms)).max();
    match last {
        Some(last) if !(duration_sec > 0 && last > duration_sec * 1000 + 3_000) => out,
        _ => Vec::new(),
    }
}

/// Written without spaces between words: Han, Kana, Thai.
fn no_space_script(c: char) -> bool {
    matches!(c as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2EBEF | 0x3005 | 0x3007
        | 0x3041..=0x3096 | 0x309D..=0x309F | 0x30A1..=0x30FA | 0x30FD..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9D
        | 0x0E01..=0x0E3A | 0x0E40..=0x0E5B)
}

/// A space between two bare words, except before closing punctuation and between letters of scripts written without spaces.
pub fn space_between(prev: &str, next: &str) -> bool {
    let (Some(p), Some(n)) = (prev.chars().last(), next.chars().next()) else {
        return false;
    };
    if ",.!?;:)]}…%。，！？、；：）」』".contains(n) || "([{「『".contains(p) {
        return false;
    }
    !(no_space_script(p) && no_space_script(n))
}

/// KuGou's karaoke file: "krc1", then XOR with a fixed key, then zlib.
pub fn decode_krc(base64: &str) -> Option<String> {
    const KEY: [u8; 16] = [
        0x40, 0x47, 0x61, 0x77, 0x5e, 0x32, 0x74, 0x47, 0x51, 0x36, 0x31, 0x2d, 0xce, 0xd2, 0x6e, 0x69,
    ];
    const MIME: GeneralPurpose = GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_padding_mode(DecodePaddingMode::Indifferent)
            .with_decode_allow_trailing_bits(true),
    );
    // like a MIME reader: line breaks and stray characters are skipped
    let clean: String = base64
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/'))
        .collect();
    let raw = MIME.decode(clean).ok()?;
    let packed: Vec<u8> = raw.get(4..)?.iter().enumerate().map(|(i, b)| b ^ KEY[i % 16]).collect();
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(packed.as_slice())
        .read_to_end(&mut out)
        .ok()?;
    let s = String::from_utf8_lossy(&out);
    Some(s.strip_prefix('\u{FEFF}').unwrap_or(&s).to_string())
}

/// "[lineStart,lineLength]<offset,length,0>word<…>" lines as timed words; the title card and credit lines it opens with are dropped.
pub fn parse_krc(text: &str) -> Option<Vec<LyricLine>> {
    let lines = sorted(
        text.lines()
            .filter_map(|src| {
                let m = re!(r"^\[(\d+),(\d+)\](.*)$").captures(src.trim())?;
                let start = num(&m[1])?;
                let words: Vec<LyricWord> = re!(r"<(\d+),(\d+),\d+>([^<]*)")
                    .captures_iter(&m[3])
                    .filter(|w| !w[3].is_empty())
                    .filter_map(|w| {
                        let at = start + num(&w[1])?;
                        Some(LyricWord {
                            start_ms: at,
                            end_ms: at + num(&w[2])?,
                            text: w[3].to_string(),
                        })
                    })
                    .collect();
                let line: String = words.iter().map(|w| w.text.as_str()).collect();
                let line = line.trim();
                (!line.is_empty()).then(|| LyricLine {
                    at_ms: start,
                    text: line.to_string(),
                    words,
                })
            })
            .collect(),
    );
    let lines: Vec<LyricLine> = lines
        .into_iter()
        .skip_while(|l| l.text.contains(" - ") && l.at_ms < 3_000)
        .filter(|l| !l.text.contains('：'))
        .collect();
    (!lines.is_empty()).then_some(lines)
}

/// Lyrics whose own "[ti:…]" title names another edition ("(Live)", "(Remix)"…) than the song's.
pub fn other_edition(lrc: &str, title: &str) -> bool {
    let Some(ti) = re!(r"\[ti:([^\]]*)\]").captures(lrc) else {
        return false;
    };
    let title = title.to_lowercase();
    re!(r"(?i)\b(live|remix|acoustic|instrumental|sped up|slowed|radio edit|single version|karaoke|demo)\b")
        .find_iter(&ti[1])
        .any(|e| !title.contains(&e.as_str().to_lowercase()))
}

/// KuGou's file as lyric lines: the "Title - Artist" and "Lyricist: …" lines it opens and closes with are dropped (they
/// carry real times and would be sung), and a file that is only its "pure music" notice is no lyrics.
pub fn kugou_lines(lrc: &str) -> Option<Vec<LyricLine>> {
    let credit = |l: &LyricLine| re!(r"^.{1,20}[:：]\s*\S").is_match(&l.text);
    let mut lines: Vec<LyricLine> = parse_lrc(lrc)
        .into_iter()
        .skip_while(|l| credit(l) || (l.text.contains(" - ") && l.at_ms < 1_000))
        .collect();
    while lines.last().is_some_and(credit) {
        lines.pop();
    }
    let notice = re!(r"纯音乐.*欣赏");
    (!lines.is_empty() && !lines.iter().all(|l| notice.is_match(&l.text))).then_some(lines)
}

/// An LRCLIB-shaped entry: timed when it has synced lines, else its plain lines; None for an instrumental or an empty one.
pub fn from_entry(o: &Value) -> Option<Lyrics> {
    if o["instrumental"] == true {
        return None;
    }
    let lines = parse_lrc(&text(o, "syncedLyrics"));
    if !lines.is_empty() {
        return Some(Lyrics::Timed {
            lines,
            from: LRCLIB.to_string(),
        });
    }
    let plain: Vec<String> = text(o, "plainLyrics")
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    (!plain.is_empty()).then_some(Lyrics::Plain(plain))
}
