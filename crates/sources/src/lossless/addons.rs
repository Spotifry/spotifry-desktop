use super::{AddOnSource, AddOnStatus, Log, Monochrome, read_add_on};
use crate::{Http, Song, SourceSettings, Stream};
use futures_util::future::BoxFuture;
use model::AddOn;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

pub const MONOCHROME: &str = "monochrome";

/// One lossless source the listener set up, ready to be asked.
pub struct Lossless {
    pub origin: String,
    pub find: Arc<dyn Fn(Song) -> BoxFuture<'static, Option<Stream>> + Send + Sync>,
}

/// The lossless sources the listener set up, in their order. One `AddOnSource` per add-on, so its status and
/// what it found last stay while the app is open.
pub struct AddOns {
    http: Http,
    settings: watch::Receiver<SourceSettings>,
    monochrome: Arc<Monochrome>,
    log: Log,
    /// By key, with the base it was made for.
    sources: Mutex<HashMap<String, (String, Arc<AddOnSource>)>>,
}

impl AddOns {
    pub fn new(http: Http, settings: watch::Receiver<SourceSettings>, monochrome: Arc<Monochrome>, log: Log) -> Self {
        AddOns {
            http,
            settings,
            monochrome,
            log,
            sources: Mutex::new(HashMap::new()),
        }
    }

    /// Its source, made again when its link changed.
    fn source(&self, a: &AddOn) -> Arc<AddOnSource> {
        let mut sources = self.sources.lock().unwrap();
        if let Some((base, s)) = sources.get(&a.key)
            && *base == a.base
        {
            return s.clone();
        }
        let s = Arc::new(AddOnSource::new(self.http.clone(), a.clone(), self.log.clone()));
        sources.insert(a.key.clone(), (a.base.clone(), s.clone()));
        s
    }

    /// The ones that may be asked now, best first: switched on, Wi-Fi allowing, not left alone after failing.
    pub fn in_order(&self, now: i64) -> Vec<Lossless> {
        let st = self.settings.borrow().clone();
        let installed: HashMap<String, &AddOn> = st.add_ons.iter().map(|a| (a.origin(), a)).collect();
        let keys: HashSet<&str> = st.add_ons.iter().map(|a| a.key.as_str()).collect();
        self.sources.lock().unwrap().retain(|k, _| keys.contains(k.as_str()));
        full_order(&st.lossless_order, &st.add_ons)
            .into_iter()
            .filter_map(|o| {
                if o == MONOCHROME {
                    let m = self.monochrome.clone();
                    return st.monochrome.then(|| Lossless {
                        origin: o,
                        find: Arc::new(move |song| {
                            let m = m.clone();
                            Box::pin(async move { m.find(&song, now_ms()).await })
                        }),
                    });
                }
                let a = installed.get(&o)?;
                if !a.on || (a.wifi_only && st.metered) {
                    return None;
                }
                let s = self.source(a);
                if s.skipped(now) {
                    return None;
                }
                Some(Lossless {
                    origin: o,
                    find: Arc::new(move |song| {
                        let s = s.clone();
                        Box::pin(async move { s.find(&song, now_ms()).await })
                    }),
                })
            })
            .collect()
    }

    pub fn status(&self, key: &str) -> watch::Receiver<AddOnStatus> {
        let a = self.settings.borrow().add_ons.iter().find(|a| a.key == key).cloned();
        match a {
            Some(a) => self.source(&a).status(),
            None => watch::channel(AddOnStatus::Unknown).1,
        }
    }

    pub fn name(&self, key: &str) -> Option<String> {
        self.settings.borrow().add_on_names.get(key).cloned()
    }

    /// For where a song came from: "Hi-Fi Box · add-on", "· removed add-on", or None.
    pub fn label(&self, key: &str) -> Option<String> {
        let st = self.settings.borrow();
        let name = st.add_on_names.get(key)?;
        let kind = if st.add_ons.iter().any(|a| a.key == key) {
            "add-on"
        } else {
            "removed add-on"
        };
        Some(format!("{name} · {kind}"))
    }

    /// Reads the add-on behind `link`, with a key no installed add-on has.
    pub async fn read(&self, link: &str) -> Result<AddOn, super::AddOnProblem> {
        let taken: HashSet<String> = self.settings.borrow().add_ons.iter().map(|a| a.key.clone()).collect();
        read_add_on(&self.http, link, &taken).await
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// How a row shows its status: fine, failing or resting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusTone {
    Ok,
    Bad,
    Idle,
    Plain,
}

/// The words under an add-on's name.
pub fn add_on_status_text(a: &AddOn, s: &AddOnStatus, metered: bool, now: i64) -> (String, StatusTone) {
    use StatusTone::*;
    match s {
        _ if !a.on => ("Off".into(), Idle),
        _ if a.wifi_only && metered => ("Waiting for Wi-Fi".into(), Idle),
        AddOnStatus::NotAnswering { retry_at_ms } if now < *retry_at_ms => (
            format!(
                "Not answering · tries again in {} min",
                (retry_at_ms - now + 59_999) / 60_000
            ),
            Bad,
        ),
        AddOnStatus::Working => ("Working".into(), Ok),
        AddOnStatus::NoMatch => ("No match for the last song".into(), Plain),
        _ => ("Not asked yet".into(), Plain),
    }
}

/// "FLAC from Monochrome and 3 add-ons · 3 on", or "FLAC from Monochrome · On" without add-ons.
pub fn lossless_summary(monochrome: bool, add_ons: &[AddOn]) -> String {
    if add_ons.is_empty() {
        return format!("FLAC from Monochrome · {}", if monochrome { "On" } else { "Off" });
    }
    let on = add_ons.iter().filter(|a| a.on).count() + usize::from(monochrome);
    let n = add_ons.len();
    format!(
        "FLAC from Monochrome and {n} add-on{} · {on} on",
        if n == 1 { "" } else { "s" }
    )
}

/// Monochrome on, or any add-on on: lossless may be asked for.
pub fn lossless_on(monochrome: bool, add_ons: &[AddOn]) -> bool {
    monochrome || add_ons.iter().any(|a| a.on)
}

/// "hifi.example.net", or "192.168.1.20:8080" when the port isn't the usual one.
pub fn add_on_host(base: &str) -> String {
    match reqwest::Url::parse(base) {
        Ok(u) if u.host_str().is_some() => {
            let host = u.host_str().unwrap_or_default();
            // `port()` is None for the scheme's usual port
            u.port().map_or_else(|| host.to_string(), |p| format!("{host}:{p}"))
        }
        _ => base.to_string(),
    }
}

/// "1st", "2nd", "3rd", "4th"...
pub fn ordinal(n: u32) -> String {
    let end = match n % 100 {
        11..=13 => "th",
        _ => match n % 10 {
            1 => "st",
            2 => "nd",
            3 => "rd",
            _ => "th",
        },
    };
    format!("{n}{end}")
}

/// `order` without removed add-ons, with anything missing at the end; Monochrome first until moved.
pub fn full_order(order: &[String], add_ons: &[AddOn]) -> Vec<String> {
    let all: Vec<String> = std::iter::once(MONOCHROME.to_string())
        .chain(add_ons.iter().map(AddOn::origin))
        .collect();
    let mut out: Vec<String> = Vec::new();
    for o in order.iter().filter(|o| all.contains(o)).chain(all.iter()) {
        if !out.contains(o) {
            out.push(o.clone());
        }
    }
    out
}

/// Puts `origin` at position `to` (clamped); an unknown origin changes nothing.
pub fn move_lossless(order: &[String], origin: &str, to: usize) -> Vec<String> {
    let mut rest: Vec<String> = order.iter().filter(|o| *o != origin).cloned().collect();
    if rest.len() == order.len() {
        return order.to_vec();
    }
    rest.insert(to.min(rest.len()), origin.to_string());
    rest
}
