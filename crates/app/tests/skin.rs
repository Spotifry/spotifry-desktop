use app::window::skin::{Colors, Hit, Part, Sheet, SkinError, View, eq_curve, eq_parts, load, parts, pl_parts};
use std::io::{Cursor, Write};

fn bmp() -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(4, 4, image::Rgba([9, 9, 9, 255]))
        .write_to(&mut out, image::ImageFormat::Bmp)
        .unwrap();
    out.into_inner()
}

fn zip_of(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in files {
        w.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(bytes).unwrap();
    }
    w.finish().unwrap().into_inner()
}

#[test]
fn main_only_loads() {
    let skin = load(&zip_of(&[("main.bmp", bmp())])).unwrap();
    assert_eq!(skin.sheets.len(), 1);
}

#[test]
fn names_ignore_case_and_folders() {
    let skin = load(&zip_of(&[("Skin/MAIN.BMP", bmp()), ("Skin/Nums_Ex.bmp", bmp())])).unwrap();
    assert!(skin.sheets.contains_key(&Sheet::Main));
    assert!(skin.sheets.contains_key(&Sheet::Numbers));
}

#[test]
fn what_is_not_a_skin() {
    assert_eq!(load(b"junk").unwrap_err(), SkinError::NotASkin);
    assert_eq!(load(&zip_of(&[("text.bmp", bmp())])).unwrap_err(), SkinError::NotASkin);
    assert_eq!(
        load(&zip_of(&[("main.bmp", vec![1, 2, 3])])).unwrap_err(),
        SkinError::NotASkin
    );
}

#[test]
fn oversized_entry_is_rejected() {
    let zip = zip_of(&[("main.bmp", vec![0; 9 * 1024 * 1024])]);
    assert_eq!(load(&zip).unwrap_err(), SkinError::TooBig);
}

fn view() -> View<'static> {
    View {
        title: "a",
        position_ms: 0,
        duration_ms: 200_000,
        volume: 0.0,
        playing: true,
        shuffle: false,
        repeat: false,
        stereo: true,
        eq_open: false,
        pl_open: false,
        pressed: None,
        scroll: 0,
    }
}

fn of(v: &View, sheet: Sheet) -> Vec<Part> {
    parts(v).into_iter().filter(|p| p.sheet == sheet).collect()
}

#[test]
fn seek_thumb_ends() {
    let thumb = |v: &View| {
        of(v, Sheet::Posbar)
            .into_iter()
            .find(|p| p.src[2] == 29)
            .map(|p| p.at.0)
    };
    assert_eq!(thumb(&view()), Some(16));
    assert_eq!(
        thumb(&View {
            position_ms: 200_000,
            ..view()
        }),
        Some(235)
    );
    assert_eq!(
        thumb(&View {
            duration_ms: 0,
            ..view()
        }),
        None
    );
}

#[test]
fn volume_ends() {
    let v = of(&view(), Sheet::Volume);
    assert_eq!((v[0].src[1], v[1].at.0), (0, 107));
    let v = of(
        &View {
            volume: 100.0,
            ..view()
        },
        Sheet::Volume,
    );
    assert_eq!((v[0].src[1], v[1].at.0), (405, 158));
}

#[test]
fn time_digits() {
    let digits: Vec<u32> = of(
        &View {
            position_ms: 754_000,
            ..view()
        },
        Sheet::Numbers,
    )
    .iter()
    .map(|p| p.src[0] / 9)
    .collect();
    assert_eq!(digits, [1, 2, 3, 4]);
}

#[test]
fn shuffle_on_uses_the_lit_row() {
    let row = |v: &View| {
        of(v, Sheet::Shufrep)
            .into_iter()
            .find(|p| p.at == (164, 89))
            .unwrap()
            .src[1]
    };
    assert_eq!(row(&view()), 0);
    assert_eq!(
        row(&View {
            shuffle: true,
            ..view()
        }),
        30
    );
    assert_eq!(
        row(&View {
            shuffle: true,
            pressed: Some(Hit::Shuffle),
            ..view()
        }),
        45
    );
}

#[test]
fn unknown_letters_are_blank_and_short_titles_do_not_scroll() {
    let v = View {
        title: "a字😀",
        scroll: 7,
        ..view()
    };
    let cells: Vec<(u32, u32)> = of(&v, Sheet::Text).iter().map(|p| (p.src[0], p.src[1])).collect();
    assert_eq!(cells, [(0, 0), (150, 0), (150, 0)]);
}

#[test]
fn long_title_wraps() {
    let title = "abcdefghijklmnopqrstuvwxyzabcdefghij";
    // 36 letters and the 7 of the gap: scrolling by all 43 is back at the start
    let at = |scroll| {
        of(
            &View {
                title,
                scroll,
                ..view()
            },
            Sheet::Text,
        )
    };
    assert_eq!(at(0).len(), 30);
    assert_eq!(at(0), at(43));
    assert_eq!(at(42)[1].src, at(0)[0].src);
}

fn sized(w: u32, h: u32) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image::RgbaImage::new(w, h)
        .write_to(&mut out, image::ImageFormat::Bmp)
        .unwrap();
    out.into_inner()
}

#[test]
fn sheets_far_over_the_format_are_dropped_and_repeats_ignored() {
    let skin = load(&zip_of(&[
        ("main.bmp", bmp()),
        ("text.bmp", sized(513, 8)),
        ("a/main.bmp", sized(8, 8)),
    ]))
    .unwrap();
    assert_eq!(skin.sheets.len(), 1);
    assert_eq!(skin.sheets[&Sheet::Main].width(), 4);
}

#[test]
fn lower_case_accents_use_the_skin_letters() {
    let cells: Vec<(u32, u32)> = of(
        &View {
            title: "öäå", ..view()
        },
        Sheet::Text,
    )
    .iter()
    .map(|p| (p.src[0], p.src[1]))
    .collect();
    assert_eq!(cells, [(5, 12), (10, 12), (0, 12)]);
}

#[test]
fn eq_and_playlist_show_the_press() {
    let at = |pressed, at| {
        of(&View { pressed, ..view() }, Sheet::Shufrep)
            .into_iter()
            .find(|p| p.at == at)
            .unwrap()
            .src[0]
    };
    assert_eq!(at(Some(Hit::Eq), (219, 58)), 46);
    assert_eq!(at(Some(Hit::Pl), (242, 58)), 69);
}

#[test]
fn eq_and_playlist_art_load() {
    let skin = load(&zip_of(&[
        ("main.bmp", bmp()),
        ("EQMAIN.BMP", bmp()),
        ("pledit.bmp", bmp()),
    ]))
    .unwrap();
    assert!(skin.sheets.contains_key(&Sheet::Eqmain) && skin.sheets.contains_key(&Sheet::Pledit));
}

#[test]
fn playlist_colours_are_read_and_bad_ones_fall_back() {
    let text = "[Text]\r\nNormal=#112233\r\nCurrent = 445566\r\nNormalBG=#zz\r\nSelectedBG=#ö\r\n";
    let skin = load(&zip_of(&[("main.bmp", bmp()), ("Pledit.txt", text.into())])).unwrap();
    let d = Colors::default();
    assert_eq!(
        skin.colors,
        Colors {
            normal: [0x11, 0x22, 0x33],
            current: [0x44, 0x55, 0x66],
            ..d
        }
    );
    assert_eq!(
        (d.normal, d.current, d.bg, d.selected),
        ([0, 255, 0], [255; 3], [0; 3], [0, 0, 255])
    );
}

#[test]
fn eq_thumbs_reach_both_ends_and_on_lights() {
    let mut levels = [0; 10];
    levels[0] = -1200;
    levels[9] = 1200;
    let thumbs = |p: Vec<Part>| -> Vec<(u32, u32)> { p.iter().filter(|p| p.src[2] == 11).map(|p| p.at).collect() };
    let got = thumbs(eq_parts(&levels, true, None));
    assert_eq!((got[1], got[10]), ((79, 90), (241, 38)));
    let on = |on| {
        eq_parts(&levels, on, None)
            .iter()
            .find(|p| p.at == (14, 18))
            .unwrap()
            .src[0]
    };
    assert_eq!((on(true), on(false)), (69, 10));
}

#[test]
fn flat_curve_is_the_middle() {
    assert_eq!(eq_curve(&[0; 10]), [9; 113]);
    assert_eq!((eq_curve(&[1200; 10])[0], eq_curve(&[-1200; 10])[112]), (0, 18));
}

#[test]
fn playlist_frame_fits_and_the_handle_reaches_both_ends() {
    let handle = |at| pl_parts(at, false).into_iter().find(|p| p.src[2] == 8).unwrap().at;
    assert_eq!((handle(0.0), handle(1.0)), ((260, 20), (260, 118)));
    for p in pl_parts(0.5, true) {
        assert!(p.at.0 + p.src[2] <= 275 && p.at.1 + p.src[3] <= 174);
    }
}

#[test]
fn open_windows_light_their_buttons() {
    let at = |v: &View, at| of(v, Sheet::Shufrep).into_iter().find(|p| p.at == at).unwrap().src[1];
    let v = View {
        eq_open: true,
        ..view()
    };
    assert_eq!((at(&v, (219, 58)), at(&v, (242, 58))), (73, 61));
}

fn with_windows_open(songs: &str, index: usize) -> app::testkit::Harness {
    let sheet = || std::sync::Arc::new(image::RgbaImage::new(4, 4));
    let skin = app::window::skin::Skin {
        sheets: [
            (Sheet::Main, sheet()),
            (Sheet::Eqmain, sheet()),
            (Sheet::Pledit, sheet()),
        ]
        .into(),
        stamp: 1,
        colors: Default::default(),
    };
    let mut h = app::testkit::Harness::start(550, 812);
    h.state.ui.skin = Some(std::sync::Arc::new(skin));
    (
        h.state.ui.mini,
        h.state.ui.mini_skin,
        h.state.ui.mini_eq,
        h.state.ui.mini_pl,
    ) = (true, true, true, true);
    h.frame();
    queue(&mut h, songs, index);
    h
}

fn queue(h: &mut app::testkit::Harness, prefix: &str, index: usize) {
    h.state.player.queue = (0..40)
        .map(|i| {
            serde_json::from_value(serde_json::json!({
                "id": format!("{prefix}{i}"), "title": "t", "artist": "a", "duration_sec": 1
            }))
            .unwrap()
        })
        .collect();
    h.state.player.index = index;
    h.frame();
    h.frame();
}

#[test]
fn a_quick_click_on_a_band_keeps_the_change() {
    let mut h = with_windows_open("a", 0);
    h.state.sound.eq_levels_mb[0] = 600;
    h.state.sound.eq_on = false;
    h.click(engine::sub(engine::id("mini.skin.eq"), 0));
    assert_eq!((h.state.sound.eq_levels_mb[0], h.state.sound.eq_on), (0, true));
}

#[test]
fn a_new_queue_brings_the_playing_song_back_into_view() {
    let mut h = with_windows_open("a", 0);
    let list = engine::id("mini.skin.list");
    h.click(engine::sub(list, u64::MAX - 1));
    assert!(!h.shows(engine::sub(list, 0)), "scrolled down by the handle");
    queue(&mut h, "b", 0);
    assert!(h.shows(engine::sub(list, 0)));
}

#[test]
fn a_name_is_only_ever_read_once() {
    // otherwise 256 broken copies of one picture are all unpacked
    let zip = zip_of(&[("a/main.bmp", vec![1, 2, 3]), ("main.bmp", bmp())]);
    assert_eq!(load(&zip).unwrap_err(), SkinError::NotASkin);
}
