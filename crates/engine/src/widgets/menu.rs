// menus and dialogs: the panel, its rows, and the box a question is asked in

use super::{Tone, button_el, hover};
use crate::gfx::{Backdrop, Color, Rect, Shadow};
use crate::text::TextStyle;
use crate::theme::Theme;
use crate::ui::{Anchor, El, Id, Key, Overlay, Role, Ui, col, div, icon, paint, row, text};
use std::borrow::Cow;

// the panel of a menu or popover `width` wide; Up and Down move the highlight over its menu items and Enter picks one
pub fn menu_panel<'a>(ui: &mut Ui, id: Id, width: f32, items: Vec<El<'a>>) -> El<'a> {
    let ids: Vec<Id> = items
        .iter()
        .filter(|e| e.role_label().0 == Some(Role::MenuItem))
        .filter_map(El::box_id)
        .collect();
    let step = if ui.key_pressed(Key::Down) {
        1
    } else if ui.key_pressed(Key::Up) {
        -1
    } else {
        0
    };
    if step != 0 && !ids.is_empty() {
        let n = ids.len() as isize;
        let at = ids.iter().position(|i| ui.is_focused(*i));
        let to = match at {
            Some(i) => (i as isize + step).rem_euclid(n),
            None if step > 0 => 0,
            None => n - 1,
        };
        ui.focus(ids[to as usize]);
    }
    col()
        .id(id)
        .w(width)
        .no_shrink()
        .p(6.0)
        .radius(12.0)
        .bg(Color::rgba(24.0 / 255.0, 25.0 / 255.0, 29.0 / 255.0, 0.97))
        .backdrop(Backdrop::blur(Rect::default(), 18.0))
        .border(1.0, ui.theme().ink(0.1))
        .shadow(Shadow::css(0.0, 22.0, 56.0, Color::rgba(0.0, 0.0, 0.0, 0.6)))
        .role(Role::Menu)
        .children(items)
}

// an icon, a label and maybe a value at the right; the one the keys are on is lit like the one under the pointer
pub fn menu_item<'a>(
    ui: &mut Ui,
    id: Id,
    icon_name: Option<&'static str>,
    label: &'a str,
    trailing: Option<&'a str>,
    tone: Tone,
) -> El<'a> {
    let th = *ui.theme();
    let t = hover(ui, id);
    let lit = if ui.is_focused(id) && ui.keyboard_mode() {
        1.0
    } else {
        t
    };
    let ink = match tone {
        Tone::Accent => th.accent,
        Tone::Danger => th.danger,
        Tone::Plain | Tone::Ink => th.ink,
    };
    row()
        .id(id)
        .gap(12.0)
        .pad(9.0, 12.0, 9.0, 12.0)
        .radius(8.0)
        .bg(th.ink(0.07 * lit))
        .ring_inside()
        .role(Role::MenuItem)
        .label(label)
        .child_opt(icon_name.map(|n| icon(n, 17.0, th.ink(0.6))))
        .child(text(label, TextStyle::albert(14.0, 400).color(ink).lines(1)))
        .child_opt(trailing.map(|v| {
            text(v, TextStyle::albert(13.0, 400).color(th.ink(0.45)).tabular().lines(1))
                .ml_auto()
                .no_shrink()
        }))
}

// the way back out of a submenu
pub fn menu_back<'a>(ui: &mut Ui, id: Id, label: &'a str) -> El<'a> {
    let th = *ui.theme();
    let t = hover(ui, id);
    let colour = th.ink(0.7).lerp(th.ink, t);
    row()
        .id(id)
        .gap(6.0)
        .pad(8.0, 10.0, 8.0, 8.0)
        .role(Role::Button)
        .label(label)
        .child(icon("back", 16.0, colour))
        .child(text(label, TextStyle::albert(14.0, 600).color(colour).lines(1)))
}

// a few lines of explanation under the rows; the ink is the theme's fixed one, as this takes no Ui
pub fn menu_note<'a>(words: &'a str) -> El<'a> {
    let style = TextStyle::albert(12.5, 400)
        .color(Theme::default().ink(0.5))
        .line_height(1.45);
    div().pad(2.0, 12.0, 8.0, 12.0).child(text(words, style))
}

pub fn menu_divider<'a>() -> El<'a> {
    paint(|p, r| p.scene.fill(r, 0.0, p.theme.ink(0.08)))
        .h(1.0)
        .no_shrink()
        .margin(5.0, 8.0, 5.0, 8.0)
}

pub struct DialogButton<'a> {
    pub id: Id,
    pub label: &'a str,
    pub tone: Tone,
    // Enter presses it
    pub primary: bool,
    // Esc and a press on the veil press it
    pub cancel: bool,
}

// a question box over a veil, to hand to Ui::overlay; Enter and Esc show up as clicks on the buttons, so read
// Ui::clicked for them after this call
pub fn dialog(
    ui: &mut Ui,
    id: Id,
    title: &str,
    lead: Option<&str>,
    width: f32,
    body: El<'static>,
    buttons: Vec<DialogButton<'_>>,
) -> Overlay {
    let th = *ui.theme();
    if ui.key_pressed(Key::Enter) {
        // a focused button already took this Enter; do not overwrite it with the primary one
        if let Some(b) = buttons
            .iter()
            .find(|b| b.primary)
            .filter(|_| !buttons.iter().any(|b| ui.clicked(b.id)))
        {
            ui.click(b.id);
        }
    }
    if ui.dismissed(id)
        && let Some(b) = buttons.iter().find(|b| b.cancel)
    {
        ui.click(b.id);
    }
    let lead = lead.map(|l| {
        text(
            l.to_string(),
            TextStyle::albert(14.0, 400).color(th.ink(0.6)).line_height(1.5),
        )
        .margin(8.0, 0.0, 0.0, 0.0)
    });
    let actions = buttons.iter().fold(
        row().justify_end().gap(8.0).margin(26.0, 0.0, 0.0, 0.0),
        |actions, b| actions.child(button_el(ui, b.id, Cow::Owned(b.label.to_string()), None, b.tone)),
    );
    let el = col()
        .w(width)
        .no_shrink()
        .pad(26.0, 28.0, 20.0, 28.0)
        .radius(16.0)
        .bg(Color::rgba(22.0 / 255.0, 23.0 / 255.0, 27.0 / 255.0, 0.98))
        .border(1.0, th.ink(0.1))
        .shadow(Shadow::css(0.0, 30.0, 80.0, Color::rgba(0.0, 0.0, 0.0, 0.6)))
        .role(Role::Dialog)
        .label(title.to_string())
        .child(text(
            title.to_string(),
            TextStyle::manrope(22.0, 700).tracking(-0.02).color(th.ink),
        ))
        .child_opt(lead)
        .child(body)
        .child(actions);
    Overlay {
        id,
        anchor: Anchor::Center,
        modal: true,
        veil: true,
        el,
    }
}
