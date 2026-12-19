use jiff::{Timestamp, tz::TimeZone};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// The last warnings and crashes in one small file, for pasting into a bug report. Nothing is sent anywhere.
#[derive(Clone)]
pub struct ErrorLog {
    file: PathBuf,
    max_bytes: u64,
    lock: Arc<Mutex<()>>,
}

impl ErrorLog {
    pub fn new(path: PathBuf, max_bytes: u64) -> ErrorLog {
        ErrorLog {
            file: path,
            max_bytes,
            lock: Arc::new(Mutex::new(())),
        }
    }

    /// Adds one entry stamped `now` (ms) in `tz`; past `max_bytes` the older part goes, cut at a line. Errors are ignored.
    pub fn add(&self, tag: &str, message: &str, now: i64, tz: &TimeZone) {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let _ = self.append(tag, message, now, tz);
    }

    fn append(&self, tag: &str, message: &str, now: i64, tz: &TimeZone) -> std::io::Result<()> {
        let at = Timestamp::from_millisecond(now).map_err(std::io::Error::other)?;
        let stamp = at.to_zoned(tz.clone()).strftime("%Y-%m-%d %H:%M:%S");
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&self.file)?;
        writeln!(f, "{stamp} {tag}: {}", message.trim_end())?;
        drop(f);
        if std::fs::metadata(&self.file)?.len() > self.max_bytes {
            let text = std::fs::read_to_string(&self.file)?;
            // counted in characters, which can be up to 4 bytes each
            let keep = (self.max_bytes / 4) as usize;
            let skip = text.chars().count().saturating_sub(keep);
            let tail: String = text.chars().skip(skip).collect();
            let tail = tail.split_once('\n').map_or(tail.as_str(), |(_, rest)| rest);
            std::fs::write(&self.file, tail)?;
        }
        Ok(())
    }

    pub fn text(&self) -> String {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        std::fs::read_to_string(&self.file).unwrap_or_default()
    }

    pub fn clear(&self) {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let _ = std::fs::remove_file(&self.file);
    }

    /// What gets copied: the versions a bug report needs, then the log.
    pub fn report(&self, app: &str, system: &str) -> String {
        let text = self.text();
        let body = if text.is_empty() {
            "Nothing logged yet.\n"
        } else {
            &text
        };
        format!("Spotifry {app} · {system}\n\n{body}")
    }
}
