use std::sync::Mutex;

use model::{SongId, Trim};

use crate::source::{LOCAL_PREFIX, Prefs, StreamSource, is_radio_id};

/// Shorter than this and a stray tap could make a song all but vanish.
pub const MIN_KEPT_MS: u32 = 10_000;

pub trait TrimExt {
    fn is_whole(&self) -> bool;
    fn kept_ms(&self, len: u32) -> u32;
    fn with_start(&self, ms: u32, len: u32) -> Trim;
    fn with_end(&self, ms: u32, len: u32) -> Trim;
    fn note(&self, len: u32) -> String;
}

impl TrimExt for Trim {
    fn is_whole(&self) -> bool {
        self.start_ms == 0 && self.end_ms.is_none()
    }

    fn kept_ms(&self, len: u32) -> u32 {
        self.end_ms.unwrap_or(len).saturating_sub(self.start_ms)
    }

    fn with_start(&self, ms: u32, len: u32) -> Trim {
        let latest = self.end_ms.unwrap_or(len).saturating_sub(MIN_KEPT_MS);
        Trim {
            start_ms: ms.min(latest),
            end_ms: self.end_ms,
        }
    }

    fn with_end(&self, ms: u32, len: u32) -> Trim {
        let end = ms.max(self.start_ms.saturating_add(MIN_KEPT_MS));
        Trim {
            start_ms: self.start_ms,
            end_ms: if len > 0 && end >= len { None } else { Some(end) },
        }
    }

    fn note(&self, len: u32) -> String {
        format!(
            "plays {} to {}",
            clip_text(self.start_ms),
            clip_text(self.end_ms.unwrap_or(len))
        )
    }
}

/// The user's own trim always wins over the smart one.
pub fn trim_for(manual: Option<Trim>, smart: Option<Trim>, smart_on: bool) -> Option<Trim> {
    manual.or(smart.filter(|_| smart_on))
}

/// 0:15, 3:40, 1:02:05.
pub fn clip_text(ms: u32) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Each song's trim by song id (trims.json); nothing is cut from the files.
pub struct TrimStore(Mutex<Box<dyn Prefs>>);

impl TrimStore {
    pub fn new(prefs: Box<dyn Prefs>) -> Self {
        Self(Mutex::new(prefs))
    }

    pub fn raw(&self, id: &str) -> Option<String> {
        self.0.lock().unwrap().get_string(id)
    }

    pub fn get(&self, id: &SongId) -> Option<Trim> {
        parse_trim(&self.raw(&id.0)?)
    }

    pub fn set(&self, id: &SongId, trim: Option<Trim>) {
        let mut p = self.0.lock().unwrap();
        match trim.filter(|t| !t.is_whole()) {
            Some(t) => p.put_string(&id.0, Some(&encode_trim(&t))),
            None => p.remove(&id.0),
        }
        p.save();
    }
}

/// "start,end" or "start," as trims.json keeps it.
fn parse_trim(raw: &str) -> Option<Trim> {
    let mut parts = raw.split(',');
    let start = parts.next()?.trim().parse::<u32>().ok()?;
    // a restored backup can hold any pair; an end not after the start plays to the natural end
    let end = parts
        .next()
        .and_then(|e| e.trim().parse::<u32>().ok())
        .filter(|e| *e > start);
    Some(Trim {
        start_ms: start,
        end_ms: end,
    })
    .filter(|t| !t.is_whole())
}

fn encode_trim(t: &Trim) -> String {
    let end = t.end_ms.map(|e| e.to_string()).unwrap_or_default();
    format!("{},{}", t.start_ms, end)
}

/// The smart trims looked up for each song (smart_trims.json): the trim, "" when there was nothing to skip, "off" after
/// "Play the whole song". A song already in the file is never asked about again.
pub struct SmartTrims(Mutex<Box<dyn Prefs>>);

impl SmartTrims {
    pub fn new(prefs: Box<dyn Prefs>) -> Self {
        Self(Mutex::new(prefs))
    }

    pub fn get(&self, id: &SongId) -> Option<Trim> {
        parse_trim(&self.0.lock().unwrap().get_string(&id.0)?)
    }

    pub fn turn_off(&self, id: &SongId) {
        let mut p = self.0.lock().unwrap();
        p.put_string(&id.0, Some("off"));
        p.save();
    }

    /// Asks once per song; a failed lookup stores nothing, so the next play asks again.
    pub async fn look_up(&self, song: &model::Song, source: &dyn StreamSource) {
        let id = &song.id.0;
        if self.0.lock().unwrap().contains(id)
            || id.starts_with(LOCAL_PREFIX)
            || is_radio_id(id)
            || song.duration_sec == 0
        {
            return;
        }
        let Some(found) = source.smart_trim(song).await else {
            return;
        };
        let mut p = self.0.lock().unwrap();
        // "Play the whole song" while asking wins
        if !p.contains(id) {
            p.put_string(id, Some(&found.map(|t| encode_trim(&t)).unwrap_or_default()));
            p.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::MemoryPrefs;

    fn id(s: &str) -> SongId {
        SongId(s.into())
    }

    #[test]
    fn trims_keep_ten_seconds() {
        let t = Trim {
            start_ms: 0,
            end_ms: None,
        };
        assert!(t.is_whole());
        assert_eq!(t.with_start(195_000, 200_000).start_ms, 190_000);
        assert_eq!(
            Trim {
                start_ms: 5_000,
                end_ms: None
            }
            .with_end(8_000, 200_000)
            .end_ms,
            Some(15_000)
        );
        assert_eq!(
            Trim {
                start_ms: 0,
                end_ms: None
            }
            .with_end(200_000, 200_000)
            .end_ms,
            None
        );
        assert_eq!(
            Trim {
                start_ms: 15_000,
                end_ms: Some(220_000)
            }
            .note(240_000),
            "plays 0:15 to 3:40"
        );
        assert_eq!(clip_text(3_725_000), "1:02:05");
    }

    #[test]
    fn the_listeners_trim_wins() {
        let m = Trim {
            start_ms: 1,
            end_ms: None,
        };
        let s = Trim {
            start_ms: 2,
            end_ms: None,
        };
        assert_eq!(trim_for(Some(m), Some(s), true), Some(m));
        assert_eq!(trim_for(None, Some(s), false), None);
        assert_eq!(trim_for(None, Some(s), true), Some(s));
    }

    #[test]
    fn the_trim_file_reads_like_the_phones() {
        let mut p = MemoryPrefs::default();
        p.put_string("a", Some("5000,1000"));
        p.put_string("b", Some("5000,"));
        let s = TrimStore::new(Box::new(p));
        assert_eq!(
            s.get(&id("a")),
            Some(Trim {
                start_ms: 5_000,
                end_ms: None
            })
        );
        assert_eq!(
            s.get(&id("b")),
            Some(Trim {
                start_ms: 5_000,
                end_ms: None
            })
        );
        s.set(
            &id("c"),
            Some(Trim {
                start_ms: 1_000,
                end_ms: Some(2_500),
            }),
        );
        assert_eq!(s.raw("c").as_deref(), Some("1000,2500"));
        s.set(
            &id("c"),
            Some(Trim {
                start_ms: 0,
                end_ms: None,
            }),
        );
        assert_eq!(s.raw("c"), None);
    }
}
