//! DASH playlists from add-ons: read the best audio track, and join the parts of a fragmented MP4 that holds FLAC into a
//! plain FLAC file (saved, or streamed for playing without saving).

use super::addon::{is_home_host, is_safe_add_on_link};
use crate::http::{net_error, status_error};
use crate::{Http, SourceError};
use bytes::Bytes;
use futures_util::StreamExt;
use futures_util::stream::{BoxStream, unfold};
use regex::Regex;
use reqwest::Url;
use roxmltree::Node;
use std::io::{self, Write};
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

const MAX_PLAYLIST_BYTES: u64 = 4_000_000;
const MAX_PART_BYTES: u64 = 32_000_000;
/// A playlist of a song has a few hundred parts; this stops a stranger's playlist from filling the memory.
const MAX_PARTS: usize = 100_000;

/// The audio track of a DASH playlist: its codec, bits per second, and the links of its parts in play order, the start part first.
#[derive(Clone, Debug, PartialEq)]
pub struct DashTrack {
    pub codecs: String,
    pub bandwidth: u64,
    pub parts: Vec<String>,
}

impl DashTrack {
    /// Only FLAC is taken: its parts turn into a plain FLAC file; ALAC would need another file format.
    pub fn is_flac(&self) -> bool {
        self.codecs.eq_ignore_ascii_case("flac")
    }
}

fn attr<'a>(n: Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.attribute(name).filter(|v| !v.is_empty())
}

fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    children(n, name).next()
}

fn children<'a, 'i>(n: Node<'a, 'i>, name: &str) -> impl Iterator<Item = Node<'a, 'i>> {
    let name = name.to_string();
    n.children()
        .filter(move |c| c.is_element() && c.tag_name().name() == name)
}

/// Reads a static DASH playlist fetched from `url`: the best audio track, with its parts from a SegmentTemplate with a
/// SegmentTimeline, or a SegmentList. None for anything else (a live playlist, a template with a fixed part length, one
/// file with byte ranges): those are no match, so they never reach a save.
pub fn parse_dash(xml: &str, url: &str) -> Option<DashTrack> {
    // roxmltree refuses a DOCTYPE: the playlist comes from a stranger's server, so no entities
    let doc = roxmltree::Document::parse(xml).ok()?;
    let mpd = doc.root_element();
    if mpd.tag_name().name() != "MPD" || attr(mpd, "type") == Some("dynamic") {
        return None;
    }
    let period = child(mpd, "Period")?;
    let mut best: Option<(Node, Node)> = None;
    for set in children(period, "AdaptationSet") {
        for rep in children(set, "Representation") {
            let mime = attr(rep, "mimeType")
                .or_else(|| attr(set, "mimeType"))
                .or_else(|| attr(set, "contentType"))
                .unwrap_or("audio");
            let bw = |n: Node| attr(n, "bandwidth").and_then(|b| b.parse::<i64>().ok()).unwrap_or(0);
            if mime.starts_with("audio") && best.is_none_or(|(_, b)| bw(rep) > bw(b)) {
                best = Some((set, rep));
            }
        }
    }
    let (set, rep) = best?;
    let page = Url::parse(url).ok()?;
    let mut base = page.clone();
    for e in [mpd, period, set, rep] {
        if let Some(b) = child(e, "BaseURL")
            .map(|b| b.text().unwrap_or("").trim())
            .filter(|b| !b.is_empty())
        {
            base = base.join(b).ok()?;
        }
    }
    let id = attr(rep, "id").unwrap_or("");
    let bandwidth = attr(rep, "bandwidth").and_then(|b| b.parse::<i64>().ok()).unwrap_or(0);
    let template = child(rep, "SegmentTemplate").or_else(|| child(set, "SegmentTemplate"));
    let list = child(rep, "SegmentList").or_else(|| child(set, "SegmentList"));
    let mut parts: Vec<String> = Vec::new();
    if let Some(template) = template {
        let media = attr(template, "media")?;
        // shortcut: a template with a fixed part length needs the playlist's length; add it when an add-on sends one
        let timeline = child(template, "SegmentTimeline")?;
        let mut n: i64 = attr(template, "startNumber").and_then(|v| v.parse().ok()).unwrap_or(1);
        let mut t: i64 = 0;
        parts.extend(attr(template, "initialization").map(|i| fill(i, id, bandwidth, n, t)));
        for s in children(timeline, "S") {
            if let Some(v) = attr(s, "t").and_then(|v| v.parse().ok()) {
                t = v;
            }
            let d: i64 = attr(s, "d")?.parse().ok()?;
            let r: i64 = attr(s, "r").and_then(|v| v.parse().ok()).unwrap_or(0);
            if !(0..=100_000).contains(&r) {
                return None; // -1 is "until the end", which needs the length too
            }
            for _ in 0..=r {
                parts.push(fill(media, id, bandwidth, n, t));
                n = n.saturating_add(1);
                t = t.saturating_add(d);
                if parts.len() > MAX_PARTS {
                    return None;
                }
            }
        }
    } else {
        let list = list?;
        parts.extend(
            child(list, "Initialization")
                .and_then(|i| attr(i, "sourceURL"))
                .map(str::to_string),
        );
        for s in children(list, "SegmentURL") {
            parts.push(attr(s, "media")?.to_string());
        }
    }
    if parts.is_empty() || parts.len() > MAX_PARTS {
        return None;
    }
    // only web links: never file:// or content://; plain http, or home-network parts, only when the playlist itself is on the home network
    let home = is_home_host(page.host_str().unwrap_or(""));
    let links = parts.iter().map(|p| base.join(p).ok()).collect::<Option<Vec<Url>>>()?;
    if links
        .iter()
        .any(|l| l.host_str().is_none_or(str::is_empty) || !is_safe_add_on_link(Some(l.scheme()), l.host_str(), home))
    {
        return None;
    }
    Some(DashTrack {
        codecs: attr(rep, "codecs")
            .or_else(|| attr(set, "codecs"))
            .unwrap_or("")
            .to_string(),
        bandwidth: bandwidth.max(0) as u64,
        parts: links.into_iter().map(String::from).collect(),
    })
}

/// A part's link from its template: `$Number$`, `$Time$` (with an optional `%05d` width), `$RepresentationID$`, `$Bandwidth$`, `$$`.
fn fill(template: &str, id: &str, bandwidth: i64, number: i64, time: i64) -> String {
    static TOKEN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\$(RepresentationID|Bandwidth|Number|Time)(?:%0(\d+)d)?\$|\$\$").unwrap());
    TOKEN
        .replace_all(template, |m: &regex::Captures| {
            let width = m
                .get(2)
                .and_then(|w| w.as_str().parse::<usize>().ok())
                .unwrap_or(0)
                .min(64);
            match m.get(1).map(|g| g.as_str()) {
                Some("RepresentationID") => id.to_string(),
                Some("Bandwidth") => bandwidth.to_string(),
                Some("Number") => format!("{number:0width$}"),
                Some("Time") => format!("{time:0width$}"),
                _ => "$".to_string(),
            }
        })
        .into_owned()
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

fn be32(b: &[u8], at: usize) -> u64 {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]) as u64
}

/// Walks the boxes of one part: `moov` gives the FLAC header, each `mdat` its frames, both handed to `emit` in order.
fn walk(part: &[u8], started: &mut bool, mut emit: impl FnMut(&[u8]) -> io::Result<()>) -> io::Result<()> {
    let mut at = 0usize;
    while at < part.len() {
        let left = part.len() - at;
        if left < 8 {
            return Err(bad("a part ends mid-box"));
        }
        let mut size = be32(part, at);
        let mut head = 8u64;
        if size == 1 {
            if left < 16 {
                return Err(bad("a part ends mid-box"));
            }
            size = (be32(part, at + 8) << 32) | be32(part, at + 12);
            head = 16;
        } else if size == 0 {
            size = left as u64;
        }
        if size < head || size > left as u64 {
            return Err(bad("a part ends mid-box"));
        }
        let (size, head) = (size as usize, head as usize);
        match &part[at + 4..at + 8] {
            b"moov" => {
                emit(&flac_header(&part[..at + size], at)?)?;
                *started = true;
            }
            b"mdat" => {
                if !*started {
                    return Err(bad("audio before the FLAC header"));
                }
                emit(&part[at + head..at + size])?;
            }
            _ => {}
        }
        at += size;
    }
    Ok(())
}

/// "fLaC" and the metadata blocks from the `dfLa` box (after its version and flags), which starts with STREAMINFO.
/// `b` ends where the `moov` box does.
fn flac_header(b: &[u8], from: usize) -> io::Result<Vec<u8>> {
    let to = b.len();
    let mut i = from;
    while i + 8 <= to {
        if &b[i..i + 4] == b"dfLa" && i >= from + 4 {
            let end = (i - 4) as u64 + be32(b, i - 4);
            if end >= (i + 9) as u64 && end <= to as u64 && be32(b, i + 4) == 0 && b[i + 8] & 0x7f == 0 {
                return Ok([b"fLaC", &b[i + 8..end as usize]].concat());
            }
        }
        i += 1;
    }
    Err(bad("the copy isn't FLAC"))
}

/// Turns the parts of a fragmented MP4 that holds FLAC into a plain FLAC file: the FLAC header kept in the start part
/// (its `dfLa` box), then the FLAC frames of every part (their `mdat` boxes), unchanged. A plain FLAC file can be jumped
/// around in by every player, which a fragmented MP4 without an index can't.
pub struct FlacFromMp4<W: Write> {
    out: W,
    started: bool,
}

impl<W: Write> FlacFromMp4<W> {
    pub fn new(out: W) -> Self {
        Self { out, started: false }
    }

    pub fn started(&self) -> bool {
        self.started
    }

    pub fn add(&mut self, part: &[u8]) -> io::Result<()> {
        let out = &mut self.out;
        walk(part, &mut self.started, |b| out.write_all(b))
    }
}

/// Removes the file unless told to keep it, so a failure, or a cancel that drops the future, leaves nothing half written.
struct DropFile<'a>(&'a Path, bool);

impl Drop for DropFile<'_> {
    fn drop(&mut self) {
        if !self.1 {
            let _ = std::fs::remove_file(self.0);
        }
    }
}

fn io_err(e: io::Error) -> SourceError {
    SourceError::Parse(e.to_string())
}

async fn get(http: &Http, link: &str) -> reqwest::Result<reqwest::Response> {
    http.client()
        .get(link)
        .header("User-Agent", http.app_agent())
        .send()
        .await
}

async fn playlist(http: &Http, url: &str) -> crate::Result<DashTrack> {
    let host = Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(String::from))
        .unwrap_or_default();
    let r = get(http, url).await.map_err(|e| net_error(&e, &host))?;
    if !r.status().is_success() {
        return Err(status_error(r.status().as_u16(), &host));
    }
    let text = Http::text_capped(r, MAX_PLAYLIST_BYTES).await?;
    let track = parse_dash(&text, url).ok_or_else(|| SourceError::NoAudio("a DASH playlist this can't read".into()))?;
    if !track.is_flac() {
        return Err(SourceError::NoAudio(format!("the copy is {}, not FLAC", track.codecs)));
    }
    Ok(track)
}

async fn fetch_part_once(http: &Http, link: &str) -> crate::Result<Vec<u8>> {
    let host = Url::parse(link)
        .ok()
        .and_then(|u| u.host_str().map(String::from))
        .unwrap_or_default();
    let r = get(http, link).await.map_err(|e| net_error(&e, &host))?;
    if !r.status().is_success() {
        return Err(status_error(r.status().as_u16(), &host));
    }
    Http::bytes_capped(r, MAX_PART_BYTES).await
}

/// A whole part in memory, asked again once after a second, so a part cut short is never half written.
async fn fetch_part(http: &Http, link: &str) -> crate::Result<Vec<u8>> {
    match fetch_part_once(http, link).await {
        Ok(b) => Ok(b),
        Err(_) => {
            tokio::time::sleep(Duration::from_secs(1)).await;
            fetch_part_once(http, link).await
        }
    }
}

/// Saves the FLAC in the DASH playlist at `url` to `file`: the playlist, then each part in order (a failed part is
/// asked once more), joined by [`FlacFromMp4`]. Waits between parts while `may_go` is false. On any failure, or a cancel,
/// the file is gone.
pub async fn save_dash(
    http: &Http,
    url: &str,
    file: &Path,
    may_go: &(dyn Fn() -> bool + Sync),
    progress: &(dyn Fn(f32) + Sync),
) -> crate::Result<()> {
    let mut guard = DropFile(file, false);
    let track = playlist(http, url).await?;
    let mut flac = FlacFromMp4::new(std::io::BufWriter::new(std::fs::File::create(file).map_err(io_err)?));
    for (i, link) in track.parts.iter().enumerate() {
        while !may_go() {
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        let bytes = fetch_part(http, link).await?;
        flac.add(&bytes).map_err(io_err)?;
        progress((i + 1) as f32 / track.parts.len() as f32);
    }
    if !flac.started() {
        return Err(SourceError::NoAudio("the copy isn't FLAC".into()));
    }
    flac.out.flush().map_err(io_err)?;
    guard.1 = true;
    Ok(())
}

struct Walk {
    http: Http,
    url: String,
    parts: Option<std::vec::IntoIter<String>>,
    started: bool,
}

/// The same walk as [`save_dash`], yielding each part's FLAC bytes as they arrive, for playing without saving.
/// The first error ends the stream.
pub fn flac_stream(http: &Http, url: &str) -> BoxStream<'static, io::Result<Bytes>> {
    let start = Some(Walk {
        http: http.clone(),
        url: url.to_string(),
        parts: None,
        started: false,
    });
    unfold(start, |state| async move {
        let mut w = state?;
        let fail = |e: SourceError| Some((Err(io::Error::other(e.to_string())), None));
        if w.parts.is_none() {
            match playlist(&w.http, &w.url).await {
                Ok(t) => w.parts = Some(t.parts.into_iter()),
                Err(e) => return fail(e),
            }
        }
        loop {
            let Some(link) = w.parts.as_mut().and_then(Iterator::next) else {
                return if w.started {
                    None
                } else {
                    fail(SourceError::NoAudio("the copy isn't FLAC".into()))
                };
            };
            let part = match fetch_part(&w.http, &link).await {
                Ok(p) => p,
                Err(e) => return fail(e),
            };
            let mut out = Vec::new();
            if let Err(e) = walk(&part, &mut w.started, |b| {
                out.extend_from_slice(b);
                Ok(())
            }) {
                return Some((Err(e), None));
            }
            if !out.is_empty() {
                return Some((Ok(Bytes::from(out)), Some(w)));
            }
        }
    })
    .boxed()
}
