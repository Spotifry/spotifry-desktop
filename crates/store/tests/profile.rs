use std::collections::BTreeMap;
use store::*;

fn s() -> Settings {
    Settings::new(PrefsFile::in_memory())
}
fn look(show: NameShow) -> NameLook {
    NameLook {
        show: Some(show),
        ..Default::default()
    }
}

#[test]
fn names_are_cleaned_and_cut_by_what_a_person_sees() {
    assert_eq!(clean_name("  Ali\n\tK  ", NAME_MAX), "Ali K");
    assert_eq!(clean_name("\u{200B}\u{FEFF}", NAME_MAX), "");
    assert_eq!(clean_name("a\u{200D}b", NAME_MAX), "a\u{200D}b");
    assert_eq!(cut_name("👍🏽👍🏽👍🏽", 2), "👍🏽👍🏽");
    assert_eq!(clean_note(&"x".repeat(200)).chars().count(), NOTE_MAX);
}

#[test]
fn name_is_cleaned_and_bio_is_cut() {
    let s = s();
    s.set_name(" Ali\nK ");
    assert_eq!(s.name(), "Ali K");
    s.set_bio(&format!("{}\n{}", "a".repeat(60), "b".repeat(90)));
    assert_eq!(s.bio().chars().count(), BIO_MAX);
    assert!(!s.bio().contains('\n'));
}

#[test]
fn photo_banner_frame_are_kept() {
    let p = PrefsFile::in_memory();
    let a = Settings::new(p.clone());
    a.set_photo(Some("photo-1.jpg"));
    a.set_banner(Some("banner-1.jpg"));
    a.set_frame(FrameId::Vinyl);
    let b = Settings::new(p);
    assert_eq!(b.photo().as_deref(), Some("photo-1.jpg"));
    assert_eq!(b.banner().as_deref(), Some("banner-1.jpg"));
    assert_eq!(b.frame(), FrameId::Vinyl);
}

#[test]
fn picked_artists_round_trip() {
    let s = s();
    let l = vec![
        PickedArtist {
            name: "Tulus".into(),
            url: "https://x/1".into(),
            thumbnail_url: None,
        },
        PickedArtist {
            name: "Queen".into(),
            url: "".into(),
            thumbnail_url: Some("https://t".into()),
        },
    ];
    s.change_picked_artists(&[], &l);
    assert_eq!(s.picked_artists(), l);
    assert_eq!(l[0].key(), "tulus");
}

#[test]
fn artist_names_round_trip_and_skip_broken_lines() {
    let m = BTreeMap::from([
        (
            "radiohead".to_string(),
            NameLook {
                show: Some(NameShow::Text),
                style: NameStyle::Gothic,
                logo_file: Some("a.png".into()),
                tint: Some(false),
            },
        ),
        ("x".to_string(), NameLook::default()),
    ]);
    assert_eq!(decode_artist_names(Some(&encode_artist_names(&m))), m);
    assert_eq!(
        decode_artist_names(Some("ok\t\tblock\t\t1\nnot a line\n\t\t"))
            .keys()
            .collect::<Vec<_>>(),
        vec!["ok"]
    );
    let s = s();
    s.set_artist_name(
        "x",
        NameLook {
            style: NameStyle::Pixel,
            ..Default::default()
        },
    );
    assert_eq!(s.artist_names()["x"].style, NameStyle::Pixel);
}

#[test]
fn shown_rules() {
    assert_eq!(NameStyle::of(Some("comic")), NameStyle::Classic);
    assert_eq!(NameStyle::of(None), NameStyle::Classic);
    assert_eq!(NameStyle::of(Some("neon")), NameStyle::Neon);

    let own = NameLook {
        show: Some(NameShow::Own),
        style: NameStyle::Brush,
        logo_file: Some("l.png".into()),
        tint: None,
    };
    let text = NameLook {
        show: Some(NameShow::Text),
        ..own.clone()
    };
    assert_eq!(shown_for_playlist(&text), Shown::Text(NameStyle::Brush));
    assert_eq!(
        shown_for_playlist(&own),
        Shown::Own {
            file: "l.png".into(),
            tint: true
        }
    );
    assert_eq!(
        shown_for_playlist(&look(NameShow::Own)),
        Shown::Text(NameStyle::Classic)
    );

    assert_eq!(shown_for_artist(None, true, true), Shown::Official { tint: false });
    assert_eq!(shown_for_artist(None, true, false), Shown::Text(NameStyle::Classic));
    assert_eq!(
        shown_for_artist(Some(&look(NameShow::Official)), true, true),
        Shown::Official { tint: false }
    );
    let tinted = NameLook {
        tint: Some(true),
        ..look(NameShow::Official)
    };
    assert_eq!(
        shown_for_artist(Some(&tinted), true, true),
        Shown::Official { tint: true }
    );
    let a = NameLook {
        logo_file: Some("a.png".into()),
        ..look(NameShow::Own)
    };
    assert_eq!(
        shown_for_artist(Some(&a), true, true),
        Shown::Own {
            file: "a.png".into(),
            tint: true
        }
    );
    let g = NameLook {
        style: NameStyle::Gothic,
        ..look(NameShow::Text)
    };
    assert_eq!(shown_for_artist(Some(&g), true, true), Shown::Text(NameStyle::Gothic));
    let b = NameLook {
        style: NameStyle::Block,
        ..look(NameShow::Official)
    };
    assert_eq!(shown_for_artist(Some(&b), true, false), Shown::Text(NameStyle::Block));
    assert_eq!(shown_for_artist(Some(&a), false, true), Shown::Official { tint: false });
}

#[test]
fn playlist_row_gives_a_look() {
    let p = model::Playlist {
        id: model::PlaylistId(1),
        name: "n".into(),
        created_at: 0,
        cover: None,
        name_style: Some("neon".into()),
        name_logo: Some("l.png".into()),
        logo_tint: false,
        name_show: Some("own".into()),
    };
    assert_eq!(
        playlist_look(&p),
        NameLook {
            show: Some(NameShow::Own),
            style: NameStyle::Neon,
            logo_file: Some("l.png".into()),
            tint: Some(false)
        }
    );
}

#[test]
fn fanart_key_is_trimmed() {
    let s = s();
    s.set_fanart_key("  k1 ");
    assert_eq!(s.fanart_key().as_deref(), Some("k1"));
}
