use audio::testutil::TempFolder;
use audio::testutil::wav_silence;
use audio::{AudioRow, MusicFolder, local_matches, name_parts};
use lofty::config::WriteOptions;
use lofty::prelude::*;
use lofty::tag::{Tag, TagType};
use model::{Song, SongId};
use std::path::Path;
use tokio::sync::watch;

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)).unwrap()
}

fn tag_wav(path: &Path, title: &str, artist: &str) {
    let mut tag = Tag::new(TagType::RiffInfo);
    tag.set_title(title.into());
    tag.set_artist(artist.into());
    tag.save_to_path(path, WriteOptions::default()).unwrap();
}

/// The fixture song made long: its tag block, then its sound (without the length header frame) many times over.
fn long_mp3() -> Vec<u8> {
    let b = fixture("with-cover.mp3");
    let tag_end = 10 + b[6..10].iter().fold(0usize, |n, v| n << 7 | *v as usize);
    let audio = &b[tag_end..];
    let first = audio
        .windows(4)
        .position(|w| w == b"Info" || w == b"Xing")
        .expect("a length header frame");
    let start = (first..audio.len() - 1)
        .find(|&i| audio[i] == 0xff && audio[i + 1] & 0xe0 == 0xe0)
        .unwrap();
    let mut out = b[..tag_end].to_vec();
    for _ in 0..60 {
        out.extend_from_slice(&audio[start..]);
    }
    out
}

fn make_songs() -> TempFolder {
    let dir = TempFolder::new("music");
    for d in ["Album A", "Loose", "Voice"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    std::fs::write(dir.join("Album A/cover.jpg"), fixture("cover.png")).unwrap();
    let wav = |path: &str, secs: u32| std::fs::write(dir.join(path), wav_silence(secs, 8000, 1)).unwrap();
    wav("Album A/01 morning.wav", 95);
    tag_wav(&dir.join("Album A/01 morning.wav"), "Morning Light", "Nadin Amizah");
    wav("Album A/02.wav", 184);
    tag_wav(&dir.join("Album A/02.wav"), "Kala Biru", "Hindia");
    std::fs::write(dir.join("Loose/sore.mp3"), long_mp3()).unwrap();
    wav("Loose/04 Tulus - Hati-Hati di Jalan.wav", 70);
    wav("Loose/ding.wav", 8);
    wav("Voice/memo 1.wav", 60);
    dir
}

#[allow(clippy::let_and_return)] // the borrow must end before the receiver drops
async fn settled(f: &MusicFolder, n: usize) -> Vec<Song> {
    let mut rx = f.songs();
    tokio::time::timeout(std::time::Duration::from_secs(5), rx.wait_for(|s| s.len() == n))
        .await
        .ok();
    let songs = rx.borrow().clone();
    songs
}

#[tokio::test]
async fn reads_tags_names_and_hides_clips() {
    const SEP: char = std::path::MAIN_SEPARATOR;
    let dir = make_songs();
    let cache = dir.join(".cache.json");
    let (hide_tx, hide) = watch::channel(true);
    let folder = MusicFolder::new(cache.clone(), dir.clone(), hide);
    folder.refresh().await;
    let songs = settled(&folder, 4).await;
    let titles: Vec<_> = songs.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(
        titles,
        ["Hati-Hati di Jalan", "Kala Biru", "Morning Light", "Sore Hari"]
    );
    let artists: Vec<_> = songs.iter().map(|s| s.artist.as_str()).collect();
    assert_eq!(artists, ["Tulus", "Hindia", "Nadin Amizah", "Barasuara"]);
    assert_eq!(songs[1].duration_sec, 184);
    for s in &songs {
        assert!(s.id.0.starts_with("local:") && s.id.0.contains(dir.to_str().unwrap()));
    }
    assert!(
        songs[1]
            .thumbnail_url
            .as_ref()
            .unwrap()
            .ends_with(&format!("Album A{SEP}cover.jpg"))
    );
    let sore = songs[3].thumbnail_url.clone().unwrap();
    assert!(sore.ends_with(&format!("Loose{SEP}sore.mp3")));
    let jpeg = audio::music_folder::art(sore.trim_start_matches("file://")).unwrap();
    assert_eq!(image::load_from_memory(&jpeg).unwrap().width(), 320);
    assert!(audio::music_folder::art(dir.join("Album A/cover.jpg")).is_some());

    hide_tx.send(false).unwrap();
    assert_eq!(settled(&folder, 6).await.len(), 6);

    // read again from the cache: same answer
    assert!(cache.exists());
    let again = MusicFolder::new(cache, dir.clone(), watch::channel(true).1);
    again.refresh().await;
    assert_eq!(settled(&again, 4).await, songs);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn names_without_tags() {
    assert_eq!(name_parts("04 Tulus - Hati"), (Some("Tulus".into()), "Hati".into()));
    assert_eq!(name_parts("beach mix"), (None, "beach mix".into()));
    assert_eq!(name_parts("1999"), (None, "1999".into()));
}

#[test]
fn non_music_is_told() {
    let song = AudioRow {
        duration_ms: 200_000,
        mime: Some("audio/mpeg".into()),
        path: Some("/m/Music/a.mp3".into()),
        system: false,
        recording: false,
    };
    assert!(!song.is_non_music());
    assert!(
        AudioRow {
            duration_ms: 29_999,
            ..song.clone()
        }
        .is_non_music()
    );
    assert!(
        AudioRow {
            mime: Some("audio/x-wav".into()),
            ..song.clone()
        }
        .is_non_music()
    );
    assert!(
        AudioRow {
            mime: None,
            path: Some("/m/a.WAV".into()),
            ..song.clone()
        }
        .is_non_music()
    );
    assert!(
        AudioRow {
            system: true,
            ..song.clone()
        }
        .is_non_music()
    );
    assert!(
        AudioRow {
            recording: true,
            ..song.clone()
        }
        .is_non_music()
    );
    assert!(
        AudioRow {
            path: Some("/m/Recordings/Voice Recorder/x.m4a".into()),
            ..song.clone()
        }
        .is_non_music()
    );
    assert!(
        !AudioRow {
            path: Some("/m/Music/Voices of Spring.mp3".into()),
            ..song
        }
        .is_non_music()
    );
}

#[test]
fn matches_every_word_on_title_or_artist() {
    let s = |t: &str, a: &str| Song {
        id: SongId(t.into()),
        title: t.into(),
        artist: a.into(),
        duration_sec: 1,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    };
    let songs = [
        s("Fix You", "Coldplay"),
        s("Kiss Me", "Sixpence"),
        s("Yellow", "Coldplay"),
        s("Clocks", "Coldplay"),
        s("Viva", "Coldplay"),
    ];
    let titles = |q: &str, max| {
        local_matches(&songs, q, max)
            .into_iter()
            .map(|s| s.title)
            .collect::<Vec<_>>()
    };
    assert_eq!(titles("coldplay", 3), ["Fix You", "Yellow", "Clocks"]);
    assert_eq!(titles(" yellow  COLD ", 3), ["Yellow"]);
    assert!(titles("yellow queen", 3).is_empty());
    assert!(titles("   ", 3).is_empty());
}
