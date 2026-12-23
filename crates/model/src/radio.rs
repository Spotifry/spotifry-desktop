//! What a stored radio station needs to be one the app can list.

use serde_json::Value;

/// A station's id, name and address, trimmed, or None when one is missing.
pub fn station_basics(o: &Value) -> Option<[String; 3]> {
    let s = |k: &str| o[k].as_str().unwrap_or("").trim().to_string();
    let resolved = s("url_resolved");
    let url = if resolved.is_empty() { s("url") } else { resolved };
    let (uuid, name) = (s("stationuuid"), s("name"));
    (url.starts_with("http") && !uuid.is_empty() && !name.is_empty()).then_some([uuid, name, url])
}
