use crate::Result;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use std::sync::LazyLock;

/// One desktop release: version, GitHub's ISO date text (may be empty) and plain-text notes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeLogEntry {
    #[serde(rename = "v")]
    pub version: String,
    #[serde(rename = "d", default)]
    pub date: String,
    #[serde(rename = "n", default)]
    pub notes: String,
}

/// The desktop releases in GitHub's list, in its order: tagged `desktop-…` or carrying desktop files; no drafts or pre-releases.
pub fn parse_desktop_log(github_json: &str) -> Vec<ChangeLogEntry> {
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(github_json) else {
        return Vec::new();
    };
    let text = |r: &Value, k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let flag = |r: &Value, k: &str| r.get(k).and_then(Value::as_bool).unwrap_or(false);
    let has_desktop_files = |r: &Value| {
        r.get("assets").and_then(Value::as_array).is_some_and(|a| {
            a.iter().any(|f| {
                let n = f.get("name").and_then(Value::as_str).unwrap_or("");
                n.ends_with(".AppImage") || n.ends_with(".msi")
            })
        })
    };
    list.iter()
        .filter(|r| {
            (text(r, "tag_name").starts_with("desktop-") || has_desktop_files(r))
                && !flag(r, "draft")
                && !flag(r, "prerelease")
        })
        .map(|r| {
            let tag = text(r, "tag_name");
            let tag = tag.strip_prefix("desktop-").unwrap_or(&tag);
            ChangeLogEntry {
                version: tag.strip_prefix('v').unwrap_or(tag).to_string(),
                date: text(r, "published_at"),
                notes: plain_notes(&text(r, "body")),
            }
        })
        .collect()
}

static HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#{1,6}\s*").unwrap());
static BULLET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[-*]\s+").unwrap());
static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]]*)\]\([^)]*\)").unwrap());
static BLANKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n{3,}").unwrap());

/// Release notes as people read them: no #, **, backticks or link addresses; list dashes become bullets.
pub fn plain_notes(markdown: &str) -> String {
    let lines: Vec<String> = markdown
        .lines()
        .map(|raw| {
            let l = HEADING.replace(raw.trim(), "");
            let l = BULLET.replace(&l, "• ");
            LINK.replace_all(&l, "$1")
                .replace("**", "")
                .replace("__", "")
                .replace('`', "")
        })
        .collect();
    BLANKS.replace_all(&lines.join("\n"), "\n\n").trim().to_string()
}

/// "14 Nov 2026" from "2026-11-14T09:12:00Z"; None when there is no date.
pub fn log_date(iso: &str) -> Option<String> {
    let day: jiff::civil::Date = iso.get(..10)?.parse().ok()?;
    Some(day.strftime("%-d %b %Y").to_string())
}

/// The saved list; empty when the file is missing or unreadable.
pub fn load_change_log(path: &Path) -> Vec<ChangeLogEntry> {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn save_change_log(path: &Path, entries: &[ChangeLogEntry]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    std::fs::write(&tmp, serde_json::to_vec(entries).map_err(std::io::Error::from)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}
