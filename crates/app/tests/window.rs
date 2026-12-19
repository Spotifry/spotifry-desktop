use app::testkit::harness;
use app::window::close_msg;
use app::window::title_bar::view_for;
use app::{Msg, WindowOp};
use engine::{Chrome, Key, id, testing};

fn full_screen_key(key: Key, ctrl: bool, meta: bool, mac: bool, full: bool, esc_unused: bool) -> Option<WindowOp> {
    app::window::full_screen_key(key, ctrl, meta, mac, full, esc_unused)
}

#[test]
fn f11_toggles() {
    assert_eq!(
        full_screen_key(Key::F(11), false, false, false, false, false),
        Some(WindowOp::ToggleFullscreen)
    );
}

#[test]
fn mac_ctrl_cmd_f() {
    assert_eq!(
        full_screen_key(Key::Char('f'), true, true, true, false, false),
        Some(WindowOp::ToggleFullscreen)
    );
    assert_eq!(full_screen_key(Key::Char('f'), true, true, false, false, false), None);
}

#[test]
fn esc_leaves_only_when_unused() {
    assert_eq!(
        full_screen_key(Key::Escape, false, false, false, true, true),
        Some(WindowOp::LeaveFullscreen)
    );
    assert_eq!(full_screen_key(Key::Escape, false, false, false, true, false), None);
    assert_eq!(full_screen_key(Key::Escape, false, false, false, false, true), None);
}

#[test]
fn close_without_tray_quits() {
    assert_eq!(close_msg(&harness().state), Some(Msg::Quit));
}

fn bar_rects(chrome: Chrome) -> (engine::Rect, Option<engine::Rect>) {
    let mut ui = testing::ui_only();
    let build = |ui: &mut engine::Ui| view_for(ui, chrome, None);
    testing::layout(&mut ui, 1280.0, 800.0, build);
    testing::layout(&mut ui, 1280.0, 800.0, build);
    (
        ui.rect(id("title.brand")).expect("brand"),
        ui.rect(engine::ui::sub(id("widgets.window"), 3)),
    )
}

#[test]
fn title_bar_layout() {
    let plain = Chrome {
        own_controls: true,
        left_inset: 0.0,
        bar_height: 52.0,
    };
    let (brand, close) = bar_rects(plain);
    assert_eq!(brand.x, 22.0);
    let close = close.expect("close box");
    assert_eq!(close.x + close.w, 1280.0 - 16.0);
    let mac = Chrome {
        own_controls: false,
        left_inset: 78.0,
        bar_height: 52.0,
    };
    let (brand, close) = bar_rects(mac);
    assert_eq!(brand.x, 78.0);
    assert!(close.is_none());
}
