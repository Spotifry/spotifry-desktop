//! AutoEq headphone measurements (MIT, https://github.com/jaakkopasanen/AutoEq), read from its GitHub files: no key, no
//! account. The list is kept on disk and fetched again after a week, so search works offline once it has been loaded.
use crate::http::{Http, net_error, status_error};
use crate::{Result, SourceError};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

pub const AUTOEQ_BASE: &str = "https://raw.githubusercontent.com/jaakkopasanen/AutoEq/master/results";
const WEEK: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// The list is under 1 MB and a measurement under 100 KB.
const MAX_BYTES: u64 = 4_000_000;

/// One measured result: a headphone as one reviewer measured it, `path` being its folder in AutoEq's results.
#[derive(Clone, Debug, PartialEq)]
pub struct AutoEqEntry {
    pub name: String,
    pub source: String,
    pub rig: Option<String>,
    pub path: String,
}

impl AutoEqEntry {
    pub fn source_label(&self) -> String {
        match &self.rig {
            Some(r) => format!("{} \u{b7} {r}", self.source),
            None => self.source.clone(),
        }
    }
}

/// A headphone's measured response (`raw`) and the curve it should have (`target`), in dB at `hz`.
#[derive(Clone, Debug, PartialEq)]
pub struct AutoEqCurve {
    pub hz: Vec<f64>,
    pub raw: Vec<f64>,
    pub target: Vec<f64>,
}

pub struct AutoEqSource {
    http: Http,
    dir: PathBuf,
    base: String,
    min_entries: usize,
}

impl AutoEqSource {
    /// A list with fewer than `min_entries` results counts as damaged: the real one has thousands.
    pub fn new(http: Http, dir: PathBuf, base: String, min_entries: usize) -> Self {
        AutoEqSource {
            http,
            dir,
            base,
            min_entries,
        }
    }

    /// All results. Err when there is no connection and no usable saved list.
    pub async fn index(&self) -> Result<Vec<AutoEqEntry>> {
        let file = self.dir.join("INDEX.md");
        let saved = std::fs::read_to_string(&file)
            .ok()
            .map(|t| parse_autoeq_index(&t))
            .filter(|l| l.len() >= self.min_entries);
        if let Some(list) = &saved {
            let age = std::fs::metadata(&file)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| SystemTime::now().duration_since(t).ok());
            if age.is_some_and(|a| a < WEEK) {
                return Ok(list.clone());
            }
        }
        let fetched = async {
            let text = self.get(&format!("{}/INDEX.md", self.base)).await?;
            let fresh = parse_autoeq_index(&text);
            if fresh.len() < self.min_entries {
                return Err(SourceError::Parse("The headphone list came back damaged".into()));
            }
            // written beside the file and moved over it; a failed save only costs the offline copy
            let _ = std::fs::create_dir_all(&self.dir).and_then(|_| {
                let part = self.dir.join("INDEX.md.part");
                std::fs::write(&part, &text)?;
                std::fs::rename(&part, &file)
            });
            Ok(fresh)
        }
        .await;
        match (fetched, saved) {
            (Ok(f), _) => Ok(f),
            (Err(_), Some(s)) => Ok(s),
            (Err(e), None) => Err(e),
        }
    }

    /// The measurement of one result.
    pub async fn curve(&self, e: &AutoEqEntry) -> Result<AutoEqCurve> {
        let last = e.path.rsplit('/').next().unwrap_or(&e.path);
        let mut url = reqwest::Url::parse(&self.base)
            .map_err(|_| SourceError::Parse("the AutoEq address is not valid".into()))?;
        {
            let mut seg = url
                .path_segments_mut()
                .map_err(|_| SourceError::Parse("the AutoEq address is not valid".into()))?;
            seg.pop_if_empty()
                .extend(e.path.split('/'))
                .push(&format!("{last}.csv"));
        }
        parse_autoeq_csv(&self.get(url.as_str()).await?)
    }

    async fn get(&self, url: &str) -> Result<String> {
        let host = reqwest::Url::parse(url)
            .ok()
            .and_then(|u| u.host_str().map(String::from))
            .unwrap_or_else(|| "AutoEq".into());
        let resp = self
            .http
            .client()
            .get(url)
            .header("User-Agent", self.http.app_agent())
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .map_err(|e| net_error(&e, &host))?;
        let code = resp.status().as_u16();
        if code == 404 {
            return Err(SourceError::Parse(format!("AutoEq has no file at {url}")));
        }
        if !resp.status().is_success() {
            return Err(status_error(code, "AutoEq"));
        }
        Http::text_capped(resp, MAX_BYTES).await
    }
}

/// Every result in AutoEq's INDEX.md: one line each, `- [name](./source/rig/name) by source on rig`. The name can hold
/// brackets. Results by crinacle are left out: their folders have no `<name>.csv`, only the filter files.
pub fn parse_autoeq_index(text: &str) -> Vec<AutoEqEntry> {
    text.lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("- [")?;
            let name_end = rest.find("](./")?;
            let path_end = name_end + rest[name_end..].find(") by ")?;
            let by = rest[path_end + 5..].trim();
            let (source, rig) = match by.find(" on ") {
                Some(i) => (&by[..i], Some(by[i + 4..].to_string())),
                None => (by, None),
            };
            Some(AutoEqEntry {
                name: rest[..name_end].to_string(),
                source: source.to_string(),
                rig,
                path: percent_decode(&rest[name_end + 4..path_end]),
            })
        })
        .filter(|e| e.source != "crinacle")
        .collect()
}

/// A measurement file: a header naming `frequency`, `raw` and `target` columns, then one row per frequency.
pub fn parse_autoeq_csv(csv: &str) -> Result<AutoEqCurve> {
    let mut lines = csv.lines().filter(|l| !l.trim().is_empty());
    let head: Vec<String> = lines
        .next()
        .map(|h| h.split(',').map(|c| c.trim().to_lowercase()).collect())
        .unwrap_or_default();
    let col = |n: &str| head.iter().position(|c| c == n);
    let (Some(f), Some(r), Some(t)) = (col("frequency"), col("raw"), col("target")) else {
        return Err(SourceError::Parse("This measurement can't be read".into()));
    };
    let mut c = AutoEqCurve {
        hz: vec![],
        raw: vec![],
        target: vec![],
    };
    for line in lines {
        let cells: Vec<&str> = line.split(',').collect();
        let num = |i: usize| cells.get(i).and_then(|s| s.trim().parse::<f64>().ok());
        if let (Some(a), Some(b), Some(d)) = (num(f), num(r), num(t)) {
            c.hz.push(a);
            c.raw.push(b);
            c.target.push(d);
        }
    }
    Ok(c)
}

/// Entries whose name has every word typed. Punctuation and spaces don't matter: "wh1000" finds "WH-1000XM5". Names
/// that start with it come first.
pub fn search_autoeq(all: &[AutoEqEntry], query: &str) -> Vec<AutoEqEntry> {
    let q = normalize_name(query);
    if q.is_empty() {
        return vec![];
    }
    let compact = q.replace(' ', "");
    let mut hits: Vec<(bool, &AutoEqEntry)> = all
        .iter()
        .filter_map(|e| {
            let key = normalize_name(&e.name);
            let ck = key.replace(' ', "");
            if !(q.split(' ').all(|w| key.contains(w)) || ck.contains(&compact)) {
                return None;
            }
            // one of the words begins what was typed ("hd600" in "Sennheiser HD 600") before a name that only contains it
            let starts = key.char_indices().any(|(i, _)| {
                (i == 0 || key.as_bytes()[i - 1] == b' ') && key[i..].replace(' ', "").starts_with(&compact)
            });
            Some((starts, e))
        })
        .collect();
    hits.sort_by_key(|(s, _)| !*s); // stable
    hits.into_iter().map(|(_, e)| e.clone()).collect()
}

/// Lowercase letters and digits; any run of anything else becomes one space.
fn normalize_name(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = true;
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            out.extend(ch.to_lowercase());
            space = false;
        } else if !space {
            out.push(' ');
            space = true;
        }
    }
    out.truncate(out.trim_end().len());
    out
}

/// Percent escapes back to text. A plus stays a plus, unlike a form decoder.
pub fn percent_decode(text: &str) -> String {
    if !text.contains('%') {
        return text.to_string();
    }
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%' && i + 2 < b.len())
            .then(|| {
                std::str::from_utf8(&b[i + 1..i + 3])
                    .ok()
                    .and_then(|h| u8::from_str_radix(h, 16).ok())
            })
            .flatten();
        match hex {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
