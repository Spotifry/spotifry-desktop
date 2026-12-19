use store::{Accent, FrameId, PrefsFile, Settings, about_this_device, setting_types};

#[test]
fn defaults_match_the_kotlin_app() {
    let s = Settings::new(PrefsFile::in_memory());
    assert!(s.hide_non_music());
    assert!(s.year_lookup());
    assert_eq!(s.volume(), 100);
    assert_eq!(s.cache_mb(), 1024);
    assert_eq!(s.accent(), (Accent::Ember, 0xFFFF8A3D));
    assert!(s.side_panel());
    assert!(!s.keep_in_tray());
    assert_eq!(s.update_checked(), 0);
    assert_eq!(s.badges_seen(), None);
}

#[test]
fn phone_accent_reads_as_ember_and_stays() {
    let p = PrefsFile::in_memory();
    p.edit().put_string("accent", Some("PHONE")).commit().unwrap();
    let s = Settings::new(p.clone());
    assert_eq!(s.accent().0, Accent::Ember);
    assert_eq!(p.get_string("accent").unwrap(), "PHONE");
    s.set_accent(Accent::Custom, 0xFF112233);
    assert_eq!(s.accent(), (Accent::Custom, 0xFF112233));
}

#[test]
fn home_picture_needs_the_file() {
    let s = Settings::new(PrefsFile::in_memory());
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("pic.jpg");
    std::fs::write(&f, b"x").unwrap();
    s.set_home_picture(Some(&f));
    assert_eq!(s.home_picture(), Some(f.clone()));
    std::fs::remove_file(&f).unwrap();
    assert_eq!(s.home_picture(), None);
}

#[test]
fn not_suggested_adds_and_removes() {
    let p = PrefsFile::in_memory();
    let s = Settings::new(p.clone());
    s.set_not_suggested("a", true);
    s.set_not_suggested("b", true);
    s.set_not_suggested("a", false);
    assert_eq!(s.not_suggested().into_iter().collect::<Vec<_>>(), ["b"]);
    assert_eq!(p.get("not_suggested").unwrap().type_name(), "set");
}

#[test]
fn volume_is_clamped() {
    let s = Settings::new(PrefsFile::in_memory());
    s.set_volume(140);
    assert_eq!(s.volume(), 100);
    s.set_volume(-3);
    assert_eq!(s.volume(), 0);
}

#[test]
fn device_keys_stay_out_of_backups() {
    for k in [
        "desktop_music_folder",
        "first_launch_seen",
        "update_last_check",
        "update_later",
        "playlist_order_3",
        "for_you",
        "fanart_key",
        "user_photo",
        "user_banner",
        "badges_seen",
    ] {
        assert!(about_this_device(k), "{k}");
    }
    for k in ["user_name", "fade_seconds", "keep_screen_on"] {
        assert!(!about_this_device(k), "{k}");
    }
}

#[test]
fn setting_types_cover_both_sound_sets() {
    let t = setting_types();
    assert_eq!(t["speed"], "float");
    assert_eq!(t["not_suggested"], "set");
    assert_eq!(t["set_speaker_eq_on"], "boolean");
    assert_eq!(t["set_headphones_tune_width"], "int");
    assert_eq!(t["recent_searches"], "string");
}

#[test]
fn frames_know_their_ids() {
    assert_eq!(FrameId::from_id("vinyl"), FrameId::Vinyl);
    assert_eq!(FrameId::from_id("zzz"), FrameId::None);
    assert_eq!(FrameId::Night.label(), "Night");
}
