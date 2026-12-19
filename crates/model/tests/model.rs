use model::*;
use rand::SeedableRng;
use rand::rngs::StdRng;
use std::path::PathBuf;

fn song(sec: u32) -> Song {
    Song {
        id: SongId("abc".into()),
        title: "T".into(),
        artist: "A".into(),
        duration_sec: sec,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

#[test]
fn local_ids() {
    let id = SongId("local:/home/a/Music/x.flac".into());
    assert!(id.is_local());
    assert_eq!(id.local_path().unwrap(), PathBuf::from("/home/a/Music/x.flac"));
    assert_eq!(id.youtube_url(), None);
}
#[test]
fn youtube_ids() {
    let id = SongId("dQw4w9WgXcQ".into());
    assert!(!id.is_local());
    assert_eq!(
        id.youtube_url().unwrap(),
        "https://music.youtube.com/watch?v=dQw4w9WgXcQ"
    );
    assert_eq!(SongId("short".into()).youtube_url(), None);
    assert_eq!(SongId("dQw4w9WgXc!".into()).youtube_url(), None);
}
#[test]
fn durations() {
    assert_eq!(song(187).display_duration(), "3:07");
    assert_eq!(song(3725).display_duration(), "1:02:05");
    assert_eq!(song(0).display_duration(), "0:00");
}
#[test]
fn default_state() {
    let s = PlayerState::default();
    assert!(s.current().is_none());
    assert!(!s.has_next());
    assert!(!s.has_previous());
    assert_eq!(s.volume, 1.0);
    assert_eq!(s.repeat, RepeatMode::Off);
}
#[test]
fn next_with_repeat_all_wraps() {
    let s = PlayerState {
        queue: vec![song(1), song(2)],
        index: 1,
        repeat: RepeatMode::All,
        ..Default::default()
    };
    assert!(s.has_next());
    assert!(s.has_previous());
    let s = PlayerState {
        queue: vec![song(1), song(2)],
        index: 1,
        ..Default::default()
    };
    assert!(!s.has_next());
    assert!(s.has_previous());
}
#[test]
fn song_json_round_trip() {
    let s = song(10);
    assert_eq!(
        serde_json::from_str::<Song>(&serde_json::to_string(&s).unwrap()).unwrap(),
        s
    );
}
#[test]
fn song_json_without_album_reads() {
    let s: Song = serde_json::from_str(
        r#"{"id":"abc","title":"T","artist":"A","duration_sec":1,"thumbnail_url":null,"saved_at":null,"file_path":null,"thumb_path":null}"#,
    )
    .unwrap();
    assert_eq!(s.album, None);
}
#[test]
fn queue_song_from_song() {
    let q = QueueSong::from(song(5));
    assert_eq!((q.stream_url, q.suggested), (None, false));
}
#[test]
fn add_on_origin() {
    let a = AddOn {
        key: "k1".into(),
        base: "https://x".into(),
        name: "X".into(),
        version: "1".into(),
        on: true,
        wifi_only: false,
    };
    assert_eq!(a.origin(), "addon-k1");
}
#[test]
fn artist_keys() {
    assert_eq!(artist_key("Juno Reyes - Topic"), "juno reyes");
    assert_eq!(artist_key("  Hindia "), "hindia");
}
#[test]
fn one_artist_is_never_back_to_back_when_avoidable() {
    let items: Vec<(&str, bool)> = vec![
        ("A", false),
        ("A", false),
        ("A", false),
        ("B", false),
        ("B", false),
        ("C", false),
    ];
    for seed in 0..200 {
        let o = spread_shuffle(&items, |x| x.0.to_string(), |x| x.1, &mut StdRng::seed_from_u64(seed));
        assert!(
            o.windows(2).all(|w| artist_key(w[0].0) != artist_key(w[1].0)),
            "seed {seed}"
        );
    }
}
#[test]
fn songs_heard_today_wait_for_the_second_half() {
    let items: Vec<(String, bool)> = (0..10).map(|i| (format!("a{i}"), i < 3)).collect();
    for seed in 0..100 {
        let o = spread_shuffle(&items, |x| x.0.clone(), |x| x.1, &mut StdRng::seed_from_u64(seed));
        assert!(o[..5].iter().all(|x| !x.1));
    }
}
