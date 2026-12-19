use platform::log::{crash_header, keep_last_crash};

#[test]
fn panic_hook_line() {
    assert_eq!(
        crash_header("2.4.0", "linux", "09:12:05"),
        "09:12:05 window crashed (2.4.0, linux):"
    );
}

#[test]
fn last_crash_is_kept() {
    let d = tempfile::tempdir().unwrap();
    let last = d.path().join("last.log");
    std::fs::write(&last, "start\n").unwrap();
    keep_last_crash(d.path());
    assert!(!d.path().join("last-crash.log").exists());
    std::fs::write(&last, format!("{}\nboom\n", crash_header("2.4.0", "linux", "09:12:05"))).unwrap();
    keep_last_crash(d.path());
    assert!(
        std::fs::read_to_string(d.path().join("last-crash.log"))
            .unwrap()
            .contains("boom")
    );
}
