use platform::NowPlaying;
use platform::discord::{Activity, ipc::owner_ok};
use serde_json::json;

fn song() -> model::Song {
    model::Song {
        id: model::SongId("dQw4w9WgXcQ".into()),
        title: "Hujan Pagi".into(),
        artist: "Kala Biru".into(),
        duration_sec: 211,
        thumbnail_url: Some("https://i/c.jpg".into()),
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}
fn playing(pos: u64) -> NowPlaying {
    NowPlaying {
        song: Some(song()),
        wants_play: true,
        playing: true,
        position_ms: pos,
        duration_ms: 211_000,
        ..Default::default()
    }
}
fn paused() -> NowPlaying {
    NowPlaying {
        wants_play: false,
        playing: false,
        ..playing(0)
    }
}
fn failed() -> NowPlaying {
    NowPlaying {
        failed: true,
        ..playing(0)
    }
}
fn act(pos: u64, now: i64) -> Activity {
    Activity::of(&playing(pos), now).unwrap()
}

#[test]
fn times() {
    let a = act(11_000, 100_000);
    assert_eq!(a.start_ms, 89_000);
    assert_eq!(a.end_ms, Some(300_000));
}

#[test]
fn only_while_meant_to_play() {
    assert!(Activity::of(&paused(), 0).is_none());
    assert!(Activity::of(&NowPlaying::default(), 0).is_none());
    assert!(Activity::of(&failed(), 0).is_none());
}

#[test]
fn card_json() {
    let j = act(11_000, 100_000).to_json();
    assert_eq!(j["type"], 2);
    assert_eq!(j["details"], "Hujan Pagi");
    assert_eq!(j["state"], "Kala Biru");
    assert_eq!(j["status_display_type"], 1);
    assert_eq!(j["assets"]["large_image"], "https://i/c.jpg");
    assert!(j["assets"].get("small_image").is_none());
    assert!(j["assets"].get("large_text").is_none());
    assert_eq!(
        j["buttons"][0],
        json!({"label":"Listen to this song","url":"https://youtu.be/dQw4w9WgXcQ"})
    );
    assert_eq!(
        j["buttons"][1],
        json!({"label":"Get Spotifry","url":"https://alnyz.github.io/spotifry/"})
    );
}

#[test]
fn local_song_has_no_link_or_cover() {
    let j = Activity::of_song("local:/a.mp3", "T", "A", Some("/home/c.jpg"), 0, 0, 5).to_json();
    assert!(j.get("assets").is_none());
    assert_eq!(j["buttons"].as_array().unwrap().len(), 1);
    assert!(j["timestamps"].get("end").is_none());
}

#[test]
fn text_limits() {
    let j = Activity::of_song("x", "", "A", None, 0, 0, 0).to_json();
    assert_eq!(j["details"], "  ");
    let long = "a".repeat(200);
    let j = Activity::of_song("x", &long, "A", None, 0, 0, 0).to_json();
    assert_eq!(j["details"].as_str().unwrap().len(), 128);
    let j = Activity::of_song("x", "T", "  ", None, 0, 0, 0).to_json();
    assert!(j.get("state").is_none());
}

#[test]
fn same_card() {
    let a = act(11_000, 100_000);
    assert!(a.same_as(Some(&act(11_000, 100_500))));
    assert!(!a.same_as(Some(&act(60_000, 100_000))));
    assert!(!a.same_as(None));
}

#[test]
fn someone_elses_socket_is_refused() {
    assert!(owner_ok(1000, 1000));
    assert!(!owner_ok(0, 1000));
}

#[cfg(unix)]
#[test]
fn talks_over_the_socket() {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixListener;
    let folder = tempfile::tempdir().unwrap();
    let dir = folder.path().to_path_buf();
    let l = UnixListener::bind(dir.join("discord-ipc-0")).unwrap();
    let server = std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let mut frames = Vec::new();
        for _ in 0..2 {
            let mut h = [0u8; 8];
            s.read_exact(&mut h).unwrap();
            let op = u32::from_le_bytes(h[..4].try_into().unwrap());
            let mut b = vec![0u8; u32::from_le_bytes(h[4..].try_into().unwrap()) as usize];
            s.read_exact(&mut b).unwrap();
            frames.push((op, serde_json::from_slice::<serde_json::Value>(&b).unwrap()));
            s.write_all(&[1, 0, 0, 0, 2, 0, 0, 0, b'{', b'}']).unwrap();
        }
        frames
    });
    let mut ipc = platform::discord::Ipc::connect("123", Some(std::slice::from_ref(&dir))).unwrap();
    ipc.show(Some(&act(11_000, 100_000))).unwrap();
    let f = server.join().unwrap();
    assert_eq!(f[0], (0, json!({"v":1,"client_id":"123"})));
    assert_eq!(f[1].0, 1);
    assert_eq!(f[1].1["cmd"], "SET_ACTIVITY");
    assert_eq!(f[1].1["args"]["pid"], std::process::id());
    assert_eq!(f[1].1["args"]["activity"]["details"], "Hujan Pagi");
    assert_eq!(f[1].1["nonce"], "1");
}
