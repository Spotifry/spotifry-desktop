use store::{PrefValue, PrefsFile, Settings};

#[test]
fn add_on_text_is_kept_as_written() {
    let p = PrefsFile::in_memory();
    let s = Settings::new(p.clone());
    assert_eq!(s.add_ons_raw(), None);
    p.edit()
        .put_string("add_ons", Some(r#"[{"key":"tidal","base":"https://a.example"}]"#))
        .commit()
        .unwrap();
    assert_eq!(
        s.add_ons_raw().as_deref(),
        Some(r#"[{"key":"tidal","base":"https://a.example"}]"#)
    );
    s.set_lossless_order_raw(r#"["addon-tidal","monochrome"]"#);
    assert_eq!(
        p.get("lossless_order"),
        Some(PrefValue::Str(r#"["addon-tidal","monochrome"]"#.into()))
    );
    s.set_add_on_names_raw(r#"{"tidal":"Tidal"}"#);
    assert!(s.add_on_names_raw().unwrap().contains("Tidal"));
}

#[test]
fn monochrome_and_jiosaavn_default_off() {
    let s = Settings::new(PrefsFile::in_memory());
    assert!(!s.monochrome() && !s.jiosaavn());
}

#[test]
fn lyrics_sources_shift_and_pick() {
    let s = Settings::new(PrefsFile::in_memory());
    s.set_lyrics_source("LRCLIB", false);
    assert!(s.lyrics_off().contains("LRCLIB"));
    s.set_lyrics_source("LRCLIB", true);
    assert!(s.lyrics_off().is_empty());
    s.set_lyrics_shift("abc", 9000);
    assert_eq!(s.lyrics_shifts()["abc"], 5000);
    s.set_lyrics_shift("abc", 0);
    assert!(!s.lyrics_shifts().contains_key("abc"));
    s.set_lyrics_pick("abc", Some("Musixmatch"));
    assert_eq!(s.lyrics_picks()["abc"], "Musixmatch");
    s.set_lyrics_pick("abc", None);
    assert!(s.lyrics_picks().is_empty());
}
