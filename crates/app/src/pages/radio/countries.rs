//! The country and genre lists the Radio page filters by.

use sources::radio::RADIO_COUNTRIES;

pub fn country_name(code: &str) -> Option<&'static str> {
    RADIO_COUNTRIES.iter().find(|(_, c)| *c == code).map(|(n, _)| *n)
}

/// (name, code) of the countries whose name contains `q`, ignoring case; all of them for an empty `q`.
pub fn filter_countries(q: &str) -> Vec<(&'static str, &'static str)> {
    let q = q.trim().to_lowercase();
    RADIO_COUNTRIES
        .iter()
        .filter(|(n, _)| n.to_lowercase().contains(&q))
        .copied()
        .collect()
}

/// "hip hop" -> "Hip hop"
pub fn genre_label(g: &str) -> String {
    let mut c = g.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn countries() {
        assert_eq!(country_name("ID"), Some("Indonesia"));
        assert_eq!(country_name("XX"), None);
        assert_eq!(filter_countries("king").first().unwrap().1, "GB");
        assert_eq!(filter_countries("").len(), RADIO_COUNTRIES.len());
    }

    #[test]
    fn genres() {
        assert_eq!(genre_label("hip hop"), "Hip hop");
        assert_eq!(genre_label("pop"), "Pop");
    }
}
