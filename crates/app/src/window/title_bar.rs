//! The 52 px bar across the top: brand, window buttons and the frosted strip pages scroll under.

use crate::AppCx;
use engine::widgets::{icon_button, window_controls, window_controls_for};
use engine::{Backdrop, Chrome, Color, El, Mask, TextStyle, Ui, div, id, row, text};

const STRIP_H: f32 = 76.0;

pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx<'a, '_>) -> El<'a> {
    // Now playing puts its own Back where the brand sits and needs no frost
    let plain = *cx.nav.current() == crate::Route::NowPlaying;
    // the welcome screens have no panel to open
    let panel = (!crate::pages::FirstLaunch::is_fresh(cx)).then(|| {
        let mini = mini_button(ui, cx);
        row()
            .gap(4.0)
            .child(mini)
            .child(crate::pages::side_panel::button(ui, cx))
    });
    let chip = crate::pages::saving_chip(ui, cx);
    match cx.win.as_deref_mut() {
        Some(win) => {
            let chrome = win.chrome();
            let full = win.is_fullscreen();
            let controls = window_controls(ui, win);
            let mac = cfg!(target_os = "macos");
            if let Some(op) = super::read_keys(ui, full, !cx.overlays.is_open(), mac) {
                cx.msg(crate::Msg::Window(op));
            }
            let pill = pill(ui, cx);
            bar(ui, chrome, controls, chip, pill, plain, panel)
        }
        None => {
            let chrome = Chrome {
                own_controls: true,
                left_inset: 0.0,
                bar_height: 52.0,
            };
            let controls = window_controls_for(ui, chrome, false).0;
            bar(ui, chrome, controls, chip, None, plain, panel)
        }
    }
}

/// The bar for a given chrome; without a window the buttons draw but do nothing.
pub fn view_for<'a>(ui: &mut Ui, chrome: Chrome, win: Option<&mut engine::WindowCtl>) -> El<'a> {
    let controls = match win {
        Some(w) => window_controls(ui, w),
        None => window_controls_for(ui, chrome, false).0,
    };
    bar(ui, chrome, controls, None, None, false, None)
}

fn mini_button<'a>(ui: &mut Ui, cx: &mut AppCx<'a, '_>) -> El<'a> {
    let bid = id("title.mini");
    if ui.clicked(bid) {
        cx.msg(crate::Msg::Shell(crate::ShellMsg::Mini(true)));
    }
    icon_button(ui, bid, "mini", 30.0, 16.0, "Mini player")
}

/// "Update" and its kin, by the window buttons; pressing it runs the update.
fn pill<'a>(ui: &mut Ui, cx: &mut AppCx<'a, '_>) -> Option<El<'a>> {
    let label = crate::desktop::pill_label(cx.state)?;
    let pill_id = id("title.update");
    if ui.clicked(pill_id)
        && let Some(d) = cx.desktop()
        && let Some(crate::Effect::Quit) = crate::desktop::press_update(cx.state, d.updates())
    {
        cx.quit();
    }
    let accent = ui.theme().accent;
    Some(
        row()
            .id(pill_id)
            .h(26.0)
            .no_shrink()
            .align_center()
            .pad(0.0, 12.0, 0.0, 12.0)
            .radius(13.0)
            .bg(accent)
            .role(engine::Role::Button)
            .label(label.clone())
            .child(text(label, TextStyle::manrope(12.0, 700).color(ui.theme().on_accent))),
    )
}

fn bar<'a>(
    ui: &mut Ui,
    chrome: Chrome,
    controls: El<'a>,
    chip: Option<El<'a>>,
    pill: Option<El<'a>>,
    plain: bool,
    panel: Option<El<'a>>,
) -> El<'a> {
    let ink = ui.theme().ink;
    let left = if chrome.left_inset > 0.0 {
        chrome.left_inset
    } else {
        22.0
    };
    let strip = div().absolute().inset(0.0).backdrop(
        // the shade rides on the glass as its tint so the mask fades it too; a plain fill would end in a hard line
        Backdrop::blur(engine::Rect::default(), 10.0)
            .saturation(1.3)
            .tint(Color::rgba(8.0 / 255.0, 9.0 / 255.0, 11.0 / 255.0, 0.18))
            .mask(Mask::linear((0.0, STRIP_H * 0.62), (0.0, STRIP_H), 1.0, 0.0)),
    );
    let bar = row()
        .w_pct(1.0)
        .h(chrome.bar_height)
        .align_center()
        .pad(0.0, 16.0, 0.0, left)
        .drag_window()
        .child_if(!plain, || {
            text(
                "Spotifry",
                TextStyle::manrope(15.0, 800).tracking(-0.02).color(ink.mul_alpha(0.9)),
            )
            .passive(id("title.brand"))
        })
        .child(div().grow(1.0))
        .children(chip.map(|c| c.margin(0.0, 12.0, 0.0, 0.0)))
        .children(pill.map(|p| p.margin(0.0, 12.0, 0.0, 0.0)))
        // the line keeps the app's buttons apart from the window's
        .children(panel.map(|p| {
            row().align_center().child(p).child_if(chrome.own_controls, || {
                div()
                    .w(1.0)
                    .h(16.0)
                    .margin(0.0, 10.0, 0.0, 10.0)
                    .bg(ink.mul_alpha(0.14))
            })
        }))
        .child(controls);
    div()
        .absolute()
        .top(0.0)
        .left(0.0)
        .right(0.0)
        .h(if plain { chrome.bar_height } else { STRIP_H })
        .z(5)
        .child_if(!plain, || strip)
        .child(bar)
}
