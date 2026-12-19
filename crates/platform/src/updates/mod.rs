//! Asks GitHub whether a newer version is out and installs it from inside the app: on Linux the new AppImage is
//! downloaded next to the running one and moved over it; on Windows the new .msi is downloaded and run; elsewhere
//! (and wherever that can't work) the release page opens.

mod install;
mod release;
mod version;
mod view;

use crate::{BoxFut, links};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

pub use install::{InstallKind, Opener, install_kind};
pub use release::{System, asset_name, newest_release, newest_release_for};
pub use version::is_newer;
pub use view::{UpdateAction, UpdateView, checked_text};

const DAY_MS: i64 = 86_400_000;

/// A desktop release on GitHub: its version, its page, and this system's file with its size and checksum (when GitHub gives them).
#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub page: String,
    pub file: String,
    pub size: u64,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Working,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    pub text: String,
    pub step: Step,
}

/// Gives GitHub's release list as JSON text; errors as text.
pub type ReleaseList = Arc<dyn Fn() -> BoxFut<Result<String, String>> + Send + Sync>;

/// What the install looks at; tests give their own.
#[derive(Debug, Clone)]
pub struct Env {
    pub sys: System,
    pub appimage: Option<String>,
    pub exe_dir: PathBuf,
    pub temp_dir: PathBuf,
}

impl Env {
    pub fn detect() -> Env {
        Env {
            sys: System::current(),
            appimage: std::env::var("APPIMAGE").ok(),
            exe_dir: std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(PathBuf::from))
                .unwrap_or_default(),
            temp_dir: std::env::temp_dir(),
        }
    }
}

struct Inner {
    rt: tokio::runtime::Handle,
    http: reqwest::Client,
    current: &'static str,
    list: ReleaseList,
    trusted: String,
    env: Env,
    opener: Opener,
    available: watch::Sender<Option<Release>>,
    checking: watch::Sender<bool>,
    last_checked: watch::Sender<i64>,
    progress: watch::Sender<Option<Progress>>,
    /// What `finish` starts, left by a finished install.
    after: Mutex<Vec<String>>,
}

pub struct Updates {
    inner: Arc<Inner>,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

impl Updates {
    pub fn new(
        rt: tokio::runtime::Handle,
        http: reqwest::Client,
        current: &'static str,
        last_checked: i64,
        list: ReleaseList,
    ) -> Self {
        Updates {
            inner: Arc::new(Inner {
                rt,
                http,
                current,
                list,
                trusted: links::TRUSTED_DOWNLOADS.into(),
                env: Env::detect(),
                opener: Arc::new(crate::files::open_url),
                available: watch::channel(None).0,
                checking: watch::channel(false).0,
                last_checked: watch::channel(last_checked).0,
                progress: watch::channel(None).0,
                after: Mutex::new(Vec::new()),
            }),
        }
    }

    fn edit(self, f: impl FnOnce(&mut Inner)) -> Self {
        let mut inner = Arc::try_unwrap(self.inner).unwrap_or_else(|_| panic!("set up before use"));
        f(&mut inner);
        Updates { inner: Arc::new(inner) }
    }

    /// Tests: only files starting with `prefix` are downloaded.
    pub fn with_trusted(self, prefix: &str) -> Self {
        self.edit(|i| i.trusted = prefix.into())
    }

    /// Tests: pretend to be another system or folder layout.
    pub fn with_env(self, env: Env) -> Self {
        self.edit(|i| i.env = env)
    }

    /// Tests: what opening a page does.
    pub fn with_opener(self, opener: Opener) -> Self {
        self.edit(|i| i.opener = opener)
    }

    pub fn check(&self) {
        let me = self.inner.clone();
        self.inner.rt.spawn(async move { me.check().await });
    }

    /// Asks only when the last answer is more than a day old.
    pub fn check_daily(&self, now_ms: i64) {
        if now_ms - *self.inner.last_checked.borrow() > DAY_MS {
            self.check();
        }
    }

    /// [`check`](Self::check), finished when GitHub has answered.
    pub async fn check_now(&self) {
        self.inner.check().await
    }

    pub fn install(&self, r: &Release) {
        let (me, r) = (self.inner.clone(), r.clone());
        self.inner.rt.spawn(async move { me.install(&r).await });
    }

    /// [`install`](Self::install), finished when the file is in place or it failed.
    pub async fn install_now(&self, r: &Release) {
        self.inner.install(r).await
    }

    /// Starts what `install` left ready: the new version, or the installer. The caller quits right after.
    pub fn finish(&self) {
        let cmd = self.inner.after.lock().unwrap().clone();
        let Some((program, args)) = cmd.split_first() else {
            return;
        };
        let mut c = std::process::Command::new(program);
        c.args(args);
        if program == "sh" {
            c.env("SPOTIFRY_RELAUNCH", "1");
        }
        if let Err(e) = c.spawn() {
            tracing::warn!("couldn't start {program}: {e}");
        }
    }

    pub fn open_page(&self, r: &Release) {
        (self.inner.opener)(&r.page)
    }

    pub fn available(&self) -> watch::Receiver<Option<Release>> {
        self.inner.available.subscribe()
    }

    pub fn checking(&self) -> watch::Receiver<bool> {
        self.inner.checking.subscribe()
    }

    /// When GitHub last answered, ms since 1970; 0 if never. The app saves it as `desktop_update_checked`.
    pub fn last_checked(&self) -> watch::Receiver<i64> {
        self.inner.last_checked.subscribe()
    }

    pub fn progress(&self) -> watch::Receiver<Option<Progress>> {
        self.inner.progress.subscribe()
    }

    /// The Settings row: the line and the one action it offers.
    pub fn view(&self) -> UpdateView {
        let i = &self.inner;
        let (available, checking) = (i.available.borrow().clone(), *i.checking.borrow());
        let progress = i.progress.borrow().clone();
        let note = match (&progress, checking, &available) {
            (Some(p), ..) => p.text.clone(),
            (None, true, _) => "Checking…".into(),
            (None, false, Some(r)) => format!("{} is out", r.version),
            _ => checked_text(*i.last_checked.borrow()),
        };
        let action = match progress.map(|p| p.step) {
            Some(Step::Working) => UpdateAction::Nothing,
            Some(Step::Done) if i.env.sys == System::Windows => UpdateAction::Install,
            Some(Step::Done) => UpdateAction::Restart,
            _ if available.is_some() => UpdateAction::Update,
            _ if !checking => UpdateAction::CheckNow,
            _ => UpdateAction::Nothing,
        };
        UpdateView {
            line: format!("Version {} · {note}", i.current),
            action,
        }
    }
}

impl Inner {
    async fn check(&self) {
        if !self.checking.send_if_modified(|c| !std::mem::replace(c, true)) {
            return;
        }
        // offline or GitHub busy: the old answer stands, and the next start asks again
        if let Ok(text) = (self.list)().await {
            let found = newest_release(&text, self.env.sys).filter(|r| is_newer(&r.version, self.current));
            self.available.send_replace(found);
            self.last_checked.send_replace(now_ms());
        }
        self.checking.send_replace(false);
    }

    fn open_page(&self, r: &Release) {
        (self.opener)(&r.page)
    }

    async fn install(&self, r: &Release) {
        if self.progress.borrow().as_ref().is_some_and(|p| p.step == Step::Working) {
            return;
        }
        let kind = install_kind(self.env.sys, self.env.appimage.as_deref(), &self.env.exe_dir);
        if !r.file.starts_with(&self.trusted) || kind == InstallKind::OpenPage {
            return self.open_page(r);
        }
        let working = |text: String| {
            Some(Progress {
                text,
                step: Step::Working,
            })
        };
        self.progress.send_replace(working("Downloading…".into()));
        let target = match &kind {
            InstallKind::AppImage(p) => {
                let mut name = p.file_name().unwrap_or_default().to_os_string();
                name.push(".new");
                p.with_file_name(name)
            }
            _ => self
                .env
                .temp_dir
                .join(asset_name(&r.version, System::Windows, "x86_64")),
        };
        let mut last = 101;
        let got = install::download(&self.http, r, &target, |pct| {
            if pct != last {
                last = pct;
                self.progress.send_replace(working(format!("Downloading {pct}%")));
            }
        })
        .await;
        let done = got.and_then(|()| match &kind {
            InstallKind::AppImage(running) => {
                install::swap_in(&target, running)?;
                let run = running.to_string_lossy().into_owned();
                *self.after.lock().unwrap() = ["sh", "-c", "sleep 1; exec \"$0\"", &run].map(String::from).to_vec();
                Ok(format!("Updated to {}", r.version))
            }
            _ => {
                let path = target.to_string_lossy().into_owned();
                *self.after.lock().unwrap() = ["msiexec", "/i", &path, "/passive"].map(String::from).to_vec();
                Ok("Ready to install".into())
            }
        });
        match done {
            Ok(text) => self.progress.send_replace(Some(Progress { text, step: Step::Done })),
            Err(e) => {
                // a download that broke off, or a failed swap, leaves no half file behind
                let _ = std::fs::remove_file(&target);
                let text = format!("Couldn't update here: {e}");
                self.open_page(r);
                self.progress.send_replace(Some(Progress {
                    text,
                    step: Step::Failed,
                }))
            }
        };
    }
}
