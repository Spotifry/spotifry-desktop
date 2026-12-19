use app::testkit::{song, with_fake_cx};
use app::widgets::{
    SongRowArgs, artist_line, click_outcome, clock, row_kind_label, shelf, song_row, text_action, tile, time_text,
};
use engine::{Mods, id, testing};
use model::SongId;

fn local(path: &str) -> model::Song {
    let mut s = song("x");
    s.id = SongId(format!("local:{path}"));
    s
}

#[test]
fn format_label() {
    assert_eq!(row_kind_label(&local("/m/a.flac")), Some("FLAC".into()));
    assert_eq!(row_kind_label(&local("/m/a.mp3")), Some("MP3".into()));
    assert_eq!(row_kind_label(&local("/m/a.opus")), Some("OPUS".into()));
    assert_eq!(row_kind_label(&song("dQw4w9WgXcQ")), None);
}

#[test]
fn suggested_artist_line() {
    let mut s = song("a");
    s.artist = "Beach House".into();
    assert_eq!(artist_line(&s, true), "Beach House · suggested for you");
    assert_eq!(artist_line(&s, false), "Beach House");
}

#[test]
fn clocks() {
    assert_eq!(clock(187_000), "3:07");
    assert_eq!(clock(0), "0:00");
    assert_eq!(clock(3_725_000), "1:02:05");
}

#[test]
fn ctrl_or_shift_click_picks() {
    let mods = |cmd, shift| Mods {
        ctrl: cmd && !cfg!(target_os = "macos"),
        logo: cmd && cfg!(target_os = "macos"),
        shift,
        ..Mods::default()
    };
    assert_eq!(click_outcome(mods(true, false), false).pick, Some(false));
    assert_eq!(click_outcome(mods(false, true), false).pick, Some(true));
    assert_eq!(click_outcome(mods(true, true), false).pick, Some(false));
    assert_eq!(click_outcome(mods(false, false), true).pick, Some(false));
    let plain = click_outcome(mods(false, false), false);
    assert!(plain.play && plain.pick.is_none());
}

fn args(song: &model::Song) -> SongRowArgs<'_> {
    SongRowArgs {
        id: id("row"),
        song,
        index: 0,
        now: false,
        playing: false,
        saved: false,
        download: audio::DownloadState::Idle,
        uncopied: None,
        select: None,
        handle: false,
        with_cover: true,
        save_button: true,
        compact: false,
    }
}

#[test]
fn row_layout_and_clicks() {
    with_fake_cx(|cx| {
        let s = song("a");
        let mut ui = testing::ui_only();
        let mut seen = Default::default();
        for _ in 0..2 {
            testing::layout(&mut ui, 1000.0, 600.0, |ui| {
                let (el, out) = song_row(ui, cx, &args(&s));
                seen = out;
                engine::col().child(el)
            });
        }
        let r = ui.rect(id("row")).expect("row");
        assert_eq!((r.h, r.w), (60.0, 1000.0));
        // a plain click plays
        testing::pointer(&mut ui, 300.0, 30.0);
        testing::layout(&mut ui, 1000.0, 600.0, |ui| song_row(ui, cx, &args(&s)).0);
        testing::press(&mut ui, Mods::default());
        testing::layout(&mut ui, 1000.0, 600.0, |ui| song_row(ui, cx, &args(&s)).0);
        testing::release(&mut ui);
        testing::layout(&mut ui, 1000.0, 600.0, |ui| {
            let (el, out) = song_row(ui, cx, &args(&s));
            seen = out;
            el
        });
        assert!(seen.play, "{seen:?}");
    });
}

#[test]
fn small_widgets_lay_out() {
    with_fake_cx(|_| {
        let mut ui = testing::ui_only();
        for _ in 0..3 {
            testing::layout(&mut ui, 800.0, 400.0, |ui| {
                let items = (0..10)
                    .map(|i| tile(ui, engine::id_at("t", i), None, "Title", "Line").0)
                    .collect();
                engine::col()
                    .child(shelf(ui, id("shelf"), items))
                    .child(text_action(ui, id("act"), Some("play"), "Play all", true))
                    .child(time_text(187_000, 13.0, engine::Color::WHITE))
            });
        }
        // ten 160 px tiles do not fit 800 px: the right arrow shows, the left one does not
        assert!(ui.rect(engine::sub(id("shelf"), 4)).is_some());
        assert!(ui.rect(engine::sub(id("shelf"), 3)).is_none());
    });
}

#[test]
fn held_handle_lifts_the_row() {
    with_fake_cx(|cx| {
        let s = song("a");
        let a = SongRowArgs {
            handle: true,
            save_button: false,
            ..args(&s)
        };
        let mut ui = testing::ui_only();
        for _ in 0..2 {
            testing::layout(&mut ui, 1000.0, 600.0, |ui| engine::col().child(song_row(ui, cx, &a).0));
        }
        let rest = ui.rect(id("row")).expect("row");
        // the handle sits first in the row: 10 px padding, 20 px wide
        testing::pointer(&mut ui, 20.0, 30.0);
        testing::layout(&mut ui, 1000.0, 600.0, |ui| engine::col().child(song_row(ui, cx, &a).0));
        testing::press(&mut ui, Mods::default());
        let mut seen = Default::default();
        testing::layout(&mut ui, 1000.0, 600.0, |ui| {
            let (el, out) = song_row(ui, cx, &a);
            seen = out;
            engine::col().child(el)
        });
        assert!(seen.drag_start, "{seen:?}");
        testing::layout(&mut ui, 1000.0, 600.0, |ui| engine::col().child(song_row(ui, cx, &a).0));
        let lifted = ui.rect(id("row")).expect("row");
        assert_eq!(lifted.x - rest.x, 6.0);
    });
}
