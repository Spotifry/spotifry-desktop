use platform::tray::{menu_labels, tray_icon_rgba};

#[test]
fn menu_words() {
    assert_eq!(menu_labels(true), ["Open Spotifry", "Pause", "Next", "Quit"]);
    assert_eq!(menu_labels(false)[1], "Play");
}

// Under dbus-run-session nothing owns the watcher.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a session bus with no tray watcher: run under dbus-run-session"]
fn no_watcher_means_no_tray() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    assert!(!platform::tray::tray_supported(rt.handle()));
}

#[test]
fn icon_pixels() {
    assert_eq!(tray_icon_rgba(32).len(), 32 * 32 * 4);
}
