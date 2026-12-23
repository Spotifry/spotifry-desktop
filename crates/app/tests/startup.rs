use app::{Post, Services, SourceParts, cache_dir, data_dir, start_failed_text};
use std::sync::Arc;

#[test]
fn data_dir_is_stores() {
    assert_eq!(data_dir(), store::DataPaths::system().root);
    assert_eq!(cache_dir(), store::DataPaths::system().cache_root);
}

#[test]
fn start_failed_words() {
    assert_eq!(
        start_failed_text(Some("disk full")),
        (
            "Spotifry couldn't start",
            "Something went wrong while starting: disk full".to_string()
        )
    );
    assert_eq!(
        start_failed_text(None).1,
        "Something went wrong while starting: unknown error"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn services_start_in_a_temp_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let (tx, _inbox) = tokio::sync::mpsc::unbounded_channel();
    let post = Post::new(tx, Arc::new(|| {}));
    let root = tmp.path().to_path_buf();
    let services = Services::start_at(
        &tokio::runtime::Handle::current(),
        post,
        store::DataPaths::at(root.clone()),
        audio::OutputMode::Headless(48_000),
        app::testkit::sync_options(),
        |s| SourceParts::fake(sources::FakeSources::sample(), &s.paths.cache_root),
    )
    .expect("start");
    assert!(services.player.state.borrow().queue.is_empty());
    assert!(root.join("music.db").exists() || std::fs::read_dir(&root).unwrap().count() > 0);
    drop(services);
}

#[test]
fn export_saved_copies_into_the_music_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let store = store::Store::in_memory();
    let song = model::Song {
        id: model::SongId("e1".into()),
        title: "Title".into(),
        artist: "Artist".into(),
        duration_sec: 1,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    };
    let music = tmp.path().join("music");
    assert_eq!(app::export_saved(&store.db, &music, &song), None);
    let file = tmp.path().join("e1.mp3");
    std::fs::write(&file, b"not really audio").unwrap();
    store.db.upsert_song(&song).unwrap();
    store.db.mark_saved("e1", &file, None, 1).unwrap();
    let out = app::export_saved(&store.db, &music, &song).expect("copied");
    assert!(out.starts_with(&music) && out.is_file());
}
