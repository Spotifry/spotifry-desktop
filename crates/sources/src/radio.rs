//! radio-browser.info: station search, play counts, and the lists the Radio page offers.
use crate::api::RadioLookup;
use crate::{Http, Result, SourceError};
use model::{RadioStation, Song, SongId};
use rand::Rng;
use rand::seq::SliceRandom;
use std::net::ToSocketAddrs;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const SUFFIX: &str = ".api.radio-browser.info";
const FALLBACK: [&str; 3] = [
    "de1.api.radio-browser.info",
    "fi1.api.radio-browser.info",
    "at1.api.radio-browser.info",
];
const LOOKUP_SECONDS: u64 = 5;

pub const RADIO_GENRES: [&str; 10] = [
    "pop",
    "rock",
    "hip hop",
    "dance",
    "electronic",
    "jazz",
    "classical",
    "country",
    "chill",
    "news",
];

/// (English name, ISO 3166-1 code), sorted by name; Kosovo's XK is what radio-browser uses.
pub const RADIO_COUNTRIES: &[(&str, &str)] = &[
    ("Afghanistan", "AF"),
    ("Albania", "AL"),
    ("Algeria", "DZ"),
    ("American Samoa", "AS"),
    ("Andorra", "AD"),
    ("Angola", "AO"),
    ("Anguilla", "AI"),
    ("Antarctica", "AQ"),
    ("Antigua & Barbuda", "AG"),
    ("Argentina", "AR"),
    ("Armenia", "AM"),
    ("Aruba", "AW"),
    ("Australia", "AU"),
    ("Austria", "AT"),
    ("Azerbaijan", "AZ"),
    ("Bahamas", "BS"),
    ("Bahrain", "BH"),
    ("Bangladesh", "BD"),
    ("Barbados", "BB"),
    ("Belarus", "BY"),
    ("Belgium", "BE"),
    ("Belize", "BZ"),
    ("Benin", "BJ"),
    ("Bermuda", "BM"),
    ("Bhutan", "BT"),
    ("Bolivia", "BO"),
    ("Bosnia & Herzegovina", "BA"),
    ("Botswana", "BW"),
    ("Bouvet Island", "BV"),
    ("Brazil", "BR"),
    ("British Indian Ocean Territory", "IO"),
    ("British Virgin Islands", "VG"),
    ("Brunei", "BN"),
    ("Bulgaria", "BG"),
    ("Burkina Faso", "BF"),
    ("Burundi", "BI"),
    ("Cambodia", "KH"),
    ("Cameroon", "CM"),
    ("Canada", "CA"),
    ("Cape Verde", "CV"),
    ("Caribbean Netherlands", "BQ"),
    ("Cayman Islands", "KY"),
    ("Central African Republic", "CF"),
    ("Chad", "TD"),
    ("Chile", "CL"),
    ("China", "CN"),
    ("Christmas Island", "CX"),
    ("Cocos (Keeling) Islands", "CC"),
    ("Colombia", "CO"),
    ("Comoros", "KM"),
    ("Congo - Brazzaville", "CG"),
    ("Congo - Kinshasa", "CD"),
    ("Cook Islands", "CK"),
    ("Costa Rica", "CR"),
    ("Croatia", "HR"),
    ("Cuba", "CU"),
    ("Curaçao", "CW"),
    ("Cyprus", "CY"),
    ("Czechia", "CZ"),
    ("Côte d'Ivoire", "CI"),
    ("Denmark", "DK"),
    ("Djibouti", "DJ"),
    ("Dominica", "DM"),
    ("Dominican Republic", "DO"),
    ("Ecuador", "EC"),
    ("Egypt", "EG"),
    ("El Salvador", "SV"),
    ("Equatorial Guinea", "GQ"),
    ("Eritrea", "ER"),
    ("Estonia", "EE"),
    ("Eswatini", "SZ"),
    ("Ethiopia", "ET"),
    ("Falkland Islands", "FK"),
    ("Faroe Islands", "FO"),
    ("Fiji", "FJ"),
    ("Finland", "FI"),
    ("France", "FR"),
    ("French Guiana", "GF"),
    ("French Polynesia", "PF"),
    ("French Southern Territories", "TF"),
    ("Gabon", "GA"),
    ("Gambia", "GM"),
    ("Georgia", "GE"),
    ("Germany", "DE"),
    ("Ghana", "GH"),
    ("Gibraltar", "GI"),
    ("Greece", "GR"),
    ("Greenland", "GL"),
    ("Grenada", "GD"),
    ("Guadeloupe", "GP"),
    ("Guam", "GU"),
    ("Guatemala", "GT"),
    ("Guernsey", "GG"),
    ("Guinea", "GN"),
    ("Guinea-Bissau", "GW"),
    ("Guyana", "GY"),
    ("Haiti", "HT"),
    ("Heard & McDonald Islands", "HM"),
    ("Honduras", "HN"),
    ("Hong Kong SAR China", "HK"),
    ("Hungary", "HU"),
    ("Iceland", "IS"),
    ("India", "IN"),
    ("Indonesia", "ID"),
    ("Iran", "IR"),
    ("Iraq", "IQ"),
    ("Ireland", "IE"),
    ("Isle of Man", "IM"),
    ("Israel", "IL"),
    ("Italy", "IT"),
    ("Jamaica", "JM"),
    ("Japan", "JP"),
    ("Jersey", "JE"),
    ("Jordan", "JO"),
    ("Kazakhstan", "KZ"),
    ("Kenya", "KE"),
    ("Kiribati", "KI"),
    ("Kosovo", "XK"),
    ("Kuwait", "KW"),
    ("Kyrgyzstan", "KG"),
    ("Laos", "LA"),
    ("Latvia", "LV"),
    ("Lebanon", "LB"),
    ("Lesotho", "LS"),
    ("Liberia", "LR"),
    ("Libya", "LY"),
    ("Liechtenstein", "LI"),
    ("Lithuania", "LT"),
    ("Luxembourg", "LU"),
    ("Macao SAR China", "MO"),
    ("Madagascar", "MG"),
    ("Malawi", "MW"),
    ("Malaysia", "MY"),
    ("Maldives", "MV"),
    ("Mali", "ML"),
    ("Malta", "MT"),
    ("Marshall Islands", "MH"),
    ("Martinique", "MQ"),
    ("Mauritania", "MR"),
    ("Mauritius", "MU"),
    ("Mayotte", "YT"),
    ("Mexico", "MX"),
    ("Micronesia", "FM"),
    ("Moldova", "MD"),
    ("Monaco", "MC"),
    ("Mongolia", "MN"),
    ("Montenegro", "ME"),
    ("Montserrat", "MS"),
    ("Morocco", "MA"),
    ("Mozambique", "MZ"),
    ("Myanmar (Burma)", "MM"),
    ("Namibia", "NA"),
    ("Nauru", "NR"),
    ("Nepal", "NP"),
    ("Netherlands", "NL"),
    ("New Caledonia", "NC"),
    ("New Zealand", "NZ"),
    ("Nicaragua", "NI"),
    ("Niger", "NE"),
    ("Nigeria", "NG"),
    ("Niue", "NU"),
    ("Norfolk Island", "NF"),
    ("North Korea", "KP"),
    ("North Macedonia", "MK"),
    ("Northern Mariana Islands", "MP"),
    ("Norway", "NO"),
    ("Oman", "OM"),
    ("Pakistan", "PK"),
    ("Palau", "PW"),
    ("Palestinian Territories", "PS"),
    ("Panama", "PA"),
    ("Papua New Guinea", "PG"),
    ("Paraguay", "PY"),
    ("Peru", "PE"),
    ("Philippines", "PH"),
    ("Pitcairn Islands", "PN"),
    ("Poland", "PL"),
    ("Portugal", "PT"),
    ("Puerto Rico", "PR"),
    ("Qatar", "QA"),
    ("Romania", "RO"),
    ("Russia", "RU"),
    ("Rwanda", "RW"),
    ("Réunion", "RE"),
    ("Samoa", "WS"),
    ("San Marino", "SM"),
    ("Saudi Arabia", "SA"),
    ("Senegal", "SN"),
    ("Serbia", "RS"),
    ("Seychelles", "SC"),
    ("Sierra Leone", "SL"),
    ("Singapore", "SG"),
    ("Sint Maarten", "SX"),
    ("Slovakia", "SK"),
    ("Slovenia", "SI"),
    ("Solomon Islands", "SB"),
    ("Somalia", "SO"),
    ("South Africa", "ZA"),
    ("South Georgia & South Sandwich Islands", "GS"),
    ("South Korea", "KR"),
    ("South Sudan", "SS"),
    ("Spain", "ES"),
    ("Sri Lanka", "LK"),
    ("St. Barthélemy", "BL"),
    ("St. Helena", "SH"),
    ("St. Kitts & Nevis", "KN"),
    ("St. Lucia", "LC"),
    ("St. Martin", "MF"),
    ("St. Pierre & Miquelon", "PM"),
    ("St. Vincent & Grenadines", "VC"),
    ("Sudan", "SD"),
    ("Suriname", "SR"),
    ("Svalbard & Jan Mayen", "SJ"),
    ("Sweden", "SE"),
    ("Switzerland", "CH"),
    ("Syria", "SY"),
    ("São Tomé & Príncipe", "ST"),
    ("Taiwan", "TW"),
    ("Tajikistan", "TJ"),
    ("Tanzania", "TZ"),
    ("Thailand", "TH"),
    ("Timor-Leste", "TL"),
    ("Togo", "TG"),
    ("Tokelau", "TK"),
    ("Tonga", "TO"),
    ("Trinidad & Tobago", "TT"),
    ("Tunisia", "TN"),
    ("Turkmenistan", "TM"),
    ("Turks & Caicos Islands", "TC"),
    ("Tuvalu", "TV"),
    ("Türkiye", "TR"),
    ("U.S. Outlying Islands", "UM"),
    ("U.S. Virgin Islands", "VI"),
    ("Uganda", "UG"),
    ("Ukraine", "UA"),
    ("United Arab Emirates", "AE"),
    ("United Kingdom", "GB"),
    ("United States", "US"),
    ("Uruguay", "UY"),
    ("Uzbekistan", "UZ"),
    ("Vanuatu", "VU"),
    ("Vatican City", "VA"),
    ("Venezuela", "VE"),
    ("Vietnam", "VN"),
    ("Wallis & Futuna", "WF"),
    ("Western Sahara", "EH"),
    ("Yemen", "YE"),
    ("Zambia", "ZM"),
    ("Zimbabwe", "ZW"),
    ("Åland Islands", "AX"),
];

/// This computer's country when the list has it: from the time zone first, since many people keep an "en-US" system
/// language wherever they live, then from the region of the language ("en-US" gives "US").
pub fn default_country() -> Option<&'static str> {
    let listed = |code: &str| RADIO_COUNTRIES.iter().find(|(_, c)| *c == code).map(|(_, c)| *c);
    let by_zone = std::fs::read_link("/etc/localtime").ok().and_then(|link| {
        let tab = std::fs::read_to_string("/usr/share/zoneinfo/zone.tab").ok()?;
        zone_country(&tab, link.to_str()?.split("zoneinfo/").nth(1)?).and_then(listed)
    });
    by_zone.or_else(|| {
        let locale = sys_locale::get_locale()?;
        listed(&locale.split(['-', '_']).nth(1)?.split('.').next()?.to_uppercase())
    })
}

/// The country code zone.tab gives a zone name ("Asia/Jakarta" gives "ID").
pub fn zone_country<'a>(tab: &'a str, zone: &str) -> Option<&'a str> {
    tab.lines().find_map(|l| {
        let mut cols = l.split('\t');
        let code = cols.next()?;
        (cols.nth(1)? == zone).then_some(code)
    })
}

/// The first letters of the first two words of a station's name, in capitals; empty when it has no letters.
pub fn station_initials(name: &str) -> String {
    let mut words = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
    let first = words.next();
    // a leading frequency ("98.7 Gen FM") reads as its first two digits
    if let Some(w) = first.filter(|w| w.starts_with(|c: char| c.is_ascii_digit())) {
        return w.chars().take(2).collect();
    }
    first
        .into_iter()
        .chain(words.take(1))
        .filter_map(|w| w.chars().next())
        .flat_map(char::to_uppercase)
        .collect()
}

/// A station as something the player can queue: a song with no length.
pub fn station_song(s: &RadioStation) -> Song {
    let tag = s.tags.split(',').map(str::trim).find(|t| !t.is_empty());
    let artist = [Some(s.country.as_str()).filter(|c| !c.trim().is_empty()), tag]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" \u{b7} ");
    Song {
        id: SongId(format!("radio:{}", s.uuid)),
        title: s.name.clone(),
        artist,
        duration_sec: 0,
        thumbnail_url: s.logo.clone(),
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

/// The station behind a radio song; its country and first tag come back out of the artist line.
pub fn station_from_song(song: &Song, url: &str) -> RadioStation {
    let sep = " \u{b7} ";
    let (country, tags) = match song.artist.split_once(sep) {
        Some((c, t)) => (c.to_string(), t.to_string()),
        None => (song.artist.clone(), String::new()),
    };
    RadioStation {
        uuid: song.id.0.strip_prefix("radio:").unwrap_or(&song.id.0).to_string(),
        name: song.title.clone(),
        url: url.to_string(),
        logo: song.thumbnail_url.clone(),
        country,
        tags,
        codec: String::new(),
        bitrate: 0,
    }
}

/// One entry in the `radio_favourites` format.
pub fn station_json(s: &RadioStation) -> serde_json::Value {
    serde_json::json!({
        "stationuuid": s.uuid,
        "name": s.name,
        "url_resolved": s.url,
        "favicon": s.logo.clone().unwrap_or_default(),
        "country": s.country,
        "tags": s.tags,
        "codec": s.codec,
        "bitrate": s.bitrate,
    })
}

pub fn stations_json(list: &[RadioStation]) -> String {
    serde_json::Value::Array(list.iter().map(station_json).collect()).to_string()
}

/// The radio-browser.info servers among `names`, each once, in random order: the list is only a way in, so no one server takes everything.
pub fn server_names(names: &[String], rng: &mut impl Rng) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in names {
        let n = n.trim().trim_end_matches('.').to_string();
        if n.ends_with(SUFFIX) && !out.contains(&n) {
            out.push(n);
        }
    }
    out.shuffle(rng);
    out
}

/// The servers the list's own DNS name points to, by name since their certificates are by name.
fn look_up_servers() -> Vec<String> {
    let Ok(addrs) = ("all.api.radio-browser.info", 443).to_socket_addrs() else {
        return Vec::new();
    };
    let names: Vec<String> = addrs
        .take(8)
        .filter_map(|a| dns_lookup::lookup_addr(&a.ip()).ok())
        .collect();
    server_names(&names, &mut rand::rng())
}

pub struct RadioBrowser {
    http: Http,
    servers: Arc<dyn Fn() -> Vec<String> + Send + Sync>,
    known: Mutex<Option<Vec<String>>>,
}

impl RadioBrowser {
    pub fn new(http: Http, servers: Arc<dyn Fn() -> Vec<String> + Send + Sync>) -> Self {
        RadioBrowser {
            http,
            servers,
            known: Mutex::new(None),
        }
    }

    /// Servers found through the list's DNS name; the three fixed ones when that gives nothing.
    pub fn with_dns(http: Http) -> Self {
        Self::new(http, Arc::new(look_up_servers))
    }

    /// The lookup blocks on DNS with no limit of its own: past a few seconds the fixed servers are used.
    async fn hosts(&self) -> Vec<String> {
        if let Some(k) = self.known.lock().expect("radio hosts lock").clone() {
            return k;
        }
        let f = self.servers.clone();
        let found = tokio::time::timeout(
            Duration::from_secs(LOOKUP_SECONDS),
            tokio::task::spawn_blocking(move || f()),
        )
        .await
        .ok()
        .and_then(|r| r.ok())
        .unwrap_or_default();
        let hosts = if found.is_empty() {
            FALLBACK.iter().map(|s| s.to_string()).collect()
        } else {
            found
        };
        *self.known.lock().expect("radio hosts lock") = Some(hosts.clone());
        hosts
    }

    fn forget(&self) {
        *self.known.lock().expect("radio hosts lock") = None;
    }

    /// GET `path` on one host; a name with no scheme is `https://<name>`.
    async fn get(&self, host: &str, path: &str, query: &[(&str, String)]) -> Result<String> {
        let base = if host.contains("://") {
            host.to_string()
        } else {
            format!("https://{host}")
        };
        let sent = self
            .http
            .client()
            .get(format!("{base}{path}"))
            .query(query)
            .header("User-Agent", "Spotifry")
            .send()
            .await;
        match sent {
            Ok(r) if r.status().is_success() => r.text().await.map_err(|e| crate::http::net_error(&e, &base)),
            Ok(r) => Err(crate::http::status_error(r.status().as_u16(), &base)),
            Err(e) => Err(crate::http::net_error(&e, &base)),
        }
    }

    /// Each server in turn; the first answer that reads wins. None does: ask the lookup again next time.
    async fn first_answer(&self, path: &str, query: &[(&str, String)]) -> Result<Vec<RadioStation>> {
        let mut last = SourceError::Network("radio-browser".into());
        for host in self.hosts().await {
            match self.get(&host, path, query).await.and_then(|b| parse_stations(&b)) {
                Ok(v) => return Ok(v),
                Err(e) => last = e,
            }
        }
        self.forget();
        Err(last)
    }

    /// One station by its uuid.
    pub async fn station(&self, uuid: &str) -> Result<Option<RadioStation>> {
        let v = self.first_answer(&format!("/json/stations/byuuid/{uuid}"), &[]).await?;
        Ok(v.into_iter().next())
    }
}

#[async_trait::async_trait]
impl RadioLookup for RadioBrowser {
    /// The most listened stations that match; an empty filter means no filter.
    async fn search(&self, name: &str, country_code: &str, tag: &str, limit: u32) -> Result<Vec<RadioStation>> {
        let mut q = vec![
            ("hidebroken", "true".to_string()),
            ("order", "clickcount".to_string()),
            ("reverse", "true".to_string()),
            ("limit", limit.to_string()),
        ];
        for (k, v) in [("name", name.trim()), ("countrycode", country_code), ("tag", tag)] {
            if !v.trim().is_empty() {
                q.push((k, v.to_string()));
            }
        }
        self.first_answer("/json/stations/search", &q).await
    }

    /// Tells the list a station was played, which is how stations get popular for everyone; a failure is no matter.
    async fn click(&self, uuid: &str) {
        if let Some(host) = self.hosts().await.first() {
            let _ = self.get(host, &format!("/json/url/{uuid}"), &[]).await;
        }
    }
}

/// Stations the list marks as working, with an address; a name or address missing drops the entry.
pub fn parse_stations(body: &str) -> Result<Vec<RadioStation>> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|e| SourceError::Parse(e.to_string()))?;
    let s = |o: &serde_json::Value, k: &str| o[k].as_str().unwrap_or("").trim().to_string();
    Ok(v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| {
            let resolved = s(o, "url_resolved");
            let url = if resolved.is_empty() { s(o, "url") } else { resolved };
            let (uuid, name) = (s(o, "stationuuid"), s(o, "name"));
            if !url.starts_with("http") || uuid.is_empty() || name.is_empty() {
                return None;
            }
            let logo = Some(s(o, "favicon")).filter(|f| f.starts_with("http"));
            let tags = s(o, "tags")
                .split(',')
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .take(3)
                .collect::<Vec<_>>()
                .join(",");
            Some(RadioStation {
                uuid,
                name,
                url,
                logo,
                country: s(o, "country"),
                tags,
                codec: s(o, "codec"),
                bitrate: o["bitrate"].as_u64().unwrap_or(0) as u32,
            })
        })
        .collect())
}

#[cfg(test)]
mod zone_tests {
    #[test]
    fn a_zone_gives_its_country() {
        let tab = "# comment\nID\t-0610+10648\tAsia/Jakarta\tJava, Sumatra\nUS\t+340308-1181434\tAmerica/Los_Angeles\tPacific\n";
        assert_eq!(super::zone_country(tab, "Asia/Jakarta"), Some("ID"));
        assert_eq!(super::zone_country(tab, "America/Los_Angeles"), Some("US"));
        assert_eq!(super::zone_country(tab, "Europe/Nowhere"), None);
    }
}
