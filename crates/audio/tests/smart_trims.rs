use audio::fake::{FakeStreamSource, MemoryPrefs};
use audio::source::Prefs;
use audio::trim::SmartTrims;
use model::{Song, SongId, Trim};
use std::sync::{Arc, Mutex};

/// A Prefs that lets the test read what was stored.
#[derive(Clone, Default)]
struct Shared(Arc<Mutex<MemoryPrefs>>);

impl Shared {
    fn with<R>(&self, f: impl FnOnce(&mut MemoryPrefs) -> R) -> R {
        f(&mut self.0.lock().unwrap())
    }
}

impl Prefs for Shared {
    fn get_bool(&self, k: &str) -> Option<bool> {
        self.with(|p| p.get_bool(k))
    }
    fn get_int(&self, k: &str) -> Option<i32> {
        self.with(|p| p.get_int(k))
    }
    fn get_float(&self, k: &str) -> Option<f32> {
        self.with(|p| p.get_float(k))
    }
    fn get_string(&self, k: &str) -> Option<String> {
        self.with(|p| p.get_string(k))
    }
    fn contains(&self, k: &str) -> bool {
        self.with(|p| p.contains(k))
    }
    fn put_bool(&mut self, k: &str, v: bool) {
        self.with(|p| p.put_bool(k, v))
    }
    fn put_int(&mut self, k: &str, v: i32) {
        self.with(|p| p.put_int(k, v))
    }
    fn put_float(&mut self, k: &str, v: f32) {
        self.with(|p| p.put_float(k, v))
    }
    fn put_string(&mut self, k: &str, v: Option<&str>) {
        self.with(|p| p.put_string(k, v))
    }
    fn remove(&mut self, k: &str) {
        self.with(|p| p.remove(k))
    }
    fn copy_key(&mut self, a: &str, b: &str) {
        self.with(|p| p.copy_key(a, b))
    }
    fn save(&mut self) {}
}

fn song(id: &str, secs: u32) -> Song {
    Song {
        id: SongId(id.into()),
        title: "t".into(),
        artist: "a".into(),
        duration_sec: secs,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

fn setup() -> (SmartTrims, Shared, FakeStreamSource) {
    let p = Shared::default();
    (
        SmartTrims::new(Box::new(p.clone())),
        p,
        FakeStreamSource::new(&std::env::temp_dir()),
    )
}

#[tokio::test]
async fn a_trim_is_kept_once_and_nothing_to_skip_is_remembered() {
    let (t, p, src) = setup();
    src.set_smart_trim(
        "abc",
        Some(Some(Trim {
            start_ms: 12_000,
            end_ms: Some(225_000),
        })),
    );
    t.look_up(&song("abc", 240), &src).await;
    assert_eq!(
        t.get(&SongId("abc".into())),
        Some(Trim {
            start_ms: 12_000,
            end_ms: Some(225_000)
        })
    );
    assert_eq!(p.get_string("abc").as_deref(), Some("12000,225000"));
    t.look_up(&song("abc", 240), &src).await;
    assert_eq!(src.smart_trim_calls(), 1);

    src.set_smart_trim("none", Some(None));
    t.look_up(&song("none", 200), &src).await;
    assert_eq!(p.get_string("none").as_deref(), Some(""));
    assert_eq!(t.get(&SongId("none".into())), None);
    t.look_up(&song("none", 200), &src).await;
    assert_eq!(src.smart_trim_calls(), 2);

    src.set_smart_trim("fail", None);
    t.look_up(&song("fail", 200), &src).await;
    assert!(!p.contains("fail"));
    t.look_up(&song("fail", 200), &src).await;
    assert_eq!(src.smart_trim_calls(), 4);
}

#[tokio::test]
async fn play_the_whole_song_keeps_smart_trims_away_for_good() {
    let (t, p, src) = setup();
    src.set_smart_trim(
        "abc",
        Some(Some(Trim {
            start_ms: 1_000,
            end_ms: None,
        })),
    );
    t.turn_off(&SongId("abc".into()));
    assert_eq!(p.get_string("abc").as_deref(), Some("off"));
    assert_eq!(t.get(&SongId("abc".into())), None);
    t.look_up(&song("abc", 240), &src).await;
    assert_eq!(src.smart_trim_calls(), 0);
}

#[tokio::test]
async fn local_radio_and_unknown_length_songs_are_never_asked() {
    let (t, _p, src) = setup();
    for s in [song("local:/x", 200), song("radio:1", 200), song("abc", 0)] {
        t.look_up(&s, &src).await;
    }
    assert_eq!(src.smart_trim_calls(), 0);
}
