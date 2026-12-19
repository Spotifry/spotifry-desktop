//! The crash log: a window that crashed leaves `last-crash.log` next to `last.log`.

use std::path::Path;

const MARK: &str = " crashed (";

/// `<time> window crashed (<version>, <os>):`
pub fn crash_header(version: &str, os: &str, time: &str) -> String {
    format!("{time} window crashed ({version}, {os}):")
}

/// Copies the last run's `last.log` to `last-crash.log` when that run crashed. Call before `last.log` is rewritten.
pub fn keep_last_crash(data_dir: &Path) {
    let last = data_dir.join("last.log");
    if std::fs::read_to_string(&last).is_ok_and(|t| t.contains(MARK)) {
        let _ = std::fs::copy(&last, data_dir.join("last-crash.log"));
    }
}

/// A panic writes the header, its message and a backtrace to stderr, then the previous hook runs.
pub fn install_panic_hook(version: &'static str) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let time = chrono::Local::now().format("%H:%M:%S").to_string();
        eprintln!(
            "{}\n{info}\n{}",
            crash_header(version, std::env::consts::OS, &time),
            std::backtrace::Backtrace::force_capture()
        );
        previous(info);
    }));
}
