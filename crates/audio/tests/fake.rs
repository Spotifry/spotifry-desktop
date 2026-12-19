use audio::fake::{FakeStreamSource, spawn_fake_player};
use audio::testutil::TempFolder;
use audio::testutil::wav_sine;
use audio::{Command, ResolveOptions, SourceError, StreamSource, is_path_safe_id, origin_name, quality_rank};
use model::{Song, SongId};

fn song(id: &str, secs: u32) -> Song {
    Song {
        id: SongId(id.into()),
        title: id.into(),
        artist: "A".into(),
        duration_sec: secs,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

fn tempdir() -> TempFolder {
    TempFolder::new("fake")
}

#[tokio::test]
async fn the_fake_plays_pauses_and_moves() {
    let (h, _events) = spawn_fake_player(&tokio::runtime::Handle::current());
    let songs: Vec<model::QueueSong> = (0..3).map(|i| song(&format!("t{i}"), 2).into()).collect();
    h.commands
        .send(Command::PlayList {
            songs,
            start: 1,
            from: Some("Saved".into()),
        })
        .unwrap();
    let mut st = h.state.clone();
    st.wait_for(|s| s.playing && s.index == 1).await.unwrap();
    h.commands.send(Command::Next).unwrap();
    st.wait_for(|s| s.index == 2).await.unwrap();
    h.commands.send(Command::Pause).unwrap();
    st.wait_for(|s| !s.playing).await.unwrap();
    assert_eq!(h.detail.borrow().from.as_deref(), Some("Saved"));
    assert_eq!(st.borrow().song.as_ref().map(|s| s.id.0.as_str()), Some("t2"));
}

#[tokio::test]
async fn the_fake_moves_on_at_the_end_of_a_song() {
    let (h, _events) = spawn_fake_player(&tokio::runtime::Handle::current());
    let songs: Vec<model::QueueSong> = (0..2).map(|i| song(&format!("t{i}"), 1).into()).collect();
    h.send(Command::PlayList {
        songs,
        start: 0,
        from: None,
    });
    let mut st = h.state.clone();
    st.wait_for(|s| s.index == 1).await.unwrap();
    st.wait_for(|s| !s.playing).await.unwrap();
    assert!(h.detail.borrow().ended);
}

#[test]
fn quality_ranks_and_names() {
    assert_eq!(quality_rank(Some("monochrome")), 3);
    assert_eq!(quality_rank(Some("addon-hifi")), 3);
    assert_eq!(quality_rank(Some("saavn")), 2);
    assert_eq!(quality_rank(Some("youtube")), 1);
    assert_eq!(quality_rank(None), 0);
    assert_eq!(
        origin_name(Some("saavn"), "A file on this computer", "Saved", &|_| None),
        "JioSaavn"
    );
    assert_eq!(origin_name(Some("addon-x"), "l", "s", &|_| None), "Removed add-on");
    assert_eq!(
        origin_name(Some("addon-x"), "l", "s", &|k| Some(format!("Add-on {k}"))),
        "Add-on x"
    );
    assert_eq!(
        origin_name(Some("local"), "A file on this computer", "s", &|_| None),
        "A file on this computer"
    );
    assert_eq!(origin_name(None, "l", "s", &|_| None), "Not known yet");
    assert!(is_path_safe_id("abc_123") && !is_path_safe_id("a/b") && !is_path_safe_id("a..b") && !is_path_safe_id(" "));
}

#[tokio::test]
async fn the_fake_source_serves_local_files() {
    let dir = tempdir();
    std::fs::write(dir.join("t1.wav"), wav_sine(440.0, 1.0, 8000, 1, 0.5)).unwrap();
    let s = FakeStreamSource::new(&dir);
    let st = s.resolve(&song("t1", 1), ResolveOptions::default()).await.unwrap();
    assert!(st.url.ends_with("t1.wav"));
    assert_eq!(st.origin, "youtube");
    assert!(matches!(
        s.resolve(&song("bad", 1), Default::default()).await,
        Err(SourceError::Gone)
    ));
}
