use std::sync::Mutex;

use crate::source::Prefs;

/// How loud a song is on average, and how many seconds of it that was measured over.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SongLevel {
    pub lufs: f64,
    pub seconds: u32,
}

impl SongLevel {
    /// Measured over at least two thirds of a song this long; an unknown length (0) never counts.
    pub fn covers(&self, song_ms: u64) -> bool {
        song_ms > 0 && u64::from(self.seconds) * 3_000 >= song_ms * 2
    }
}

/// Each song's measured level as "lufs,seconds" (loudness.json). Copies from different sources can differ in level,
/// so each source has its own.
pub struct LevelStore(Mutex<Box<dyn Prefs>>);

impl LevelStore {
    pub fn new(prefs: Box<dyn Prefs>) -> Self {
        Self(Mutex::new(prefs))
    }

    pub fn get(&self, id: &str, origin: Option<&str>) -> Option<SongLevel> {
        parse(&self.0.lock().unwrap().get_string(&key(id, origin))?)
    }

    /// Kept only when it was measured over more of the song than the one already there.
    pub fn offer(&self, id: &str, origin: Option<&str>, level: SongLevel) {
        if self.get(id, origin).is_some_and(|old| old.seconds >= level.seconds) {
            return;
        }
        let mut p = self.0.lock().unwrap();
        p.put_string(&key(id, origin), Some(&format!("{:.2},{}", level.lufs, level.seconds)));
        p.save();
    }
}

fn key(id: &str, origin: Option<&str>) -> String {
    format!("{} {id}", origin.unwrap_or("?"))
}

fn parse(raw: &str) -> Option<SongLevel> {
    let (lufs, seconds) = raw.split_once(',')?;
    Some(SongLevel {
        lufs: lufs.parse().ok().filter(|l: &f64| l.is_finite())?,
        seconds: seconds.parse().ok()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::MemoryPrefs;

    #[test]
    fn a_level_from_the_start_of_a_song_does_not_cover_it() {
        let level = |seconds| SongLevel { lufs: -17.0, seconds };
        assert!(!level(22).covers(239_000));
        assert!(level(200).covers(239_000));
        assert!(!level(200).covers(0));
    }

    #[test]
    fn the_longer_measurement_stays_and_each_source_has_its_own() {
        let mut p = MemoryPrefs::default();
        p.put_string("youtube bad", Some("NaN,30"));
        let s = LevelStore::new(Box::new(p));
        let level = |lufs, seconds| SongLevel { lufs, seconds };
        s.offer("a", Some("youtube"), level(-20.0, 12));
        s.offer("a", Some("youtube"), level(-9.5, 200));
        s.offer("a", Some("youtube"), level(-30.0, 15));
        assert_eq!(s.get("a", Some("youtube")), Some(level(-9.5, 200)));
        assert_eq!(s.get("a", Some("monochrome")), None);
        assert_eq!(s.get("bad", Some("youtube")), None);
    }
}
