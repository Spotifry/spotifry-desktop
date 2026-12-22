//! The mini player (mockup `design/mini-player/quiet.html`): the whole window as the cover and two lines,
//! with the controls only under the pointer.

use super::corner::CornerMsg;
use super::{skin, skin_view};
use crate::pages::song_cover;
use crate::{AppCx, Msg, ShellMsg, WindowOp};
use engine::{Color, Cursor, El, Motion, Role, TextStyle, Ui, col, div, icon, id, row, sub, text};

const TALL: (f32, f32) = (272.0, 366.0);
const WIDE: (f32, f32) = (460.0, 128.0);
const RADIUS: f32 = 22.0;
/// Percent of volume for one wheel notch of 48 px.
const PER_PIXEL: f32 = 5.0 / 48.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MiniLook {
    Tall,
    Wide,
    /// The skin's main window, and which of its other two are open under it.
    Skin {
        eq: bool,
        pl: bool,
    },
}

/// Screen pixels for one skin pixel: whole, so the skin stays sharp, and about double size.
pub fn skin_zoom(scale: f32) -> u32 {
    // rounded down, or all three windows are taller than a 1080 screen at 125%
    (2.0 * scale).floor().max(1.0) as u32
}

/// `size`, with the skin made smaller when its three windows would be taller than the screen.
pub fn fitted(look: MiniLook, scale: f32, screen_px: Option<u32>) -> (f32, f32) {
    let (w, h) = size(look, scale);
    let (MiniLook::Skin { .. }, Some(screen)) = (look, screen_px) else {
        return (w, h);
    };
    // judged with all three open, so the skin does not change size as they open
    let zoom = skin_zoom(scale);
    let fits = zoom.min((screen / skin::height(true, true)).max(1));
    let by = fits as f32 / zoom as f32;
    (w * by, h * by)
}

pub fn size(look: MiniLook, scale: f32) -> (f32, f32) {
    match look {
        MiniLook::Tall => TALL,
        MiniLook::Wide => WIDE,
        MiniLook::Skin { eq, pl } => {
            let px = skin_zoom(scale) as f32;
            let (w, h) = (skin::SIZE.0, skin::height(eq, pl));
            (w as f32 * px / scale, h as f32 * px / scale)
        }
    }
}

fn button<'a>(ui: &mut Ui, part: u64, glyph: &'static str, d: f32, px: f32, label: &'static str) -> (bool, El<'a>) {
    let bid = sub(id("mini.button"), part);
    let lit = if ui.hovered(bid) { 0.14 } else { 0.0 };
    let el = row()
        .id(bid)
        .size(d, d)
        .no_shrink()
        .align_center()
        .justify_center()
        .circle()
        .bg(Color::WHITE.with_alpha(lit))
        .role(Role::Button)
        .label(label)
        .child(icon(glyph, px, Color::WHITE));
    (ui.clicked(bid), el)
}

pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx<'a, '_>) -> El<'a> {
    let state = cx.state;
    if matches!(state.ui.look(), MiniLook::Skin { .. })
        && let Some(skin) = &state.ui.skin
    {
        return skin_view::view(ui, cx, skin);
    }
    let wide = state.ui.mini_wide;
    let (w, h) = size(state.ui.look(), 1.0);
    let round = if cx.win.as_ref().is_some_and(|win| win.see_through()) {
        RADIUS
    } else {
        0.0
    };
    let wheel = ui.wheel_y();
    if wheel != 0.0 {
        cx.msg(Msg::Shell(ShellMsg::VolumeStep(-wheel * PER_PIXEL)));
    }
    let root_id = id("mini");
    let over = ui.flag(sub(root_id, 1), ui.hovered(root_id), Motion::small(cx.reduce_motion()));
    // never quite 0: a transparent box can't be reached by keyboard
    let shown = over.max(0.002);

    let mut root = div()
        .passive(root_id)
        .cursor(Cursor::Default)
        .size(w, h)
        .radius(round)
        .clip()
        // a layer, so the blurred wash is rounded with it
        .group_opacity(0.999)
        .bg(Color::hex(0x0B0B0D))
        .drag_window();

    let song = state.shown_song();
    let art = if wide { 100.0 } else { 240.0 };
    let (text_x, text_y, text_w) = if wide {
        (132.0, 36.0, w - 152.0)
    } else {
        (18.0, 276.0, w - 36.0)
    };
    if let Some((song, player)) = &song {
        let radio = audio::is_radio_id(&song.id.0);
        let playing = player.playing || state.detail.wants_play;
        let side = w.max(h) + 120.0;
        let wash = song_cover(ui, song, side, 0.0)
            .blur(44.0)
            .saturation(1.5)
            .absolute()
            .left((w - side) / 2.0)
            .top((h - side) / 2.0);
        let inset = if wide { 14.0 } else { 16.0 };
        // paused, the cover steps back a little
        let back = ui.flag(sub(root_id, 2), !playing, Motion::enter(cx.reduce_motion()));
        let cover = song_cover(ui, song, art, 10.0)
            .absolute()
            .left(inset)
            .top(inset)
            .scale(1.0 - 0.05 * back)
            .opacity(1.0 - 0.25 * back);
        let meta = col()
            .absolute()
            .left(text_x)
            .top(text_y)
            .w(text_w)
            .group_opacity(if wide { 1.0 - over } else { 1.0 })
            .child(text(
                song.title.clone(),
                TextStyle::manrope(17.0, 700).tracking(-0.02).lines(1),
            ))
            .child(
                text(
                    song.artist.clone(),
                    TextStyle::albert(14.0, 500)
                        .color(Color::WHITE.with_alpha(0.62))
                        .lines(1),
                )
                .margin(2.0, 0.0, 0.0, 0.0),
            );
        root = root
            .child(wash)
            .child(div().absolute().inset(0.0).bg(Color::BLACK.with_alpha(0.5)))
            .child(cover)
            .child(meta);

        let (prev_hit, prev) = button(ui, 1, "prev", 40.0, 22.0, "Previous song");
        let (glyph, label) = if playing { ("pause", "Pause") } else { ("play", "Play") };
        let (play_hit, play) = button(ui, 2, glyph, 52.0, 32.0, label);
        let (next_hit, next) = button(ui, 3, "next", 40.0, 22.0, "Next song");
        for (hit, m) in [
            (prev_hit, CornerMsg::Prev),
            (play_hit, CornerMsg::Toggle),
            (next_hit, CornerMsg::Next),
        ] {
            if hit {
                cx.msg(Msg::Corner(m));
            }
        }
        let mut controls = row().absolute().align_center().justify_center().group_opacity(shown);
        controls = if wide {
            controls.left(text_x).top(26.0).w(text_w).h(58.0).gap(14.0)
        } else {
            controls
                .left(inset)
                .top(inset)
                .size(art, art)
                .gap(22.0)
                .radius(10.0)
                .bg(Color::BLACK.with_alpha(0.42))
                // shrinks with a paused cover, or its corners show around it
                .scale(1.0 - 0.05 * back)
        };
        if radio {
            controls = controls.child(play);
        } else {
            controls = controls.child(prev).child(play).child(next);
        }
        root = root.child(controls);

        if !radio {
            let line = id("mini.seek");
            if ui.clicked(line)
                && let (Some(r), Some((x, _))) = (ui.rect(line), ui.pointer())
            {
                let at = ((x - r.x) / r.w).clamp(0.0, 1.0);
                cx.send(audio::Command::Seek((at as f64 * player.duration_ms as f64) as u64));
            }
            let pos = if state.player.current().is_some() {
                state.position_ms
            } else {
                0
            };
            let thick = if ui.hovered(line) { 4.0 } else { 2.0 };
            let done = super::corner::ring_fraction(pos, player.duration_ms);
            let bar = |len: f32, color: Color| {
                div()
                    .absolute()
                    .left(0.0)
                    .top(7.0 - thick / 2.0)
                    .size(len, thick)
                    .radius(thick / 2.0)
                    .bg(color)
            };
            root = root.child(
                div()
                    .id(line)
                    .absolute()
                    .left(text_x)
                    .top(h - if wide { 30.0 } else { 28.0 })
                    .size(text_w, 14.0)
                    .role(Role::Button)
                    .label("Song position")
                    .cursor(Cursor::Pointer)
                    .child(bar(text_w, Color::WHITE.with_alpha(0.18)))
                    .child(bar(text_w * done, Color::WHITE)),
            );
        }
    } else {
        root = root.child(
            text("Nothing playing", TextStyle::manrope(15.0, 700))
                .absolute()
                .left(text_x)
                .top(text_y),
        );
    }

    let next = match (wide, state.ui.skin.is_some()) {
        (false, _) => "Wide player",
        (true, true) => "Winamp skin",
        (true, false) => "Tall player",
    };
    let (shape_hit, shape) = button(ui, 4, "rows", 24.0, 13.0, next);
    let (skin_hit, load) = button(ui, 7, "folder", 24.0, 13.0, "Winamp skins");
    if skin_hit {
        skin_view::open_skins(cx);
    }
    let (full_hit, full) = button(ui, 5, "expand", 24.0, 13.0, "Open the full app");
    let (close_hit, close) = button(ui, 6, "close", 24.0, 13.0, "Close");
    if shape_hit {
        cx.msg(Msg::Shell(ShellMsg::MiniShape));
    }
    if full_hit {
        cx.msg(Msg::Shell(ShellMsg::Mini(false)));
    }
    if close_hit {
        cx.msg(Msg::Window(WindowOp::Close));
    }
    crate::keys::handle(ui, cx);
    // on top, or the wash covers it
    root = root.child(
        div()
            .absolute()
            .inset(0.0)
            .radius(round)
            .border(1.0, Color::WHITE.with_alpha(0.1)),
    );
    root.child(
        row()
            .absolute()
            .right(if wide { 8.0 } else { 22.0 })
            .top(if wide { 6.0 } else { 22.0 })
            .gap(2.0)
            .group_opacity(shown)
            .child(load)
            .child(shape)
            .child(full)
            .child(close),
    )
}
