// the minimise, maximise and close boxes of a window that draws its own title bar

use super::hover;
use crate::gfx::Color;
use crate::ui::{El, Role, Ui, div, icon, row, sub};
use crate::window::{Chrome, WindowCtl};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Minimise,
    ToggleMaximise,
    Close,
}

// the three boxes and which one was clicked this frame; empty where the system draws the controls (macOS)
pub fn window_controls_for<'a>(ui: &mut Ui, chrome: Chrome, maximised: bool) -> (El<'a>, Option<Control>) {
    if !chrome.own_controls {
        return (div(), None);
    }
    let th = *ui.theme();
    let base = crate::id("widgets.window");
    let all = [
        (Control::Minimise, "win-min", "Minimise"),
        (
            Control::ToggleMaximise,
            if maximised { "win-restore" } else { "win-max" },
            if maximised { "Restore" } else { "Maximise" },
        ),
        (Control::Close, "win-close", "Close"),
    ];
    let mut hit = None;
    let mut strip = row().gap(4.0).no_shrink();
    for (i, (what, name, label)) in all.into_iter().enumerate() {
        let id = sub(base, i as u64 + 1);
        if ui.clicked(id) {
            hit = Some(what);
        }
        let t = hover(ui, id);
        // close turns red with a white icon, the others take the plain ink wash
        let (wash, icon_color) = if what == Control::Close {
            (Color::hex(0xE5484D).with_alpha(t), th.ink(0.55).lerp(Color::WHITE, t))
        } else {
            (th.ink(0.08 * t), th.ink(0.55).lerp(th.ink, t))
        };
        strip = strip.child(
            row()
                .id(id)
                .size(30.0, 30.0)
                .no_shrink()
                .justify_center()
                .radius(8.0)
                .bg(wash)
                .role(Role::Button)
                .label(label)
                .child(icon(name, 16.0, icon_color)),
        );
    }
    (strip, hit)
}

// the controls for this window; a click acts on it straight away
pub fn window_controls<'a>(ui: &mut Ui, win: &mut WindowCtl) -> El<'a> {
    let (el, hit) = window_controls_for(ui, win.chrome(), win.is_maximized());
    match hit {
        Some(Control::Minimise) => win.minimize(),
        Some(Control::ToggleMaximise) => win.toggle_maximize(),
        Some(Control::Close) => win.request_close(),
        None => {}
    }
    el
}
