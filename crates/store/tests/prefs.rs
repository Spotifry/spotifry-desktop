use serde_json::Value;
use std::fs;
use store::{PrefValue, PrefsFile};

const FIXTURE: &str = include_str!("fixtures/kotlin-settings.json");

#[test]
fn values_come_back_with_their_types() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("p.json");
    PrefsFile::open(f.clone())
        .edit()
        .put_bool("b", true)
        .put_int("i", 6)
        .put_long("l", 1 << 40)
        .put_float("f", 1.5)
        .put_string("s", Some("x"))
        .put_set("set", &["a".into(), "b".into()])
        .commit()
        .unwrap();
    let again = PrefsFile::open(f);
    assert!(again.get_bool("b", false));
    assert_eq!(again.get_int("i", 0), 6);
    assert_eq!(again.get_long("l", 0), 1 << 40);
    assert_eq!(again.get_float("f", 0.0), 1.5);
    assert_eq!(again.get_string("s").as_deref(), Some("x"));
    assert_eq!(again.get_set("set").unwrap(), vec!["a".to_string(), "b".to_string()]);
    assert_eq!(again.get("i"), Some(PrefValue::Int(6)));
    assert_eq!(again.get("f"), Some(PrefValue::Float(1.5)));
    assert!(again.contains("s"));
}

#[test]
fn wrong_type_reads_as_default() {
    let p = PrefsFile::in_memory();
    p.edit().put_long("x", 5).put_int("y", 1).commit().unwrap();
    assert_eq!(p.get_int("x", 7), 7);
    assert_eq!(p.get_string("y"), None);
    assert_eq!(p.get_set("y"), None);
    assert!(p.get_bool("y", true));
}

#[test]
fn missing_file_is_empty() {
    assert!(PrefsFile::open("/nonexistent/x.json".into()).all().is_empty());
}

#[test]
fn broken_file_is_moved_aside() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("p.json");
    fs::write(&f, "{nope").unwrap();
    let p = PrefsFile::open(f.clone());
    assert!(p.all().is_empty());
    assert_eq!(fs::read_to_string(dir.path().join("p.json.broken")).unwrap(), "{nope");
    assert!(!f.exists());
    p.edit().put_int("a", 1).commit().unwrap();
    assert!(
        serde_json::from_str::<Value>(&fs::read_to_string(&f).unwrap())
            .unwrap()
            .is_object()
    );
}

#[test]
fn remove_and_clear_reach_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("p.json");
    let p = PrefsFile::open(f.clone());
    p.edit().put_int("a", 1).put_int("b", 2).commit().unwrap();
    p.edit().remove("a").commit().unwrap();
    let keys: Vec<_> = PrefsFile::open(f.clone()).all().into_keys().collect();
    assert_eq!(keys, vec!["b".to_string()]);
    p.edit().clear().commit().unwrap();
    assert!(PrefsFile::open(f).all().is_empty());
}

#[test]
fn kotlin_file_round_trips_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("settings.json");
    fs::write(&f, FIXTURE).unwrap();
    PrefsFile::open(f.clone())
        .edit()
        .put_int("fade_seconds", 8)
        .commit()
        .unwrap();
    let before: Value = serde_json::from_str(FIXTURE).unwrap();
    let mut after: Value = serde_json::from_str(&fs::read_to_string(&f).unwrap()).unwrap();
    assert_eq!(after["fade_seconds"], serde_json::json!({"type": "int", "value": 8}));
    after["fade_seconds"] = before["fade_seconds"].clone();
    assert_eq!(after, before);
}

#[test]
fn bad_entry_is_kept_raw() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("settings.json");
    fs::write(&f, FIXTURE).unwrap();
    let p = PrefsFile::open(f);
    assert!(matches!(p.get("big"), Some(PrefValue::Raw(_))));
    assert_eq!(p.get_int("big", 1), 1);
    assert!(matches!(p.get("odd"), Some(PrefValue::Raw(_))));
    assert!(matches!(p.get("future"), Some(PrefValue::Raw(_))));
    assert_eq!(p.get("speed"), Some(PrefValue::Float(1.25)));
    assert_eq!(
        p.get("not_suggested"),
        Some(PrefValue::Set(vec!["a1".into(), "b2".into()]))
    );
}

#[test]
fn save_goes_through_tmp() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("p.json");
    PrefsFile::open(f.clone()).edit().put_int("a", 1).commit().unwrap();
    assert!(!dir.path().join("p.json.tmp").exists());
    assert!(serde_json::from_str::<Value>(&fs::read_to_string(&f).unwrap()).is_ok());
}

#[test]
fn changes_counter_moves_on_commit() {
    let p = PrefsFile::in_memory();
    let rx = p.changes();
    let v = *rx.borrow();
    p.edit().put_int("a", 1).commit().unwrap();
    assert!(*rx.borrow() > v);
}

#[test]
fn disk_error_keeps_memory() {
    let dir = tempfile::tempdir().unwrap();
    let blocker = dir.path().join("file");
    fs::write(&blocker, "").unwrap();
    let p = PrefsFile::open(blocker.join("p.json"));
    assert!(p.edit().put_int("a", 1).commit().is_err());
    assert_eq!(p.get_int("a", 0), 1);
}
