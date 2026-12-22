//! The mini player wearing a Winamp skin: sprites painted from the skin's sheets, with our own boxes to press.

use super::mini::{MiniLook, size, skin_zoom};
use super::skin::{self, Hit, Part, Sheet, Skin, SkinError, View, area};
use super::skin_panels::{self, Panel};
use crate::{AppCx, Msg, NavMsg, Route, ShellMsg, WindowOp};
use engine::{Color, Cursor, El, Id, Rect, Role, Ui, div, id, paint, sub};
use std::collections::HashMap;
use std::time::{Duration, Instant};

const HITS: [(Hit, &str); 16] = [
    (Hit::Menu, "Choose another skin"),
    (Hit::Minimize, "Minimise"),
    (Hit::Shade, "Back to our mini player"),
    (Hit::Close, "Close"),
    (Hit::Prev, "Previous song"),
    (Hit::Play, "Play"),
    (Hit::Pause, "Pause"),
    (Hit::Stop, "Stop"),
    (Hit::Next, "Next song"),
    (Hit::Eject, "Open the full app"),
    (Hit::Seek, "Song position"),
    (Hit::Volume, "Volume"),
    (Hit::Shuffle, "Shuffle"),
    (Hit::Repeat, "Repeat"),
    (Hit::Eq, "Equalizer"),
    (Hit::Pl, "Queue"),
];
const SCROLL_STEP: Duration = Duration::from_millis(220);

pub fn why(e: SkinError) -> &'static str {
    match e {
        SkinError::NotASkin => "That file isn't a Winamp skin.",
        SkinError::TooBig => "That skin is too big to open.",
        SkinError::NotKept => "That skin couldn't be saved.",
    }
}

#[derive(Default)]
struct Scroll {
    title: String,
    by: usize,
    moved: Option<Instant>,
}

fn scroll(ui: &mut Ui, title: &str, playing: bool) -> usize {
    let long = title.chars().count() > skin::TITLE_CELLS;
    let s = ui.memory::<Scroll>(id("mini.skin.scroll"));
    if !long || s.title != title {
        *s = Scroll {
            title: title.to_string(),
            ..Default::default()
        };
    }
    if !long {
        return 0;
    }
    let now = Instant::now();
    if playing && s.moved.is_none_or(|t| now - t >= SCROLL_STEP) {
        s.by += usize::from(s.moved.is_some());
        s.moved = Some(now);
    }
    let by = s.by;
    if playing {
        ui.wake_in(SCROLL_STEP);
    }
    by
}

/// The sheets on the gpu, each scaled up by a whole number with no smoothing.
pub(crate) fn textures(ui: &mut Ui, skin: &Skin, zoom: u32) -> HashMap<Sheet, (engine::Img, (u32, u32))> {
    let mut out = HashMap::new();
    for (&sheet, pixels) in &skin.sheets {
        let key = format!("skin:{}:{sheet:?}:{zoom}", skin.stamp);
        let (w, h) = pixels.dimensions();
        let source = pixels.clone();
        let found = ui.images.put_with(&key, w * zoom, h * zoom, move || {
            image::imageops::resize(&*source, w * zoom, h * zoom, image::imageops::FilterType::Nearest).into_raw()
        });
        if let Some(img) = found {
            out.insert(sheet, (img, (w, h)));
        }
    }
    out
}

type Textures = HashMap<Sheet, (engine::Img, (u32, u32))>;

/// Paints sheet rectangles, `px` screen points to one skin pixel, into a box of `w` by `h`.
pub(crate) fn painter<'a>(parts: Vec<Part>, textures: Textures, px: f32, w: f32, h: f32) -> El<'a> {
    paint(move |p, r| {
        for part in &parts {
            let Some(&(img, (sw, sh))) = textures.get(&part.sheet) else {
                continue;
            };
            let [x, y, w, h] = part.src;
            // a sheet shorter than the format says is cut off, not stretched
            let (w, h) = (w.min(sw.saturating_sub(x)), h.min(sh.saturating_sub(y)));
            if w == 0 || h == 0 {
                continue;
            }
            let to = Rect {
                x: r.x + part.at.0 as f32 * px,
                y: r.y + part.at.1 as f32 * px,
                w: w as f32 * px,
                h: h as f32 * px,
            };
            let (sw, sh) = (sw as f32, sh as f32);
            let uv = [x as f32 / sw, y as f32 / sh, (x + w) as f32 / sw, (y + h) as f32 / sh];
            p.scene.image(img.id, to, uv, [0.0; 4], 1.0);
        }
    })
    .absolute()
    .left(0.0)
    .top(0.0)
    .size(w, h)
}

/// An invisible thing to press at `x, y, w, h` in skin pixels.
pub fn hit_box<'a>(bid: Id, at: [u32; 4], px: f32, label: &'static str) -> El<'a> {
    let [x, y, w, h] = at.map(|v| v as f32 * px);
    div()
        .id(bid)
        .absolute()
        .left(x)
        .top(y)
        .size(w, h)
        .role(Role::Button)
        .label(label)
        .cursor(Cursor::Pointer)
}

/// The full app's page of skins.
pub(crate) fn open_skins(cx: &mut AppCx) {
    cx.msg(Msg::Shell(ShellMsg::Mini(false)));
    cx.msg(Msg::Nav(NavMsg::Go(Route::Skins)));
}

pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx<'a, '_>, skin: &Skin) -> El<'a> {
    let state = cx.state;
    let scale = cx.win.as_ref().map_or(1.0, |w| w.scale());
    // from the window as it is: after a move to a screen of another scale the skin must still fit
    let (w, h) = cx
        .win
        .as_ref()
        .map_or_else(|| size(state.ui.look(), scale), |win| win.size());
    let (eq_open, pl_open) = match state.ui.look() {
        MiniLook::Skin { eq, pl } => (eq, pl),
        _ => (false, false),
    };
    let px = (w / skin::SIZE.0 as f32).min(h / skin::height(eq_open, pl_open) as f32);
    let zoom = ((px * scale).round().max(1.0) as u32).min(skin_zoom(4.0));
    let wheel = ui.wheel_y();
    if wheel != 0.0 && !(pl_open && skin_panels::over_playlist(ui)) {
        cx.msg(Msg::Shell(ShellMsg::VolumeStep(-wheel * 5.0 / 48.0)));
    }

    let player = state.shown_song().map(|(song, player)| (song.clone(), player));
    let radio = player.as_ref().is_some_and(|(s, _)| audio::is_radio_id(&s.id.0));
    let playing = player
        .as_ref()
        .is_some_and(|(_, p)| p.playing || state.detail.wants_play);
    let duration = player
        .as_ref()
        .map_or(0, |(_, p)| if radio { 0 } else { p.duration_ms });
    let position = if state.player.current().is_some() {
        state.position_ms
    } else {
        0
    };
    let eq = if eq_open {
        skin_panels::equalizer(ui, cx, skin::SIZE.1, px)
    } else {
        Panel::default()
    };
    let pl = if pl_open {
        skin_panels::playlist(ui, cx, skin, skin::height(eq_open, false), px)
    } else {
        Panel::default()
    };
    let title = match (skin_panels::preset_note(ui), &player) {
        (Some(preset), _) => preset,
        (None, Some((s, _))) => format!("{} - {}", s.artist, s.title),
        (None, None) => "Nothing playing".to_string(),
    };

    let root_id = id("mini");
    let mut root = div()
        .passive(root_id)
        .cursor(Cursor::Default)
        .size(w, h)
        .clip()
        .bg(Color::BLACK)
        .drag_window();

    let mut boxes = Vec::new();
    let mut pressed = None;
    let mut clicked = None;
    let mut seek = None;
    let mut level = state.ui.volume.level;
    for (i, (hit, label)) in HITS.into_iter().enumerate() {
        let bid = sub(id("mini.skin"), i as u64);
        if ui.held(bid) {
            pressed = Some(hit);
        }
        if ui.clicked(bid) {
            clicked = Some(hit);
        }
        // how far along the bar the pointer holds the thumb, by the thumb's centre
        let along = |ui: &Ui, half: f32, travel: f32| {
            let (r, (x, _)) = (ui.rect(bid)?, ui.pointer()?);
            Some(((x - r.x - half * px) / (travel * px)).clamp(0.0, 1.0))
        };
        if hit == Hit::Seek {
            let (held, tapped) = (ui.held(bid), ui.clicked(bid));
            let at = along(ui, 14.5, 219.0);
            let last = ui.memory::<Option<f32>>(sub(bid, 1));
            if held {
                *last = at.or(*last);
                seek = *last;
            } else if let Some(at) = last.take().or(at.filter(|_| tapped))
                && duration > 0
            {
                cx.send(audio::Command::Seek((at as f64 * duration as f64) as u64));
            }
        }
        if hit == Hit::Volume
            && (ui.held(bid) || ui.clicked(bid))
            && let Some(at) = along(ui, 7.0, 51.0)
        {
            level = at * 100.0;
            if level != state.ui.volume.level {
                cx.msg(Msg::Shell(ShellMsg::SetVolume(level)));
            }
        }
        boxes.push(hit_box(bid, area(hit), px, label));
    }

    if let Some(hit) = clicked {
        match hit {
            Hit::Menu => open_skins(cx),
            Hit::Minimize => cx.msg(Msg::Window(WindowOp::Minimize)),
            Hit::Shade => cx.msg(Msg::Shell(ShellMsg::MiniShape)),
            Hit::Close => cx.msg(Msg::Window(WindowOp::Close)),
            Hit::Play if !playing => {
                if let Some(c) = state.play_shown_cmd() {
                    cx.send(c)
                }
            }
            Hit::Pause => cx.send(audio::Command::Pause),
            Hit::Stop => {
                cx.send(audio::Command::Pause);
                cx.send(audio::Command::Seek(0));
            }
            Hit::Prev if !radio => cx.send(audio::Command::Previous),
            Hit::Next if !radio => cx.send(audio::Command::Next),
            Hit::Shuffle if !radio => cx.send(audio::Command::CycleShuffle),
            Hit::Repeat if !radio => cx.send(audio::Command::CycleRepeat),
            Hit::Eject => cx.msg(Msg::Shell(ShellMsg::Mini(false))),
            Hit::Eq if skin.sheets.contains_key(&Sheet::Eqmain) => cx.msg(Msg::Shell(ShellMsg::MiniEq)),
            Hit::Pl if skin.sheets.contains_key(&Sheet::Pledit) => {
                skin_panels::forget_scroll(ui);
                cx.msg(Msg::Shell(ShellMsg::MiniPl));
            }
            Hit::Eq => {
                cx.msg(Msg::Shell(ShellMsg::Mini(false)));
                cx.msg(Msg::Nav(NavMsg::Go(Route::Equalizer)));
            }
            Hit::Pl => {
                cx.msg(Msg::Shell(ShellMsg::Mini(false)));
                cx.msg(Msg::Shell(ShellMsg::OpenQueue));
                if !(state.ui.panel_wide && state.ui.panel_pref) {
                    cx.msg(Msg::Shell(ShellMsg::TogglePanel));
                }
            }
            _ => {}
        }
    }

    let shown_position = seek.map_or(position, |at| (at as f64 * duration as f64) as u64);
    let mut parts: Vec<Part> = skin::parts(&View {
        title: &title,
        position_ms: shown_position,
        duration_ms: duration,
        volume: level,
        playing,
        shuffle: state.player.shuffle,
        repeat: state.player.repeat != model::RepeatMode::Off,
        stereo: true,
        eq_open,
        pl_open,
        pressed,
        scroll: scroll(ui, &title, playing),
    });
    parts.extend(eq.parts);
    parts.extend(pl.parts);
    let textures = textures(ui, skin, zoom);
    root = root.child(painter(parts, textures, px, w, h));
    for b in boxes.into_iter().chain(eq.boxes).chain(pl.boxes) {
        root = root.child(b);
    }
    crate::keys::handle(ui, cx);
    root
}
