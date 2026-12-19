use std::collections::BTreeMap;
use std::io::{Cursor, Write};
use store::*;

const FIXTURE: &str = include_str!("fixtures/phone-backup.json");
const JPEG: [u8; 6] = [0xFF, 0xD8, 0xFF, 0xE0, 1, 2];
const PNG: [u8; 12] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4];

fn no_files() -> BTreeMap<String, Vec<u8>> {
    BTreeMap::new()
}

fn msg(r: Result<BackupFile>) -> String {
    match r {
        Err(StoreError::Backup(m)) => m,
        other => panic!("expected a backup error, got {other:?}"),
    }
}

fn zip_of(entries: &[(&str, Vec<u8>)]) -> Cursor<Vec<u8>> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (n, b) in entries {
        z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(b).unwrap();
    }
    Cursor::new(z.finish().unwrap().into_inner())
}

fn json_zip(json: &str) -> Cursor<Vec<u8>> {
    zip_of(&[("backup.json", json.as_bytes().to_vec())])
}

#[test]
fn phone_backup_decodes() {
    let b = decode_backup(FIXTURE, &no_files()).unwrap();
    assert_eq!(
        (
            b.songs.len(),
            b.playlists.len(),
            b.history.len(),
            b.plays.len(),
            b.listens.len()
        ),
        (2, 1, 2, 1, 2)
    );
    assert_eq!(b.songs[0].saved_at, Some(1699000000000));
    assert_eq!(b.playlists[0].order.as_deref(), Some("title"));
    assert!(b.listens[1].skipped);
    assert!(!b.settings.contains_key("x"));
    assert_eq!(b.settings.len(), 6);
    assert_eq!(b.settings["fade_seconds"], PrefValue::Int(4));
    assert_eq!(b.settings["speed"], PrefValue::Float(1.25));
    assert_eq!(b.notes.len(), 1);
    assert_eq!(b.trims.len(), 1);
    assert!(b.artist_logos.is_empty());
}

#[test]
fn round_trip_is_identical() {
    let a = decode_backup(FIXTURE, &no_files()).unwrap();
    assert_eq!(decode_backup(&a.encode(), &no_files()).unwrap(), a);
}

#[test]
fn zip_round_trip_with_pictures() {
    let mut b = decode_backup(FIXTURE, &no_files()).unwrap();
    b.playlists[0].cover = Some(JPEG.to_vec());
    b.playlists[0].name_logo = Some(PNG.to_vec());
    b.artist_logos.insert("Artist A.png".into(), PNG.to_vec());
    let mut out = Cursor::new(Vec::new());
    write_backup(&b, &mut out).unwrap();
    assert_eq!(read_backup(Cursor::new(out.into_inner())).unwrap(), b);
}

#[test]
fn summary_counts_and_names_add_ons() {
    let mut b = decode_backup(FIXTURE, &no_files()).unwrap();
    assert_eq!(b.summary(), "1 playlist, 2 songs, 1 trim");
    let put = |b: &mut BackupFile, s: &str| {
        b.settings.insert("add_ons".into(), PrefValue::Str(s.into()));
    };
    put(&mut b, r#"[{"name":"Tidal","base":"https://t.example"}]"#);
    assert_eq!(
        b.summary(),
        "1 playlist, 2 songs, 1 trim, and this add-on: Tidal (t.example)"
    );
    put(&mut b, r#"[{"base":"https://t.example:8080/x"},{"name":"B"}]"#);
    assert_eq!(
        b.summary(),
        "1 playlist, 2 songs, 1 trim, and these add-ons: unnamed (t.example), B"
    );
}

#[test]
fn hostile_zips_change_nothing() {
    assert_eq!(msg(read_backup(Cursor::new(b"not a zip".to_vec()))), NOT_A_BACKUP);
    assert_eq!(msg(read_backup(zip_of(&[("other.txt", vec![1])]))), NOT_A_BACKUP);
    assert_eq!(msg(read_backup(json_zip(r#"{"format":2}"#))), NEWER_BACKUP);
    assert_eq!(msg(read_backup(json_zip("{}"))), NOT_A_BACKUP);
    for id in ["..\\..\\x", "C:x", "a/b", ".."] {
        let j = format!(r#"{{"format":1,"songs":[{{"id":{}}}]}}"#, serde_json::json!(id));
        assert_eq!(msg(read_backup(json_zip(&j))), NOT_A_BACKUP, "{id}");
    }
    assert!(read_backup(json_zip(r#"{"format":1,"songs":[{"id":"dQw4w9WgXcQ"}]}"#)).is_ok());

    let j = r#"{"format":1,"artistLogos":["../x.png","ok.png"]}"#;
    let b = read_backup(zip_of(&[
        ("backup.json", j.as_bytes().to_vec()),
        ("artist_logos/../x.png", PNG.to_vec()),
        ("artist_logos/ok.png", PNG.to_vec()),
    ]))
    .unwrap();
    assert_eq!(b.artist_logos.keys().collect::<Vec<_>>(), ["ok.png"]);

    let j = r#"{"format":1,"playlists":[{"name":"x","cover":"covers/0.jpg"}]}"#;
    let mut big = JPEG.to_vec();
    big.resize(5 * 1024 * 1024, 0);
    let b = read_backup(zip_of(&[("backup.json", j.as_bytes().to_vec()), ("covers/0.jpg", big)])).unwrap();
    assert_eq!(b.playlists[0].cover, None);

    let mut huge = br#"{"format":1,"pad":""#.to_vec();
    huge.resize(32 * 1024 * 1024 + 10, b'a');
    huge.extend_from_slice(b"\"}");
    assert_eq!(msg(read_backup(zip_of(&[("backup.json", huge)]))), NOT_A_BACKUP);
}

#[test]
fn old_backup_without_name_fields_gets_defaults() {
    let b = decode_backup(
        r#"{"format":1,"playlists":[{"name":"x","createdAt":1,"songs":[]}]}"#,
        &no_files(),
    )
    .unwrap();
    let p = &b.playlists[0];
    assert_eq!(
        (p.name_style.clone(), p.logo_tint, p.name_logo.clone()),
        (None, true, None)
    );
}

#[test]
fn not_a_png_logo_is_left_out() {
    let j = r#"{"format":1,"playlists":[{"name":"x","nameLogo":"name_logos/0.png"}]}"#;
    let b = read_backup(zip_of(&[
        ("backup.json", j.as_bytes().to_vec()),
        ("name_logos/0.png", JPEG.to_vec()),
    ]))
    .unwrap();
    assert_eq!(b.playlists[0].name_logo, None);
}

#[test]
fn file_name_has_the_date() {
    assert_eq!(
        backup_file_name(jiff::civil::date(2026, 12, 17)),
        "spotifry-backup-2026-12-17.zip"
    );
}
