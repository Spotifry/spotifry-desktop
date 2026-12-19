use jiff::tz::TimeZone;
use model::{Song, SongId};
use std::fs;
use std::path::Path;
use store::{Db, ErrorLog, PrefsFile, Settings, StorageUse, is_fresh_install, measure_storage, size_text};

fn put(p: &Path, n: usize) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, vec![0u8; n]).unwrap();
}

#[test]
fn each_folder_counts_on_its_own() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    for (f, n) in [
        ("songs/a.m4a", 1000),
        ("songs/b.webm", 500),
        ("songs/a.jpg", 70),
        ("replay/x.m4a", 300),
        ("replay/parts.json", 20),
        ("music.db", 40),
        ("music.db-wal", 4),
        ("settings.json", 6),
        ("autoeq/big.txt", 9999),
    ] {
        put(&r.join(f), n);
    }
    let u = measure_storage(r, &r.join("replay"));
    assert_eq!(
        u,
        StorageUse {
            songs: 1500,
            covers: 70,
            replay: 320,
            database: 50
        }
    );
    assert_eq!(u.total(), 1940);
}

#[test]
fn an_empty_folder_is_zero() {
    let d = tempfile::tempdir().unwrap();
    let u = measure_storage(d.path(), &d.path().join("nope"));
    assert_eq!(u, StorageUse::default());
    assert_eq!(u.total(), 0);
}

#[test]
fn sizes_read_in_the_right_unit() {
    assert_eq!(size_text(512 << 10), "512 KB");
    assert_eq!(size_text(612 << 20), "612 MB");
    assert_eq!(size_text(3 << 29), "1.5 GB");
}

const T: i64 = 1_763_985_600_000;

fn log_in(d: &Path, max: u64) -> ErrorLog {
    ErrorLog::new(d.join("e.txt"), max)
}

#[test]
fn error_log_keeps_entries_in_order_with_the_time() {
    let d = tempfile::tempdir().unwrap();
    let log = log_in(d.path(), 64 * 1024);
    log.add("player", "Source error", T, &TimeZone::UTC);
    log.add("crash", "boom\n\tat x\n", T, &TimeZone::UTC);
    assert_eq!(
        log.text(),
        "2025-11-24 12:00:00 player: Source error\n2025-11-24 12:00:00 crash: boom\n\tat x\n"
    );
}

#[test]
fn error_log_stays_small_and_drops_the_oldest() {
    let d = tempfile::tempdir().unwrap();
    let log = log_in(d.path(), 1000);
    for i in 0..100 {
        log.add("tag", &format!("entry {i}"), T, &TimeZone::UTC);
    }
    let t = log.text();
    assert!(t.len() <= 1000);
    assert!(t.ends_with("tag: entry 99\n"));
    assert!(t.starts_with("2025-"));
}

#[test]
fn error_log_stays_small_with_wide_characters() {
    let d = tempfile::tempdir().unwrap();
    let log = log_in(d.path(), 1000);
    for i in 0..100 {
        log.add("tag", &format!("曲名の長いタイトル {i}"), T, &TimeZone::UTC);
    }
    assert!(log.text().len() <= 1000);
}

#[test]
fn error_report_starts_with_the_versions() {
    let d = tempfile::tempdir().unwrap();
    let log = log_in(d.path(), 1000);
    assert_eq!(
        log.report("2.0.0", "Linux x86_64"),
        "Spotifry 2.0.0 · Linux x86_64\n\nNothing logged yet.\n"
    );
}

#[test]
fn fresh_install_needs_nothing_played_saved_or_made() {
    let song = Song {
        id: SongId("abcdefghijk".into()),
        title: "t".into(),
        artist: "a".into(),
        duration_sec: 1,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    };
    let (s, db) = (Settings::new(PrefsFile::in_memory()), Db::open_in_memory());
    assert!(is_fresh_install(&s, &db).unwrap());
    db.record_played(&song, 5).unwrap();
    assert!(!is_fresh_install(&s, &db).unwrap());
    let (s, db) = (Settings::new(PrefsFile::in_memory()), Db::open_in_memory());
    s.mark_first_launch_seen();
    assert!(!is_fresh_install(&s, &db).unwrap());
}
