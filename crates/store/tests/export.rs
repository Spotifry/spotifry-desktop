use lofty::file::TaggedFileExt;
use lofty::tag::Accessor;
use std::path::Path;
use store::{copied_file, export_extension, export_name, export_to_music, picture_block};

#[test]
fn names() {
    assert_eq!(
        export_name("Bohemian Rhapsody", "Queen", "flac"),
        "Queen - Bohemian Rhapsody.flac"
    );
    assert_eq!(
        export_name("Back In Black: Live", "AC/DC", "m4a"),
        "AC_DC - Back In Black_ Live.m4a"
    );
    assert_eq!(export_name("Song", "Queen - Topic", "webm"), "Queen - Song.webm");
    assert_eq!(export_name("Song", "", "webm"), "Song.webm");
    assert_eq!(export_name("B\u{7}C", "A", "mp3"), "A - B_C.mp3");
    assert_eq!(export_name("CON", "", "mp3"), "CON_.mp3");
    assert_eq!(export_name("nul.x", "", "mp3"), "nul_.x.mp3");
    assert_eq!(export_name("Wait...", "", "opus"), "Wait....opus");
    assert_eq!(export_name(" ", "", "mp3"), "_.mp3");
    let long = export_name(&"曲".repeat(100), "", "flac");
    assert_eq!(long.trim_end_matches(".flac").chars().count(), 66);
    assert!(long.len() <= 255);
    assert_eq!(
        export_name(&"😀".repeat(60), "", "mp3")
            .trim_end_matches(".mp3")
            .chars()
            .count(),
        50
    );
}

#[test]
fn webm_becomes_opus() {
    assert_eq!(export_extension("webm"), "opus");
    assert_eq!(export_extension("WebM"), "opus");
    assert_eq!(export_extension("FLAC"), "flac");
}

#[test]
fn picture_block_only_for_jpeg_or_png() {
    let jpeg = picture_block(&[0xFF, 0xD8, 0xFF, 0xE0, 1, 2]).unwrap();
    let png = picture_block(b"\x89PNG\r\n\x1a\nxx").unwrap();
    assert_ne!(jpeg, png);
    assert!(jpeg.starts_with("AAAAAw")); // type 3, big-endian
    assert!(picture_block(b"RIFFxxxxWEBP").is_none());
    assert!(picture_block(&[]).is_none());
}

fn fixture(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

#[test]
fn copies_into_the_spotifry_folder_of_music() {
    let d = tempfile::tempdir().unwrap();
    let music = d.path().join("Music");
    let saved = d.path().join("abc.flac");
    let bytes: Vec<u8> = (0..1000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&saved, &bytes).unwrap();
    let out = export_to_music(&music, &saved, "Song", "Queen", None).unwrap();
    assert_eq!(out, music.join("Spotifry/Queen - Song.flac"));
    assert_eq!(std::fs::read(&out).unwrap(), bytes);
    let names: Vec<_> = std::fs::read_dir(music.join("Spotifry")).unwrap().collect();
    assert_eq!(names.len(), 1);
}

#[test]
fn copied_only_once() {
    let d = tempfile::tempdir().unwrap();
    let music = d.path().join("Music");
    let saved = d.path().join("abc.flac");
    std::fs::write(&saved, b"not audio").unwrap();
    assert!(copied_file(&music, &saved, "Song", "Queen").is_none());
    let out = export_to_music(&music, &saved, "Song", "Queen", None).unwrap();
    assert_eq!(copied_file(&music, &saved, "Song", "Queen"), Some(out.clone()));
    std::fs::remove_file(&out).unwrap();
    assert!(copied_file(&music, &saved, "Song", "Queen").is_none());
    export_to_music(&music, &saved, "Song", "Queen", None).unwrap();
    export_to_music(&music, &saved, "Song", "Queen", None).unwrap();
    assert_eq!(std::fs::read_dir(music.join("Spotifry")).unwrap().count(), 1);
}

#[test]
fn not_really_audio_still_copies_as_is() {
    let d = tempfile::tempdir().unwrap();
    let saved = d.path().join("a.mp3");
    std::fs::write(&saved, b"made up bytes").unwrap();
    let out = export_to_music(d.path(), &saved, "T", "A", Some(&fixture("cover.jpg"))).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), b"made up bytes");
    assert_eq!(std::fs::read_dir(d.path().join("Spotifry")).unwrap().count(), 1);
}

#[test]
fn a_webm_becomes_an_opus_file_with_tags_and_cover() {
    let d = tempfile::tempdir().unwrap();
    let out = export_to_music(
        d.path(),
        &fixture("opus.webm"),
        "Song",
        "Queen - Topic",
        Some(&fixture("cover.jpg")),
    )
    .unwrap();
    assert_eq!(out.file_name().unwrap(), "Queen - Song.opus");
    assert_eq!(&std::fs::read(&out).unwrap()[..4], b"OggS");
    let tagged = lofty::read_from_path(&out).unwrap();
    let tag = tagged.primary_tag().unwrap();
    assert_eq!(tag.title().as_deref(), Some("Song"));
    assert_eq!(tag.artist().as_deref(), Some("Queen"));
    assert_eq!(tag.pictures().len(), 1);
    assert_eq!(std::fs::read_dir(d.path().join("Spotifry")).unwrap().count(), 1);
}

#[test]
fn a_broken_webm_is_copied_as_webm() {
    let d = tempfile::tempdir().unwrap();
    let saved = d.path().join("x.webm");
    std::fs::write(&saved, b"junk").unwrap();
    let out = export_to_music(d.path(), &saved, "S", "", None).unwrap();
    assert_eq!(out.file_name().unwrap(), "S.webm");
    assert_eq!(std::fs::read(&out).unwrap(), b"junk");
}

#[test]
fn a_missing_file_gives_none() {
    let d = tempfile::tempdir().unwrap();
    assert!(export_to_music(d.path(), &d.path().join("nope.mp3"), "S", "A", None).is_none());
}

#[test]
fn a_folder_already_called_spotifry_is_used_as_it_is() {
    let d = tempfile::tempdir().unwrap();
    let music = d.path().join("Spotifry");
    let saved = d.path().join("a.mp3");
    std::fs::write(&saved, b"x").unwrap();
    let out = export_to_music(&music, &saved, "S", "A", None).unwrap();
    assert_eq!(out, music.join("A - S.mp3"));
}
