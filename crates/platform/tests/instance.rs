use platform::DesktopEvent;
use platform::instance::{Guard, Outcome, absolute_args, acquire};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;

fn primary(d: &Path) -> Guard {
    match acquire(d, &[]) {
        Outcome::Primary(g) => g,
        _ => panic!("expected primary"),
    }
}

fn primary_listening(d: &Path) -> (Guard, UnboundedReceiver<DesktopEvent>) {
    let mut g = primary(d);
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    g.listen(tx, Arc::new(|| {}));
    (g, rx)
}

fn recv(rx: &mut UnboundedReceiver<DesktopEvent>) -> Option<DesktopEvent> {
    for _ in 0..80 {
        if let Ok(e) = rx.try_recv() {
            return Some(e);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    None
}

fn port_of(d: &Path) -> u16 {
    std::fs::read_to_string(d.join("app.port"))
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

/// Runs only inside the child started by `hold_lock_in_child`: holds the lock and prints each event.
#[test]
fn helper() {
    let Ok(dir) = std::env::var("INSTANCE_HELPER") else {
        return;
    };
    let (_g, mut rx) = primary_listening(Path::new(&dir));
    println!("ready");
    loop {
        let j = match recv(&mut rx) {
            Some(DesktopEvent::Raise { activation_token }) => {
                serde_json::json!({"Raise": {"activation_token": activation_token}})
            }
            Some(DesktopEvent::Open(v)) => serde_json::json!({"Open": v}),
            _ => continue,
        };
        println!("{j}");
    }
}

struct Helper(Child, BufReader<std::process::ChildStdout>);
impl Helper {
    fn next_line(&mut self) -> String {
        loop {
            let mut l = String::new();
            assert!(self.1.read_line(&mut l).unwrap() > 0, "child ended");
            if l.starts_with('{') {
                return l.trim().to_string();
            }
        }
    }
}
impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[allow(clippy::zombie_processes)] // Helper kills and waits on drop
fn hold_lock_in_child(d: &Path) -> Helper {
    let mut c = Command::new(std::env::current_exe().unwrap())
        .args(["helper", "--exact", "--nocapture"])
        .env("INSTANCE_HELPER", d)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(c.stdout.take().unwrap());
    loop {
        let mut l = String::new();
        assert!(out.read_line(&mut l).unwrap() > 0, "child ended before ready");
        if l.trim() == "ready" {
            return Helper(c, out);
        }
    }
}

#[test]
fn first_is_primary() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path().to_path_buf();
    assert!(matches!(acquire(&d, &[]), Outcome::Primary(_)));
    assert!(d.join("app.lock").exists());
}

#[test]
fn second_process_is_secondary_and_raises_with_args() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path().to_path_buf();
    let mut child = hold_lock_in_child(&d);
    // a full path on each system, so it is passed on as it is
    let song = if cfg!(windows) {
        "D:/music/a.flac"
    } else {
        "/music/a.flac"
    };
    let out = acquire(&d, &[song.into(), "https://x.y/p".into()]);
    assert!(matches!(out, Outcome::Secondary { told: true }));
    assert_eq!(child.next_line(), r#"{"Raise":{"activation_token":null}}"#);
    assert_eq!(child.next_line(), format!(r#"{{"Open":["{song}","https://x.y/p"]}}"#));
}

#[test]
fn port_file_holds_only_the_port() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path().to_path_buf();
    let _g = primary(&d);
    let t = std::fs::read_to_string(d.join("app.port")).unwrap();
    assert!(t.trim().parse::<u16>().is_ok() && t.trim() == t);
    let tok = std::fs::read_to_string(d.join("app.token")).unwrap();
    assert_eq!(tok.lines().next().unwrap().len(), 32);
}

#[test]
fn files_are_removed_on_drop() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path().to_path_buf();
    drop(primary_listening(&d));
    assert!(!d.join("app.port").exists() && !d.join("app.token").exists());
}

#[test]
fn kotlin_style_port_file_is_understood() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path().to_path_buf();
    let (_g, mut rx) = primary_listening(&d);
    drop(TcpStream::connect(("127.0.0.1", port_of(&d))).unwrap());
    assert_eq!(recv(&mut rx), Some(DesktopEvent::Raise { activation_token: None }));
}

#[test]
fn wrong_token_opens_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path().to_path_buf();
    let (_g, mut rx) = primary_listening(&d);
    let mut s = TcpStream::connect(("127.0.0.1", port_of(&d))).unwrap();
    s.write_all(b"RAISE bad [\"x\"]\n").unwrap();
    assert_eq!(recv(&mut rx), Some(DesktopEvent::Raise { activation_token: None }));
    assert_eq!(recv(&mut rx), None);
}

#[test]
fn activation_token_is_passed_on() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path().to_path_buf();
    let (_g, mut rx) = primary_listening(&d);
    let token = std::fs::read_to_string(d.join("app.token")).unwrap();
    let mut s = TcpStream::connect(("127.0.0.1", port_of(&d))).unwrap();
    s.write_all(format!("RAISE {} []\ttok1\n", token.lines().next().unwrap()).as_bytes())
        .unwrap();
    assert_eq!(
        recv(&mut rx),
        Some(DesktopEvent::Raise {
            activation_token: Some("tok1".into())
        })
    );
    assert_eq!(recv(&mut rx), None);
}

#[test]
fn relative_args_become_absolute() {
    assert_eq!(
        absolute_args(&["a.mp3".into()], Path::new("/home/u")),
        vec![Path::new("/home/u").join("a.mp3").to_string_lossy()]
    );
    assert_eq!(absolute_args(&["https://x".into()], Path::new("/h")), vec!["https://x"]);
}

#[test]
fn unwritable_dir_fails_open() {
    assert!(matches!(acquire(Path::new("/proc/nope"), &[]), Outcome::Primary(_)));
}
