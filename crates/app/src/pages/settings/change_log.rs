//! Settings group What's new: the desktop releases from GitHub, with the last list kept on disk.

use super::SettingsPage;
use crate::AppCx;
use crate::pages::kit::Job;
use engine::{El, TextStyle, Ui, col, div, row, text};
use std::sync::Arc;
use store::ChangeLogEntry;

pub struct ChangeLog {
    pub entries: Vec<ChangeLogEntry>,
    pub loading: bool,
    pub failed: bool,
    releases: Option<Arc<sources::updates::Releases>>,
    path: std::path::PathBuf,
    job: Option<Job<Option<Vec<ChangeLogEntry>>>>,
    asked: bool,
}

pub fn failed_text(empty: bool) -> String {
    if empty {
        "Couldn't reach GitHub. Try again when you're online.".into()
    } else {
        "Couldn't reach GitHub. Showing the last list.".into()
    }
}

pub fn have_this(version: &str, current: &str) -> bool {
    version == current
}

pub fn notes_text(notes: &str) -> &str {
    if notes.is_empty() { "No notes." } else { notes }
}

impl ChangeLog {
    pub fn new(cx: &AppCx) -> Self {
        let path = cx.store.paths.change_log();
        Self {
            entries: store::load_change_log(&path),
            loading: false,
            failed: false,
            // shortcut: its own client until AppCx has `sources` (requests.md)
            releases: Some(Arc::new(sources::updates::Releases::new(
                sources::Http::new(env!("CARGO_PKG_VERSION")),
                sources::updates::RELEASES_URL.into(),
            ))),
            path,
            job: None,
            asked: false,
        }
    }

    #[cfg(test)]
    pub fn with_releases(mut self, r: Arc<sources::updates::Releases>) -> Self {
        self.releases = Some(r);
        self
    }

    /// Fetches the list; ignored while one fetch is running.
    pub fn load(&mut self, cx: &AppCx) {
        if self.loading {
            return;
        }
        self.loading = true;
        let (releases, path) = (self.releases.clone(), self.path.clone());
        self.job = Some(Job::spawn(cx, async move {
            let json = releases?.fetch().await.ok()?;
            let list = store::parse_desktop_log(&json);
            let _ = store::save_change_log(&path, &list);
            Some(list)
        }));
    }

    fn poll(&mut self) {
        let Some(done) = self.job.as_mut().and_then(Job::take) else {
            return;
        };
        self.job = None;
        self.loading = false;
        self.failed = done.is_none();
        if let Some(list) = done {
            self.entries = list;
        }
    }
}

pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx, page: &'a mut SettingsPage) -> El<'a> {
    let log = &mut page.changes;
    if !log.asked {
        log.asked = true;
        log.load(cx);
    }
    log.poll();
    let th = *ui.theme();
    let mut out = col();
    if log.failed {
        let t = failed_text(log.entries.is_empty());
        out = out.child(text(t, TextStyle::albert(14.0, 400).color(th.ink(0.55))).margin(0.0, 0.0, 14.0, 0.0));
    } else if log.loading && log.entries.is_empty() {
        out = out.child(text("Loading…", TextStyle::albert(14.0, 400).color(th.ink(0.55))));
    }
    for e in &log.entries {
        let mut left = col()
            .w(150.0)
            .child(text(e.version.clone(), TextStyle::albert(16.0, 700).color(th.ink(1.0))));
        if let Some(d) = store::log_date(&e.date) {
            left = left.child(text(d, TextStyle::albert(13.0, 400).color(th.ink(0.55))));
        }
        if have_this(&e.version, env!("CARGO_PKG_VERSION")) {
            left = left.child(text("You have this", TextStyle::albert(13.0, 600).color(th.accent)));
        }
        let notes = text(
            notes_text(&e.notes).to_string(),
            TextStyle::albert(14.0, 400).color(th.ink(0.65)).line_height(1.6),
        );
        out = out.child(
            row()
                .gap(16.0)
                .align_start()
                .pad(16.0, 0.0, 16.0, 0.0)
                .child(left)
                .child(col().grow(1.0).min_w(0.0).child(notes)),
        );
        out = out.child(div().h(1.0).w_full().bg(th.ink(0.08)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_words() {
        assert_eq!(
            failed_text(true),
            "Couldn't reach GitHub. Try again when you're online."
        );
        assert_eq!(failed_text(false), "Couldn't reach GitHub. Showing the last list.");
    }

    #[test]
    fn current_version() {
        assert!(have_this("2.4.0", "2.4.0"));
        assert!(!have_this("2.3.0", "2.4.0"));
    }

    #[test]
    fn empty_notes() {
        assert_eq!(notes_text(""), "No notes.");
        assert_eq!(notes_text("• Fast"), "• Fast");
    }

    #[test]
    fn offline_load_fails_and_view_builds() {
        crate::testkit::with_fake_cx(|cx| {
            let mut p = SettingsPage::new(cx);
            let mut ui = engine::testing::ui_only();
            let _ = view(&mut ui, cx, &mut p);
            assert!(p.changes.loading);
        });
    }

    #[test]
    fn fetch_replaces_the_list_and_saves_it() {
        use std::io::{Read, Write};
        let body = r#"[{"tag_name":"desktop-v9.9.9","published_at":"2026-12-01T00:00:00Z","body":"- Fast"}]"#;
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", server.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut c, _) = server.accept().unwrap();
            let mut buf = [0; 2048];
            let _ = c.read(&mut buf);
            let _ = write!(
                c,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        });
        crate::testkit::with_fake_cx(|cx| {
            let mut log = ChangeLog::new(cx);
            log.failed = true;
            let http = sources::Http::new("test");
            log = log.with_releases(Arc::new(sources::updates::Releases::new(http, url)));
            log.load(cx);
            for _ in 0..200 {
                log.poll();
                if !log.loading {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            assert!(!log.loading && !log.failed);
            assert_eq!(log.entries.len(), 1);
            assert_eq!(log.entries[0].version, "9.9.9");
            assert_eq!(store::load_change_log(&log.path), log.entries);
        });
    }
}
