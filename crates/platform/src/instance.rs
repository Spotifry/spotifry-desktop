//! One copy of the app: a lock file, a loopback listener, and a line sent from a second launch.
//! File names match the Kotlin app (`app.lock`, `app.port`) so the two exclude each other.

use crate::{DesktopEvent, EventTx, Wake};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const RELAUNCH_ENV: &str = "SPOTIFRY_RELAUNCH";
const IO_TIMEOUT: Duration = Duration::from_millis(500);
const PORT_WAIT: Duration = Duration::from_millis(500);
const STEP: Duration = Duration::from_millis(25);
const MAX_LINE: u64 = 65_536;

pub enum Outcome {
    Primary(Guard),
    /// Another copy holds the lock. `told` is false when it could not be reached: the caller shows `show_already_open()`.
    Secondary {
        told: bool,
    },
}

/// Holds `app.lock` for the whole run; dropping it stops the listener and removes `app.port` and `app.token`.
pub struct Guard {
    // Kept open on purpose: closing any descriptor of the file drops a POSIX lock.
    _lock: Option<File>,
    dir: PathBuf,
    listener: Option<TcpListener>,
    port: u16,
    token: String,
    shutdown: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Guard {
    fn bare(lock: Option<File>, dir: &Path) -> Self {
        Guard {
            _lock: lock,
            dir: dir.to_path_buf(),
            listener: None,
            port: 0,
            token: String::new(),
            shutdown: Arc::new(AtomicBool::new(false)),
            thread: None,
        }
    }

    /// Starts answering later launches: `Raise`, then `Open(args)`.
    pub fn listen(&mut self, events: EventTx, wake: Wake) {
        let Some(listener) = self.listener.take() else { return };
        let token = self.token.clone();
        let shutdown = self.shutdown.clone();
        self.thread = thread::Builder::new()
            .name("instance".into())
            .spawn(move || serve(listener, token, shutdown, events, wake))
            .ok();
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        if self.thread.is_some() {
            // Wakes the blocking accept so the thread can see the flag.
            let _ = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], self.port)), IO_TIMEOUT);
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        if self.port != 0 {
            let _ = fs::remove_file(self.dir.join("app.port"));
            let _ = fs::remove_file(self.dir.join("app.token"));
        }
    }
}

enum Lock {
    Got(File),
    Held,
    /// The disk can't lock: the app starts anyway, as the Kotlin one does.
    Failed,
}

#[cfg(unix)]
fn try_lock(file: File) -> Lock {
    use std::os::fd::AsRawFd;
    // SAFETY: a zeroed flock is valid; fcntl only reads it.
    let mut fl: libc::flock = unsafe { std::mem::zeroed() };
    fl.l_type = libc::F_WRLCK as _;
    fl.l_whence = libc::SEEK_SET as _;
    // SAFETY: the descriptor is open for the whole call.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLK, &fl) } == 0 {
        return Lock::Got(file);
    }
    match std::io::Error::last_os_error().raw_os_error() {
        Some(libc::EACCES) | Some(libc::EAGAIN) => Lock::Held,
        _ => Lock::Failed,
    }
}

#[cfg(not(unix))]
fn try_lock(file: File) -> Lock {
    match file.try_lock() {
        Ok(()) => Lock::Got(file),
        Err(fs::TryLockError::WouldBlock) => Lock::Held,
        Err(_) => Lock::Failed,
    }
}

/// Relative paths become absolute against `cwd`; links stay as they are.
pub fn absolute_args(args: &[String], cwd: &Path) -> Vec<String> {
    args.iter()
        .map(|a| {
            if a.contains("://") || Path::new(a).is_absolute() {
                a.clone()
            } else {
                cwd.join(a).to_string_lossy().into_owned()
            }
        })
        .collect()
}

pub fn acquire(data_dir: &Path, args: &[String]) -> Outcome {
    if fs::create_dir_all(data_dir).is_err() {
        return Outcome::Primary(Guard::bare(None, data_dir));
    }
    let relaunch = std::env::var(RELAUNCH_ENV).is_ok_and(|v| v == "1");
    let deadline = Instant::now()
        + if relaunch {
            Duration::from_secs(5)
        } else {
            Duration::ZERO
        };
    loop {
        let Ok(file) = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(data_dir.join("app.lock"))
        else {
            return Outcome::Primary(Guard::bare(None, data_dir));
        };
        match try_lock(file) {
            Lock::Got(f) => return Outcome::Primary(bind(f, data_dir)),
            Lock::Failed => return Outcome::Primary(Guard::bare(None, data_dir)),
            Lock::Held if Instant::now() < deadline => thread::sleep(Duration::from_millis(100)),
            Lock::Held => {
                return Outcome::Secondary {
                    told: tell_running(data_dir, args),
                };
            }
        }
    }
}

// Even if binding fails, the lock stays held so a second copy still can't overlap.
fn bind(lock: File, dir: &Path) -> Guard {
    let mut g = Guard::bare(Some(lock), dir);
    let Ok(listener) = TcpListener::bind("127.0.0.1:0") else {
        return g;
    };
    let Ok(addr) = listener.local_addr() else { return g };
    let token = format!("{:032x}", rand::random::<u128>());
    let _ = fs::write(dir.join("app.port"), addr.port().to_string());
    write_token(&dir.join("app.token"), &format!("{token}\n{}\n", std::process::id()));
    g.listener = Some(listener);
    g.port = addr.port();
    g.token = token;
    g
}

fn write_token(path: &Path, text: &str) {
    let mut o = OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    if let Ok(mut f) = o.open(path) {
        let _ = f.write_all(text.as_bytes());
    }
}

fn read_port(dir: &Path) -> Option<u16> {
    let end = Instant::now() + PORT_WAIT;
    loop {
        if let Some(p) = fs::read_to_string(dir.join("app.port"))
            .ok()
            .and_then(|t| t.trim().parse().ok())
        {
            return Some(p);
        }
        if Instant::now() >= end {
            return None;
        }
        thread::sleep(STEP);
    }
}

fn tell_running(dir: &Path, args: &[String]) -> bool {
    let Some(port) = read_port(dir) else { return false };
    let tok = fs::read_to_string(dir.join("app.token")).ok();
    let mut lines = tok.as_deref().unwrap_or("").lines();
    let token = lines.next().map(str::trim).filter(|t| !t.is_empty());
    #[cfg(windows)]
    if let Some(pid) = lines.next().and_then(|l| l.trim().parse::<u32>().ok()) {
        // A background process may not take focus unless the new copy allows it first.
        #[link(name = "user32")]
        unsafe extern "system" {
            fn AllowSetForegroundWindow(pid: u32) -> i32;
        }
        // SAFETY: plain Win32 call with a process id.
        unsafe { AllowSetForegroundWindow(pid) };
    }
    let Ok(mut s) = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), IO_TIMEOUT) else {
        return false;
    };
    // Connecting is enough: the Kotlin copy just accepts and closes.
    let Some(token) = token else { return true };
    let _ = s.set_read_timeout(Some(IO_TIMEOUT));
    let _ = s.set_write_timeout(Some(IO_TIMEOUT));
    let cwd = std::env::current_dir().unwrap_or_default();
    let json = serde_json::to_string(&absolute_args(args, &cwd)).unwrap_or_else(|_| "[]".into());
    let mut line = format!("RAISE {token} {json}");
    let act = ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| clean(v)));
    if let Some(a) = act {
        line = format!("{line}\t{a}");
    }
    if s.write_all(format!("{line}\n").as_bytes()).is_ok() {
        let mut reply = String::new();
        let _ = BufReader::new(&s).read_line(&mut reply);
    }
    true
}

fn clean(t: &str) -> bool {
    !t.trim().is_empty() && !t.contains(['\r', '\n', '\0', '\t'])
}

fn serve(listener: TcpListener, token: String, shutdown: Arc<AtomicBool>, events: EventTx, wake: Wake) {
    for conn in listener.incoming() {
        if shutdown.load(Ordering::Acquire) {
            break;
        }
        let Ok(mut s) = conn else { continue };
        let _ = s.set_read_timeout(Some(IO_TIMEOUT));
        let _ = s.set_write_timeout(Some(IO_TIMEOUT));
        let mut buf = Vec::new();
        let _ = BufReader::new((&s).take(MAX_LINE)).read_until(b'\n', &mut buf);
        let line = String::from_utf8_lossy(&buf);
        let (act, open) = parse(line.trim(), &token);
        let _ = events.send(DesktopEvent::Raise { activation_token: act });
        if !open.is_empty() {
            let _ = events.send(DesktopEvent::Open(open));
        }
        let _ = s.write_all(b"OK\n");
        wake();
    }
}

/// Activation token and arguments; anything that isn't a well-formed line with our token is a plain raise.
fn parse(line: &str, token: &str) -> (Option<String>, Vec<String>) {
    let Some(rest) = line.strip_prefix("RAISE ") else {
        return (None, vec![]);
    };
    let (t, rest) = rest.split_once(' ').unwrap_or((rest, ""));
    if t != token {
        return (None, vec![]);
    }
    let (json, act) = match rest.split_once('\t') {
        Some((j, a)) => (j, Some(a.trim()).filter(|a| clean(a)).map(str::to_string)),
        None => (rest, None),
    };
    (act, serde_json::from_str(json).unwrap_or_default())
}

pub fn show_already_open() {
    rfd::MessageDialog::new()
        .set_title("Spotifry")
        .set_description("Spotifry is already open.")
        .set_level(rfd::MessageLevel::Info)
        .show();
}
