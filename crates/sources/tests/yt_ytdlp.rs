use sources::SourceError;
use sources::youtube::ytdlp::{find_ytdlp_in, resolve_ytdlp};
use std::path::{Path, PathBuf};

const JSON: &str = r#"{"url":"https://r.example/a?expire=1800000000","ext":"webm","acodec":"opus","abr":129.5,"asr":48000,"http_headers":{"User-Agent":"UA1"}}"#;

// Linux refuses to run a script another test's fork still holds open for writing ("Text file busy"), so the
// tests that write and run one take turns.
static SPAWN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn name() -> &'static str {
    if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" }
}

/// A fake yt-dlp: on unix a shell script, on Windows a .cmd (never found by name, so only used via `bin`).
fn fake(dir: &Path, body: &str) -> PathBuf {
    let p = dir.join(if cfg!(windows) { "fake.cmd" } else { "fake.sh" });
    let text = if cfg!(windows) {
        format!("@echo off\r\n{body}\r\n")
    } else {
        format!("#!/bin/sh\n{body}\n")
    };
    std::fs::write(&p, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    p
}

#[test]
fn finds_on_path_or_data_dir() {
    let data = tempfile::tempdir().unwrap();
    let on_path = tempfile::tempdir().unwrap();
    assert_eq!(find_ytdlp_in(data.path(), None), None);
    let path_var = std::env::join_paths([on_path.path()]).unwrap();
    assert_eq!(find_ytdlp_in(data.path(), Some(path_var.clone())), None);
    std::fs::write(on_path.path().join(name()), "").unwrap();
    assert_eq!(
        find_ytdlp_in(data.path(), Some(path_var.clone())),
        Some(on_path.path().join(name()))
    );
    std::fs::create_dir(data.path().join("bin")).unwrap();
    std::fs::write(data.path().join("bin").join(name()), "").unwrap();
    assert_eq!(
        find_ytdlp_in(data.path(), Some(path_var)),
        Some(data.path().join("bin").join(name()))
    );
}

#[tokio::test]
async fn reads_selected_format() {
    let _turn = SPAWN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let bin = fake(
        dir.path(),
        &if cfg!(windows) {
            format!("echo {JSON}")
        } else {
            format!("echo '{JSON}'")
        },
    );
    let s = resolve_ytdlp(&bin, "dQw4w9WgXcQ", false, 0).await.unwrap();
    assert_eq!(s.mime, "audio/webm");
    assert_eq!(s.bitrate, Some(130));
    assert_eq!(s.sample_rate, Some(48000));
    assert_eq!(s.headers, vec![("User-Agent".to_string(), "UA1".to_string())]);
    assert_eq!(s.origin, "youtube");
    assert_eq!(s.expires_at, Some(1_800_000_000_000));
}

#[tokio::test]
async fn ytdlp_never_gets_a_bad_id() {
    let _turn = SPAWN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("ran");
    let body = if cfg!(windows) {
        format!("echo x> \"{}\"", marker.display())
    } else {
        format!("touch '{}'", marker.display())
    };
    let bin = fake(dir.path(), &body);
    let r = resolve_ytdlp(&bin, "--exec rm", false, 0).await;
    assert!(matches!(r, Err(SourceError::NoAudio(_))));
    assert!(!marker.exists());
}

#[tokio::test(start_paused = true)]
async fn timeout_is_no_audio() {
    let _turn = SPAWN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let bin = fake(
        dir.path(),
        if cfg!(windows) {
            "ping -n 41 127.0.0.1 >nul"
        } else {
            "sleep 40"
        },
    );
    let t = tokio::time::Instant::now();
    let r = resolve_ytdlp(&bin, "dQw4w9WgXcQ", false, 0).await;
    assert!(matches!(r, Err(SourceError::NoAudio(_))));
    assert!(t.elapsed() >= std::time::Duration::from_secs(30));
}
