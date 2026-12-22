//! The window: its title bar, what its keys and close button do.

pub mod corner;
pub mod host;
pub mod mini;
pub mod rail;
pub mod skin;
mod skin_panels;
pub mod skin_store;
pub(crate) mod skin_view;
pub mod title_bar;

use crate::{AppState, Msg, WindowOp, desktop};
use engine::{Key, WindowCtl};

/// What the full-screen keys ask for: F11, Ctrl+Cmd+F on macOS, and Esc when full screen and nothing else wants it.
pub fn full_screen_key(key: Key, ctrl: bool, meta: bool, mac: bool, full: bool, esc_unused: bool) -> Option<WindowOp> {
    match key {
        Key::F(11) => Some(WindowOp::ToggleFullscreen),
        Key::Char('f') if mac && ctrl && meta => Some(WindowOp::ToggleFullscreen),
        Key::Escape if full && esc_unused => Some(WindowOp::LeaveFullscreen),
        _ => None,
    }
}

/// Reads this frame's window keys; the answer goes to `update` as `Msg::Window`.
pub fn read_keys(ui: &mut engine::Ui, full: bool, esc_unused: bool, mac: bool) -> Option<WindowOp> {
    let mods = engine::Mods {
        ctrl: true,
        logo: mac,
        ..Default::default()
    };
    let esc = full && esc_unused && ui.key_pressed(Key::Escape);
    if esc {
        return Some(WindowOp::LeaveFullscreen);
    }
    if ui.key_pressed(Key::F(11))
        || (mac
            && ui.shortcut(&engine::Shortcut {
                key: Key::Char('f'),
                mods,
            }))
    {
        return Some(WindowOp::ToggleFullscreen);
    }
    None
}

/// What the close button asks for: with the tray it hides the window, without it the app quits.
pub fn close_msg(state: &AppState) -> Option<Msg> {
    (!desktop::close_to_tray(state)).then_some(Msg::Quit)
}

/// What `Effect::Window` does; the message it returns goes back through `update`.
pub fn window_op(op: WindowOp, win: &mut WindowCtl, state: &AppState) -> Option<Msg> {
    match op {
        WindowOp::Minimize => win.minimize(),
        WindowOp::ToggleMaximize => win.toggle_maximize(),
        WindowOp::ToggleFullscreen => {
            let on = !win.is_fullscreen();
            win.set_fullscreen(on);
        }
        WindowOp::LeaveFullscreen => win.set_fullscreen(false),
        WindowOp::Raise => win.raise(state.desktop.activation_token.clone()),
        WindowOp::Mini(look) => {
            let scale = win.scale();
            let screen = win.screen_height();
            win.set_mini(look.map(|l| mini::fitted(l, scale, screen)));
        }
        WindowOp::Close => {
            let m = close_msg(state);
            if m.is_none() {
                win.hide();
            }
            return m;
        }
    }
    None
}

/// What `close_requested` calls: hides into the tray, or hands back `Msg::Quit` for the app to run.
pub fn on_close(state: &AppState, win: &mut WindowCtl) -> Option<Msg> {
    window_op(WindowOp::Close, win, state)
}
