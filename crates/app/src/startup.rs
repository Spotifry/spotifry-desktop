//! The start order (06.2): folders, the log, the runtime, the services, the window.

use crate::{Post, Services, SpotifryApp, UserEvent};
use engine::{El, TextStyle, Ui, WindowCtl, WindowOptions, col, id, text};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub fn data_dir() -> PathBuf {
    store::DataPaths::system().root
}

pub fn cache_dir() -> PathBuf {
    store::DataPaths::system().cache_root
}

/// The heading and the body of the start-failed window.
pub fn start_failed_text(error: Option<&str>) -> (&'static str, String) {
    (
        "Spotifry couldn't start",
        format!(
            "Something went wrong while starting: {}",
            error.unwrap_or("unknown error")
        ),
    )
}

/// `HH:MM:SS`, UTC.
fn clock() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    format!("{:02}:{:02}:{:02}", secs / 3600 % 24, secs / 60 % 60, secs % 60)
}

/// Everything written to the log or to stderr by a panic also goes to `last.log`, which is rewritten each start; this
/// app's warnings, errors and crashes also go to the error log that Settings → About copies.
struct Tee(Mutex<Option<std::fs::File>>, store::ErrorLog);

impl Tee {
    fn problem(&self, tag: &str, message: &str) {
        let now = jiff::Timestamp::now().as_millisecond();
        self.1.add(tag, message, now, &jiff::tz::TimeZone::system());
    }

    fn line(&self, line: &str) {
        let line = format!("{} {line}\n", clock());
        eprint!("{line}");
        if let Some(f) = self.0.lock().unwrap().as_mut() {
            let _ = f.write_all(line.as_bytes());
        }
    }
}

impl log::Log for Tee {
    fn enabled(&self, m: &log::Metadata) -> bool {
        shown(m.target(), m.level())
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            self.line(&format!("{}: {}", r.level(), r.args()));
            if r.level() <= log::Level::Warn && ours(r.target()) {
                self.problem(r.target(), &r.args().to_string());
            }
        }
    }
    fn flush(&self) {}
}

/// Info lines from this app's crates; other crates only warn, since the bus library logs every call at info.
fn shown(target: &str, level: log::Level) -> bool {
    level
        <= if ours(target) {
            log::Level::Info
        } else {
            log::Level::Warn
        }
}

fn ours(target: &str) -> bool {
    matches!(
        target.split("::").next(),
        Some("app" | "audio" | "engine" | "model" | "platform" | "sources" | "store" | "spotifry")
    )
}

fn keep_log(dir: &std::path::Path) {
    let file = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::File::create(dir.join("last.log")))
        .ok();
    // the same file as `store::DataPaths::error_log`, which the store opens later from the same folder
    let errors = store::ErrorLog::new(dir.join("error_log.txt"), 64 * 1024);
    let tee: &'static Tee = Box::leak(Box::new(Tee(Mutex::new(file), errors)));
    let _ = log::set_logger(tee).map(|()| log::set_max_level(log::LevelFilter::Info));
    // the platform's hook (installed after this one) prints the same to stderr, so only the file is written here
    std::panic::set_hook(Box::new(move |info| {
        let header = platform::log::crash_header(env!("CARGO_PKG_VERSION"), std::env::consts::OS, &clock());
        tee.problem("crash", &info.to_string());
        if let Some(f) = tee.0.lock().unwrap().as_mut() {
            let _ = writeln!(f, "{header}\n{info}\n{}", std::backtrace::Backtrace::force_capture());
        }
    }));
}

/// Set once the window exists, so a message posted before that wakes nothing.
type LateWaker = Arc<Mutex<Option<engine::Waker>>>;

fn make_post() -> (Post, tokio::sync::mpsc::UnboundedReceiver<UserEvent>, LateWaker) {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let late: LateWaker = Arc::default();
    let l = late.clone();
    let wake = Arc::new(move || {
        if let Some(w) = l.lock().unwrap().as_ref() {
            w.wake();
        }
    });
    (Post::new(tx, wake), rx, late)
}

/// A 720 x 480 window that says what went wrong; the text can be selected and scrolls.
struct StartFailed(String);

impl engine::App for StartFailed {
    fn frame<'a>(&'a mut self, ui: &mut Ui, _win: &mut WindowCtl) -> El<'a> {
        let ink = ui.theme().ink;
        let ink2 = ui.theme().ink(0.7);
        let (heading, _) = start_failed_text(None);
        col()
            .grow(1.0)
            .pad(40.0, 40.0, 40.0, 40.0)
            .gap(12.0)
            .child(text(heading, TextStyle::albert(28.0, 700).color(ink)))
            .child(
                col().grow(1.0).scroll_y(id("start-failed-scroll")).child(
                    text(
                        &self.0,
                        TextStyle::albert(15.0, 400).color(ink2).line_height(22.0 / 15.0),
                    )
                    .selectable(id("start-failed-text")),
                ),
            )
    }
}

fn log_step(what: &str) {
    log::info!("start: {what}");
}

fn run_options(
    rt: &tokio::runtime::Handle,
    window: WindowOptions,
    folders: crate::covers::Folders,
) -> engine::RunOptions {
    let fetcher = crate::covers::CoverFetcher {
        http: sources::Http::new(env!("CARGO_PKG_VERSION")),
        rt: rt.clone(),
        folders,
    };
    let rt = rt.clone();
    engine::RunOptions {
        window,
        fetcher: Arc::new(fetcher),
        spawn: Arc::new(move |job| drop(rt.spawn_blocking(job))),
    }
}

/// The whole program.
pub fn run() -> anyhow::Result<()> {
    // (1)
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("spotifry {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    // (2) one copy
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut guard = match platform::instance::acquire(&data_dir(), &args) {
        platform::instance::Outcome::Primary(g) => g,
        platform::instance::Outcome::Secondary { told } => {
            if !told {
                platform::instance::show_already_open();
            }
            return Ok(());
        }
    };
    // (3) a crashed run's log is kept before this run rewrites it
    platform::log::keep_last_crash(&data_dir());
    keep_log(&data_dir());
    platform::log::install_panic_hook(env!("CARGO_PKG_VERSION"));
    log_step("log open");
    // (4)
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    // the window system libraries (D-Bus) look for a runtime on this thread
    let _in_rt = rt.enter();
    let (post, inbox, late) = make_post();
    // (5) to (7)
    log_step("opening the store, sources and player");
    let started = Services::start(rt.handle(), post.clone());
    let result = match started {
        Ok(services) => {
            log_step("opening the window");
            let handle = rt.handle().clone();
            let restart_post = post.clone();
            let folders: crate::covers::Folders = Arc::default();
            let shared = folders.clone();
            let desktop = crate::desktop::DesktopServices::start(&services, &mut guard);
            engine::run(
                run_options(&handle, WindowOptions::default(), folders),
                move |win, _ui| {
                    *late.lock().unwrap() = Some(win.waker());
                    let mut state = crate::AppState::new(sound(&services));
                    state.ui.volume = crate::Volume::new(services.store.settings.volume() as f32);
                    // the key missing means hidden until the panel is opened once
                    state.ui.panel_pref = services.store.prefs.get_bool("desktop_side_panel", false);
                    state.ui.playlist_grid = services.store.settings.playlist_grid();
                    state.ui.mini_wide = services.store.settings.mini_wide();
                    state.ui.mini_skin = services.store.settings.mini_skin();
                    state.ui.mini_eq = services.store.settings.mini_eq();
                    state.ui.mini_pl = services.store.settings.mini_pl();
                    let root = &services.store.paths.root;
                    if let Some(name) = crate::window::skin_store::migrate(root) {
                        services.store.settings.set_mini_skin_name(Some(&name));
                    }
                    state.ui.skin_name = services.store.settings.mini_skin_name();
                    // a missing or damaged file leaves our own look
                    state.ui.skin = (state.ui.skin_name.as_deref())
                        .and_then(|n| crate::window::skin_store::load(root, n).ok())
                        .map(Arc::new);
                    state.ui.grid_tile =
                        crate::pages::song_list::zoom_tile(services.store.settings.grid_tile() as f32, 0.0);
                    state.ui.space_tip_done = services.store.settings.space_tip_shown();
                    let mut app = SpotifryApp::new(state, services, inbox);
                    app.cover_folders = Some(shared);
                    app.desktop = Some(desktop);
                    // the first launch's own arguments go the way a later launch's do
                    if !args.is_empty() {
                        app.queue.push(crate::Msg::Desktop(crate::desktop::Msg::Event(
                            platform::DesktopEvent::Open(platform::instance::absolute_args(
                                &args,
                                &std::env::current_dir().unwrap_or_default(),
                            )),
                        )));
                    }
                    app.restart = Some(Box::new(move || Services::start(&handle, restart_post.clone())));
                    app
                },
            )
            .map_err(anyhow::Error::from)
        }
        Err(e) => {
            log::error!("start failed: {e:#}");
            let window = WindowOptions {
                size: (720.0, 480.0),
                min_size: (720.0, 480.0),
                ..WindowOptions::default()
            };
            let body = start_failed_text(Some(&format!("{e:#}"))).1;
            engine::run(run_options(rt.handle(), window, Arc::default()), move |_, _| {
                StartFailed(body)
            })
            .map_err(anyhow::Error::from)
        }
    };
    log_step("closed");
    rt.shutdown_background();
    result
}

fn sound(services: &Services) -> audio::SoundSettings {
    audio::SoundSettings::read(&crate::wiring::PrefsAdapter(services.store.prefs.clone()))
}

#[cfg(test)]
mod tests {
    use log::Level;

    #[test]
    fn other_crates_only_warn() {
        assert!(super::shown("app::startup", Level::Info));
        assert!(!super::shown("zbus::connection", Level::Info));
        assert!(super::shown("zbus::connection", Level::Warn));
        assert!(!super::shown("app::startup", Level::Debug));
    }
}
