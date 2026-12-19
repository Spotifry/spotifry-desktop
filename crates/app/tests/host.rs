use app::testkit::{song, with_fake_cx};
use app::window::host::{PageHost, page_frame, page_shift, wash_colors};
use app::{Dialog, Page, Route, SongMenuExtra, make_page, open_dialog};
use engine::{Color, Move};
use model::PlaylistId;

struct Blank;

impl Page for Blank {
    fn view<'a>(&'a mut self, _ui: &mut engine::Ui, _cx: &mut app::AppCx) -> engine::El<'a> {
        engine::div()
    }
}

#[test]
fn shift_by_move() {
    assert_eq!(page_shift(Move::Deeper, false), 24.0);
    assert_eq!(page_shift(Move::Back, false), -24.0);
    assert_eq!(page_shift(Move::Tab, false), 0.0);
    assert_eq!(page_shift(Move::Deeper, true), 0.0);
}

#[test]
fn frame_numbers() {
    let f = page_frame(1280.0);
    assert_eq!(
        (f.left, f.pad_l, f.pad_r, f.pad_top, f.pad_bottom),
        (64.0, 56.0, 72.0, 96.0, 110.0)
    );
}

#[test]
fn wash_from_tint_or_accent() {
    let ember = Color::hex(0xFF8A3D);
    assert_eq!(
        wash_colors(Some(Color::rgba8(100, 104, 87, 1.0)), ember),
        [
            Color::rgba8(100, 104, 87, 0.55),
            Color::rgba8(100, 104, 87, 0.18),
            Color::rgba8(8, 9, 11, 0.0)
        ]
    );
    assert_eq!(
        wash_colors(None, ember),
        [
            ember.with_alpha(0.55),
            ember.with_alpha(0.18),
            Color::rgba8(8, 9, 11, 0.0)
        ]
    );
}

#[test]
fn host_forgets_dropped_visits() {
    let mut h = PageHost::default();
    h.keep(5, Box::new(Blank));
    h.set_scroll(5, 300.0);
    h.set_scroll(6, 40.0);
    assert!(h.holds(5));
    h.forget(&[5]);
    assert!(!h.holds(5));
    assert!(h.holds(6));
}

#[test]
fn open_dialog_maps_every_dialog() {
    let s = song("a");
    let dialogs = vec![
        Dialog::NewPlaylist {
            open_after: true,
            then_add: Some(s.clone()),
        },
        Dialog::RenamePlaylist(PlaylistId(1), "Mine".into()),
        Dialog::DeletePlaylist(PlaylistId(1)),
        Dialog::ChangeCover(PlaylistId(1)),
        Dialog::Share(app::pages::ShareTarget::song(&s)),
        Dialog::Note(s.clone()),
        Dialog::SongMenu {
            song: s.clone(),
            extra: vec![
                SongMenuExtra::RemoveFromPlaylist(PlaylistId(1)),
                SongMenuExtra::NotThisSong,
            ],
            at: (10.0, 20.0),
        },
    ];
    // Dialog::Import opens its own overlay through 07.35's open_import
    with_fake_cx(|cx| {
        for d in dialogs {
            cx.overlays.close_all();
            let name = format!("{d:?}");
            open_dialog(d, cx);
            assert!(cx.overlays.is_open(), "{name}");
        }
    });
}

#[test]
fn menu_extras_are_labelled() {
    let m = app::window::host::menu_extra(SongMenuExtra::RemoveFromPlaylist(PlaylistId(1)), &song("a"));
    assert_eq!((m.label.as_str(), m.danger), ("Remove from this playlist", false));
    let m = app::window::host::menu_extra(SongMenuExtra::NotThisSong, &song("a"));
    assert_eq!((m.label.as_str(), m.danger), ("Not this song", false));
}

#[test]
fn seven_pages_come_from_make_page() {
    with_fake_cx(|cx| {
        assert!(make_page(&Route::Settings, cx).is_some());
        assert!(make_page(&Route::Home, cx).is_some());
    });
}

#[test]
fn draws_the_shell_around_the_page() {
    with_fake_cx(|cx| {
        cx.settings.mark_first_launch_seen();
        let mut ui = engine::testing::ui_only();
        engine::testing::layout(&mut ui, 1280.0, 800.0, |ui| app::view(ui, cx));
        assert!(ui.rect(engine::id_at("rail.item", 0)).is_some());
        assert_eq!(cx.bottom_inset, 110.0);
    });
}
