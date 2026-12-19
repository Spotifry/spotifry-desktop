use crate::Http;
use model::AddOn;
use regex::Regex;
use reqwest::Url;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::LazyLock;
use std::time::Duration;

/// Why a link can't be added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddOnProblem {
    NotAnAddOn,
    Missing,
    NotSafe,
    Unreachable,
}

impl AddOnProblem {
    pub fn text(self) -> &'static str {
        match self {
            Self::NotAnAddOn => "Not an add-on link",
            Self::Missing => "Missing search or stream",
            Self::NotSafe => "Use an https link",
            Self::Unreachable => "Couldn't reach it. Check the link.",
        }
    }

    /// The sentence after the text, for the listener.
    pub fn hint(self) -> &'static str {
        match self {
            Self::NotAnAddOn => "Check that you copied the whole link.",
            Self::Missing => "This add-on can't find or play songs, so Spotifry can't use it.",
            Self::NotSafe => "Plain http only works for a server on your home network.",
            Self::Unreachable => "",
        }
    }
}

fn parse_http(link: &str) -> Option<Url> {
    Url::parse(link)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some())
}

/// The add-on's address however it was pasted (spaces, `/manifest.json`, a slash at the end), or None when it can't be one.
pub fn add_on_base(link: &str) -> Option<String> {
    let base = link.trim().trim_end_matches('/');
    let base = base
        .strip_suffix("/manifest.json")
        .unwrap_or(base)
        .trim_end_matches('/');
    let url = parse_http(base)?;
    if url.scheme() == "http" && !is_home_host(url.host_str()?) {
        return None;
    }
    Some(base.to_string())
}

/// Plain http is fine only inside the home network, where nobody else sits between.
pub fn is_home_host(host: &str) -> bool {
    let h = host.to_lowercase();
    let h = h.trim_start_matches('[').trim_end_matches(']');
    if h == "localhost" || h.ends_with(".local") {
        return true;
    }
    if h.contains(':') {
        return h == "::1" || h.starts_with("fe80:") || h.starts_with("fc") || h.starts_with("fd");
    }
    let parts: Vec<&str> = h.split('.').collect();
    let n: Vec<u32> = parts.iter().filter_map(|p| p.parse().ok()).collect();
    if parts.len() != 4 || n.len() != 4 {
        return false;
    }
    matches!(n[0], 10 | 127 | 0)
        || (n[0] == 192 && n[1] == 168)
        || (n[0] == 172 && (16..=31).contains(&n[1]))
        || (n[0] == 169 && n[1] == 254)
}

/// A link an add-on handed back: https, or plain http only when the add-on itself sits on the home network.
/// shortcut: checks the written host only, not what a name resolves to; resolve and check the address if add-ons ever turn hostile that way.
pub fn is_safe_add_on_link(scheme: Option<&str>, host: Option<&str>, home_add_on: bool) -> bool {
    let scheme = scheme.unwrap_or("");
    (scheme.eq_ignore_ascii_case("https") || (home_add_on && scheme.eq_ignore_ascii_case("http")))
        && (home_add_on || !is_home_host(host.unwrap_or("")))
}

/// A short safe key from the manifest's id, with `-2`, `-3`... when one of the taken keys has it.
pub fn add_on_key(id: &str, taken: &HashSet<String>) -> String {
    static NOT_KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new("[^a-z0-9]+").unwrap());
    let lower = id.to_lowercase();
    let slug = NOT_KEY.replace_all(&lower, "-");
    let slug: String = slug.trim_matches('-').chars().take(24).collect();
    let slug = slug.trim_matches('-');
    let slug = if slug.is_empty() { "addon" } else { slug };
    if !taken.contains(slug) {
        return slug.to_string();
    }
    (2..)
        .map(|n| {
            let suffix = format!("-{n}");
            let head: String = slug.chars().take(24 - suffix.len()).collect();
            head.trim_end_matches('-').to_string() + &suffix
        })
        .find(|k| !taken.contains(k))
        .expect("an unbounded count always finds a free key")
}

/// Reads the add-on behind the link; says why when it can't be used.
pub async fn read_add_on(http: &Http, link: &str, taken: &HashSet<String>) -> Result<AddOn, AddOnProblem> {
    let Some(base) = add_on_base(link) else {
        let t = link.trim();
        let plain_http = t.len() >= 7 && t[..7].eq_ignore_ascii_case("http://") && parse_http(t).is_some();
        return Err(if plain_http {
            AddOnProblem::NotSafe
        } else {
            AddOnProblem::NotAnAddOn
        });
    };
    let resp = http
        .client()
        .get(format!("{base}/manifest.json"))
        .header("User-Agent", http.app_agent())
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|_| AddOnProblem::Unreachable)?;
    if !resp.status().is_success() {
        return Err(AddOnProblem::NotAnAddOn);
    }
    let body = Http::text_capped(resp, 1_000_000)
        .await
        .map_err(|_| AddOnProblem::Unreachable)?;
    let m: Value = serde_json::from_str(&body).map_err(|_| AddOnProblem::NotAnAddOn)?;
    let text = |k: &str| m.get(k).and_then(Value::as_str).unwrap_or("");
    let id = text("id");
    if id.is_empty() {
        return Err(AddOnProblem::NotAnAddOn);
    }
    // resources come as plain names or as objects with a name, depending on who wrote the add-on
    let names: HashSet<&str> = m
        .get("resources")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| r.as_str().or_else(|| r.get("name").and_then(Value::as_str)))
        .collect();
    if !names.contains("search") || !names.contains("stream") {
        return Err(AddOnProblem::Missing);
    }
    let name = if text("name").is_empty() { id } else { text("name") };
    Ok(AddOn {
        key: add_on_key(id, taken),
        base,
        name: name.to_string(),
        version: text("version").to_string(),
        on: true,
        wifi_only: false,
    })
}

fn safe_key(key: &str) -> bool {
    (1..=24).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Saved add-ons; a value that doesn't read is treated as none, and an entry gets the checks of adding by hand.
pub fn parse_add_ons(json: &str) -> Vec<AddOn> {
    let Ok(Value::Array(items)) = serde_json::from_str(json) else {
        return Vec::new();
    };
    let read = |o: &Value| -> Option<AddOn> {
        let s = |k: &str| o.get(k).and_then(Value::as_str);
        Some(AddOn {
            key: s("key")?.to_string(),
            base: s("base")?.to_string(),
            name: s("name")?.to_string(),
            version: s("version").unwrap_or("").to_string(),
            on: o.get("on").and_then(Value::as_bool).unwrap_or(true),
            wifi_only: o.get("wifiOnly").and_then(Value::as_bool).unwrap_or(false),
        })
    };
    items
        .iter()
        .filter_map(read)
        .filter(|a| safe_key(&a.key) && add_on_base(&a.base).is_some())
        .collect()
}

pub fn add_ons_json(list: &[AddOn]) -> String {
    let items: Vec<Value> = list
        .iter()
        .map(|a| {
            json!({"key": a.key, "base": a.base, "name": a.name, "version": a.version, "on": a.on, "wifiOnly": a.wifi_only})
        })
        .collect();
    Value::Array(items).to_string()
}
