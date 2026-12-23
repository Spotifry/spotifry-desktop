//! Which links can be an add-on.

use url::Url;

pub fn parse_http(link: &str) -> Option<Url> {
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
