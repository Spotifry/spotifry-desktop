use audio::AudioError;
use audio::decode::{Session, read_beats};
use audio::stream::reader::FileReader;
use audio::testutil::TempFolder;
use audio::testutil::{wav_clicks, wav_sine};
use std::path::{Path, PathBuf};
use symphonia::core::io::MediaSource;

fn fixture(f: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(f)
}
fn file(f: &str) -> Box<dyn MediaSource> {
    file_at(fixture(f))
}
fn file_at(p: PathBuf) -> Box<dyn MediaSource> {
    Box::new(FileReader::open(&p).unwrap())
}
fn ext(f: &str) -> Option<&str> {
    f.rsplit('.').next()
}

#[test]
fn every_format_we_meet_plays() {
    for (f, codec, lossless) in [
        ("sine.flac", "flac", true),
        ("sine.m4a", "aac", false),
        ("sine.webm", "opus", false),
        ("sine.opus", "opus", false),
        ("sine.mp3", "mp3", false),
        ("sine.ogg", "vorbis", false),
    ] {
        let mut s = Session::open(file(f), ext(f), 48_000).unwrap();
        assert_eq!(s.info().codec, codec, "{f}");
        assert_eq!(s.info().lossless, lossless);
        let mut n = 0;
        while let Some(c) = s.next_stereo() {
            n += c.len() / 2;
        }
        assert!((n as i64 - 48_000).abs() < 3_000, "{f}: {n} frames");
    }
    let hi = Session::open(file("sine24.flac"), Some("flac"), 96_000).unwrap();
    assert_eq!(hi.info().bits, Some(24));
    assert_eq!(hi.info().sample_rate, 96_000);
}

#[test]
fn an_accurate_seek_lands_where_asked() {
    let d = TempFolder::new("decode");
    std::fs::write(d.join("long.wav"), wav_sine(440.0, 6.0, 44_100, 2, 0.5)).unwrap();
    let mut s = Session::open(file_at(d.join("long.wav")), Some("wav"), 48_000).unwrap();
    assert_eq!(s.seek(4_000), 4_000);
    let rest: usize = std::iter::from_fn(|| s.next_stereo()).map(|c| c.len() / 2).sum();
    assert!((rest as i64 - 96_000).abs() < 1_500);
}

#[test]
fn damaged_and_unknown_files_give_plain_errors() {
    assert!(matches!(
        Session::open(file("damaged.m4a"), Some("m4a"), 48_000),
        Err(AudioError::Damaged)
    ));
    assert_eq!(
        AudioError::Unsupported.to_string(),
        "This song comes in a format Spotifry can't play yet."
    );
}

#[test]
fn the_beat_reader_reads_a_stretch() {
    let d = TempFolder::new("decode");
    std::fs::write(d.join("clicks.wav"), wav_clicks(20, 120, 130)).unwrap();
    let g = read_beats(&d.join("clicks.wav"), 2_000, 18_000).unwrap();
    assert!((g.bpm() - 120.0).abs() < 1.0 && g.whole);
}
