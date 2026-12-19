use app::{CoverFetcher, art_at, theme};
use engine::Fetcher;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

fn fetcher(folders: &[&str]) -> (CoverFetcher, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let f = CoverFetcher {
        http: sources::Http::new("test"),
        rt: rt.handle().clone(),
        folders: Arc::new(Mutex::new(folders.iter().map(Into::into).collect())),
    };
    (f, rt)
}

#[test]
fn art_sizes() {
    assert_eq!(
        art_at("https://i.ytimg.com/vi/abc/hqdefault.jpg", true),
        "https://i.ytimg.com/vi/abc/hq720.jpg"
    );
    assert_eq!(
        art_at("https://i.ytimg.com/vi/abc/hqdefault.jpg", false),
        "https://i.ytimg.com/vi/abc/mqdefault.jpg"
    );
    assert_eq!(
        art_at("https://lh3.x/a=w60-h60-l90", true),
        "https://lh3.x/a=w544-h544-l90"
    );
    assert_eq!(art_at("https://lh3.x/a=w60-h60", false), "https://lh3.x/a=w160-h160");
    assert_eq!(art_at("https://x/plain.jpg", true), "https://x/plain.jpg");
}

#[test]
fn theme_takes_the_accent() {
    let s = store::Store::in_memory().settings;
    s.set_accent(store::Accent::Blue, 0);
    let (mut ui, state) = (
        engine::testing::ui_only(),
        app::AppState::new(audio::SoundSettings::read(&audio::fake::MemoryPrefs::default())),
    );
    let t = theme(&s, &mut ui, &state);
    assert_eq!(t.accent, app::pages::accent::accent_color(&s));
    assert_eq!(t.bg, engine::Theme::default().bg);
    // Cover with no song playing keeps Ember
    s.set_accent(store::Accent::Cover, 0);
    assert_eq!(theme(&s, &mut ui, &state).accent, engine::Color::hex(0xFF8A3D));
}

#[test]
fn fetcher_refuses_other_folders() {
    let (f, _rt) = fetcher(&["/d"]);
    assert!(f.fetch("/etc/passwd").is_err());
    assert!(f.fetch("ftp://x").is_err());
}

#[test]
fn fetcher_reads_own_files() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("c.jpg"), b"bytes").unwrap();
    let (f, _rt) = fetcher(&[dir.path().to_str().unwrap()]);
    assert_eq!(f.fetch(dir.path().join("c.jpg").to_str().unwrap()).unwrap(), b"bytes");
}

fn serve(len: usize) -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/c.jpg", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut buf = [0; 1024];
            let _ = s.read(&mut buf);
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n");
            let _ = s.write_all(head.as_bytes());
            let _ = s.write_all(&vec![0u8; len]);
        }
    });
    url
}

#[test]
fn fetcher_caps_web_covers_at_10_mb() {
    let (f, _rt) = fetcher(&[]);
    assert_eq!(f.fetch(&serve(1000)).unwrap().len(), 1000);
    assert!(f.fetch(&serve(11 * 1024 * 1024)).is_err());
}

#[test]
fn local_song_cover_comes_from_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.flac");
    // a missing or untagged file has no picture, and the fetcher says so rather than reading it raw
    std::fs::write(&path, b"fLaC").unwrap();
    let (f, _rt) = fetcher(&[dir.path().to_str().unwrap()]);
    let src = format!("file://{}", path.display());
    assert!(f.fetch(&src).is_err());
    assert!(f.fetch(&format!("file://{}/../a.flac", dir.path().display())).is_err());
}
