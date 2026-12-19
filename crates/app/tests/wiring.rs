use app::wiring::*;
use audio::{PlayerLibrary, Prefs, SavedSongs};
use model::{Song, SongId, Stream, Trim};
use sources::{ImportSink, ResolveRequest, SmartAnswer, Streams, YearBook};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

fn song(key: &str) -> Song {
    Song {
        id: id(key),
        title: format!("Title {key}"),
        artist: "Artist".into(),
        duration_sec: 200,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

fn id(s: &str) -> SongId {
    SongId(s.into())
}

fn stream(mime: &str) -> Stream {
    Stream {
        url: "http://127.0.0.1:9/x".into(),
        mime: mime.into(),
        bitrate: None,
        sample_rate: None,
        headers: vec![],
        origin: "addon-x".into(),
        expires_at: None,
    }
}

fn offline_sources(dir: &Path) -> Arc<sources::Sources> {
    let cfg = sources::SourcesConfig {
        app_version: "2.0.0".into(),
        data_dir: dir.join("data"),
        cache_dir: dir.join("cache"),
    };
    let (_tx, rx) = tokio::sync::watch::channel(sources::SourceSettings::default());
    let (better, _) = tokio::sync::mpsc::unbounded_channel();
    Arc::new(sources::Sources::new(cfg, rx, better))
}

async fn wait_for(mut done: impl FnMut() -> bool) {
    for _ in 0..200 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out");
}

#[test]
fn prefs_adapter_round_trips() {
    let mut p = PrefsAdapter(store::PrefsFile::in_memory());
    p.put_int("speed_x", 3);
    assert_eq!(p.get_int("speed_x"), Some(3));
    assert!(p.contains("speed_x"));
    // another kind reads as nothing
    assert_eq!(p.get_float("speed_x"), None);
    p.put_string("s", Some("v"));
    p.copy_key("s", "t");
    assert_eq!(p.get_string("t").as_deref(), Some("v"));
    p.put_string("s", None);
    assert!(!p.contains("s"));
    p.copy_key("s", "t");
    assert!(!p.contains("t"));
}

#[test]
fn sound_settings_survive_the_adapter() {
    let mut p = PrefsAdapter(store::PrefsFile::in_memory());
    let mut s = audio::SoundSettings::read(&p);
    s.speed = 1.25;
    s.write(&mut p);
    assert_eq!(audio::SoundSettings::read(&p).speed, 1.25);
}

#[test]
fn saved_songs_adapter() {
    let st = store::Store::in_memory();
    let a = SavedSongsAdapter(st.db.clone());
    a.upsert(&song("a"));
    a.mark_saved(&id("a"), Path::new("/tmp/a.m4a"), None, 1);
    assert!(a.saved_ids().contains("a"));
    assert_eq!(a.get(&id("a")).unwrap().title, "Title a");
    a.clear_saved(&id("a"));
    assert!(a.saved_ids().is_empty());
}

#[test]
fn library_adapter_reads_not_suggested() {
    let st = store::Store::in_memory();
    st.settings.set_not_suggested("x", true);
    assert!(
        LibraryAdapter {
            db: st.db,
            settings: st.settings
        }
        .not_suggested()
        .contains("x")
    );
}

#[tokio::test]
async fn library_adapter_recently_played() {
    let st = store::Store::in_memory();
    st.db.count_play("r", now()).unwrap();
    st.db.count_play("old", now() - 2 * 86_400_000).unwrap();
    let lib = LibraryAdapter {
        db: st.db.clone(),
        settings: st.settings.clone(),
    };
    let recent = lib.recently_played().await;
    assert!(recent.contains("r"));
    assert!(!recent.contains("old"));
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

#[test]
fn source_settings_from_store() {
    let st = store::Store::in_memory();
    st.settings.set_monochrome(true);
    assert!(source_settings(&st.settings).monochrome);
    assert!(!source_settings(&st.settings).metered);
    st.settings.set_lossless_order_raw(r#"["monochrome","saavn"]"#);
    st.settings.set_add_on_names_raw("not json");
    let s = source_settings(&st.settings);
    assert_eq!(s.lossless_order, vec!["monochrome", "saavn"]);
    assert!(s.add_on_names.is_empty());
}

#[test]
fn listen_writes_convert() {
    assert!(matches!(
        listen_write(audio::ListenWrite::Heard {
            started_at: 5,
            seconds: 40,
            skipped: false
        }),
        store::ListenWrite::Heard {
            started_at: 5,
            seconds: 40,
            skipped: false
        }
    ));
    let store::ListenWrite::New(l) = listen_write(audio::ListenWrite::New {
        started_at: 7,
        song_id: "a".into(),
        seconds: 3,
    }) else {
        panic!("not New")
    };
    assert_eq!(
        (l.started_at, l.song_id, l.seconds_heard, l.skipped),
        (7, id("a"), 3, false)
    );
}

#[tokio::test]
async fn play_events_reach_the_store() {
    let st = store::Store::in_memory();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    spawn_play_events(&tokio::runtime::Handle::current(), st.clone(), rx);
    let s = song("s");
    tx.send(audio::PlayEvent::SongStarted(song("radio:x"))).unwrap();
    tx.send(audio::PlayEvent::SongStarted(s.clone())).unwrap();
    tx.send(audio::PlayEvent::PlayCounted(s.id.clone())).unwrap();
    let db = st.db.clone();
    wait_for(|| db.play_counts(std::slice::from_ref(&s.id)).unwrap().get(&s.id) == Some(&1)).await;
    let recent = st.db.recent().unwrap();
    assert_eq!(recent, vec![s]);
}

#[tokio::test]
async fn source_adapter_maps_errors() {
    for (fail, want) in [
        (sources::SourceError::NotFound, "Gone"),
        (sources::SourceError::NoAudio("x".into()), "Gone"),
        (sources::SourceError::Network("x".into()), "Network"),
        (sources::SourceError::Refused("x".into()), "Other"),
    ] {
        let mut fake = sources::FakeSources::default();
        fake.fail = Some(fail);
        let got = fake
            .get(&song("a"), ResolveRequest::default())
            .await
            .map_err(audio_error)
            .unwrap_err();
        let name = match got {
            audio::SourceError::Gone => "Gone",
            audio::SourceError::Network(_) => "Network",
            audio::SourceError::Other(_) => "Other",
        };
        assert_eq!(name, want);
    }
}

#[tokio::test]
async fn source_adapter_smart_trim() {
    let t = Trim {
        start_ms: 1000,
        end_ms: None,
    };
    assert_eq!(smart_answer(Some(SmartAnswer::Trim(t))), Some(Some(t)));
    assert_eq!(smart_answer(Some(SmartAnswer::Nothing)), Some(None));
    assert_eq!(smart_answer(None), None);
}

#[tokio::test]
async fn source_adapter_dash_bytes_only_for_dash() {
    use audio::StreamSource;
    let dir = tempfile::tempdir().unwrap();
    let a = SourceAdapter(offline_sources(dir.path()));
    assert!(a.dash_bytes(&stream(sources::lossless::DASH_MIME)).is_some());
    assert!(a.dash_bytes(&stream("audio/mp4")).is_none());
}

#[tokio::test]
async fn import_and_year_adapters() {
    let st = store::Store::in_memory();
    let imp = ImportAdapter(st.clone());
    let p = imp.create_playlist("Mix").await;
    imp.add_song(p, &song("a")).await;
    let songs = st.db.playlist_songs(model::PlaylistId(p)).unwrap();
    assert_eq!(songs.len(), 1);
    imp.delete_playlist(p).await;
    assert!(st.db.all_playlists().unwrap().is_empty());

    let years = YearAdapter(st.clone());
    years.put_year("a", Some(2016), 9).await;
    assert_eq!(years.known_years().await, vec![("a".to_string(), Some(2016), 9)]);
    assert_eq!(years.song("a").await.unwrap().title, "Title a");
}
