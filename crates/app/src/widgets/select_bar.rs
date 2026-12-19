//! The line above the songs (Select songs / Select all) and the bar that saves what is ticked (mockup `.lh2`, `.selbar`).

use crate::{AppCx, Effect, Msg, PicksMsg, select_line_text};
use engine::widgets::{kbd, tick};
use engine::{Color, Cursor, El, Id, Role, Shadow, Side, TextStyle, Ui, col, div, icon, id, row, spacer, text};
use model::Song;

/// The line above the songs: `lead` and "Select songs" on the right, or while picking Select all / none and the key hints.
pub mod select_line {
    use super::*;

    pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx, songs: &[Song], lead: &'a str) -> El<'a> {
        let th = *ui.theme();
        let picks = &cx.state.ui.picks;
        let shell = row().w_full().align_center().gap(16.0).pad(0.0, 0.0, 10.0, 0.0);
        let inner = if picks.active {
            let n = picks.ids.iter().filter(|&&i| i < songs.len()).count();
            let every = !songs.is_empty() && n == songs.len();
            let all = id("select.all");
            if ui.clicked(all) {
                cx.msg(Msg::Picks(if every {
                    PicksMsg::None
                } else {
                    PicksMsg::All(songs.len())
                }));
            }
            let state = if every {
                Some(true)
            } else if n > 0 {
                None
            } else {
                Some(false)
            };
            let hint = TextStyle::albert(13.0, 400).color(th.ink(0.45));
            let toggle = row()
                .id(all)
                .gap(10.0)
                .align_center()
                .cursor(Cursor::Pointer)
                .role(Role::Button)
                .child(tick(ui, state))
                .child(text(
                    if every { "Select none" } else { "Select all" },
                    TextStyle::albert(13.0, 600).color(th.ink),
                ));
            shell
                .child(toggle)
                .child(spacer())
                .child(kbd(ui, "Shift", true))
                .child(text("-click picks a range ·", hint.clone()))
                .child(kbd(ui, "Esc", true))
                .child(text("stops picking", hint))
        } else {
            let go = id("select.start");
            if ui.clicked(go) {
                cx.msg(Msg::Picks(PicksMsg::Start));
            }
            let lit = ui.hovered(go);
            let tip = if ui.mac() {
                "Or ⌘-click a song to pick it. Shift-click picks every song in between."
            } else {
                "Or Ctrl-click a song to pick it. Shift-click picks every song in between."
            };
            shell
                .child(text(lead, TextStyle::albert(13.0, 400).color(th.ink(0.45))))
                .child(spacer())
                .child(
                    text(
                        "Select songs",
                        TextStyle::albert(13.0, 600).color(if lit { th.ink } else { th.ink(0.65) }),
                    )
                    .id(go)
                    .cursor(Cursor::Pointer)
                    .role(Role::Button)
                    .tooltip(tip, None, Side::Bottom),
                )
        };
        col()
            .w_full()
            .child(inner)
            .child(div().w_full().h(1.0).bg(th.ink(0.08)))
    }
}

fn button<'a>(ui: &mut Ui, bid: Id, label: &'a str, accent: bool, on: bool) -> El<'a> {
    let th = *ui.theme();
    let (bg, fg) = if accent {
        (th.accent, th.on_accent)
    } else {
        (th.ink(0.08), th.ink)
    };
    let el = row()
        .id(bid)
        .pad(9.0, 16.0, 9.0, 16.0)
        .radius(12.0)
        .bg(bg)
        .no_shrink()
        .role(Role::Button)
        .label(label)
        .child(text(label, TextStyle::albert(14.0, 600).color(fg).lines(1)));
    if on {
        el.cursor(Cursor::Pointer)
    } else {
        el.disabled(true).opacity(0.4)
    }
}

/// The bar at the bottom centre while picking. The page's corner player stays hidden while it shows.
pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx, songs: &[Song]) -> El<'a> {
    let th = *ui.theme();
    let picks = &cx.state.ui.picks;
    if !picks.active {
        return div();
    }
    let picked: Vec<Song> = picks.ids.iter().filter_map(|&i| songs.get(i).cloned()).collect();
    let n = picked.len();
    let saved = picked
        .iter()
        .filter(|s| cx.state.data.saved_ids.contains(&s.id))
        .count();
    let all_saved = n > 0 && saved == n;
    let (leave, copy, save) = (id("select.leave"), id("select.copy"), id("select.save"));
    if ui.clicked(leave) {
        cx.msg(Msg::Picks(PicksMsg::Leave));
    }
    let go = |cx: &mut AppCx, export: bool| {
        cx.msg(Msg::Run(Box::new(Effect::SaveMany {
            songs: picked.clone(),
            export,
            then: Some(Box::new(Msg::Picks(PicksMsg::Leave))),
        })));
    };
    if ui.clicked(copy) && n > 0 {
        go(cx, true);
    }
    if ui.clicked(save) && saved < n {
        go(cx, false);
    }
    let close = row()
        .id(leave)
        .size(34.0, 34.0)
        .no_shrink()
        .justify_center()
        .circle()
        .bg(th.ink(if ui.hovered(leave) { 0.08 } else { 0.0 }))
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label("Stop picking")
        .tooltip("Stop picking", Some("Esc"), Side::Top)
        .child(icon("close", 18.0, th.ink(0.6)));
    let words = col()
        .child(text(
            format!("{n} selected"),
            TextStyle::albert(16.0, 700).color(th.ink).lines(1),
        ))
        .child(text(
            select_line_text(n, saved),
            TextStyle::albert(13.0, 400).color(th.ink(0.55)).lines(1),
        ));
    let bar = row()
        .align_center()
        .gap(18.0)
        .pad(10.0, 12.0, 10.0, 10.0)
        .radius(18.0)
        .bg(Color::rgba(22.0 / 255.0, 23.0 / 255.0, 27.0 / 255.0, 0.86))
        .backdrop(engine::Backdrop::blur(engine::Rect::default(), 18.0))
        .border(1.0, th.ink(0.10))
        .shadow(Shadow::css(0.0, 20.0, 50.0, Color::rgba(0.0, 0.0, 0.0, 0.5)))
        .child(close)
        .child(words)
        .child(button(
            ui,
            copy,
            if all_saved {
                "Copy to Music folder"
            } else {
                "Save and copy to Music folder"
            },
            false,
            n > 0,
        ))
        .child(button(
            ui,
            save,
            if all_saved {
                "Already saved"
            } else {
                "Save on this computer"
            },
            true,
            saved < n,
        ));
    row()
        .absolute()
        .left(0.0)
        .right(0.0)
        .bottom(30.0)
        .z(7)
        .justify_center()
        .child(bar)
}
