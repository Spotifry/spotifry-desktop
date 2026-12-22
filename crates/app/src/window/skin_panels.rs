//! The skin's equalizer and playlist windows, stacked under the main one.

use super::skin::{self, Hit, Part, Skin, area};
use super::skin_view::hit_box;
use crate::pages::equalizer::{self, bands::level_from_slider};
use crate::{AppCx, Msg, ShellMsg};
use audio::eq::{EQ_MAX_MB, eq_presets};
use engine::{Color, Cursor, El, Id, Role, TextStyle, Ui, div, id, sub, text};
use std::time::{Duration, Instant};

const PRESET_NOTE: Duration = Duration::from_secs(2);

/// One open window's sprites and boxes, `top` skin pixels below the main window's corner.
#[derive(Default)]
pub struct Panel<'a> {
    pub parts: Vec<Part>,
    pub boxes: Vec<El<'a>>,
}

fn lowered(mut parts: Vec<Part>, top: u32) -> Vec<Part> {
    for p in &mut parts {
        p.at.1 += top;
    }
    parts
}

fn button<'a>(ui: &Ui, bid: Id, hit: Hit, label: &'static str, top: u32, px: f32) -> (bool, bool, El<'a>) {
    let [x, y, w, h] = area(hit);
    (
        ui.held(bid),
        ui.clicked(bid),
        hit_box(bid, [x, y + top, w, h], px, label),
    )
}

/// The preset just picked, for the main window's title.
pub fn preset_note(ui: &mut Ui) -> Option<String> {
    let note = ui.memory::<Option<(String, Instant)>>(id("mini.skin.preset"));
    let left = note.as_ref().and_then(|(_, at)| PRESET_NOTE.checked_sub(at.elapsed()));
    let name = left.and(note.as_ref().map(|(n, _)| n.clone()));
    if let Some(left) = left {
        ui.wake_in(left);
    }
    name
}

pub fn equalizer<'a>(ui: &mut Ui, cx: &mut AppCx, top: u32, px: f32) -> Panel<'a> {
    let sound = cx.sound().clone();
    let base = id("mini.skin.eq");
    let mut boxes = Vec::new();
    let mut pressed = None;

    let (held, clicked, el) = button(ui, sub(base, 100), Hit::EqClose, "Close equalizer", top, px);
    pressed = pressed.or(held.then_some(Hit::EqClose));
    boxes.push(el);
    if clicked {
        cx.msg(Msg::Shell(ShellMsg::MiniEq));
    }

    let (_, clicked, el) = button(ui, sub(base, 101), Hit::EqOn, "Equalizer on or off", top, px);
    boxes.push(el);
    if clicked {
        let mut s = sound.clone();
        s.eq_on = !s.eq_on;
        cx.set_sound(s, true);
    }

    let (held, clicked, el) = button(ui, sub(base, 102), Hit::EqPresets, "Next preset", top, px);
    pressed = pressed.or(held.then_some(Hit::EqPresets));
    boxes.push(el);
    if clicked {
        let all = eq_presets();
        let now = all.iter().position(|(n, _)| Some(*n) == sound.eq_preset.as_deref());
        let name = all[now.map_or(0, |i| (i + 1) % all.len())].0;
        equalizer::pick_preset(cx, name);
        *ui.memory::<Option<(String, Instant)>>(id("mini.skin.preset")) =
            Some((format!("Preset: {name}"), Instant::now()));
    }

    for band in 0..10 {
        let bid = sub(base, band as u64);
        let hit = Hit::EqBand(band as u8);
        let (held, tapped, el) = button(ui, bid, hit, "Equalizer band", top, px);
        boxes.push(el);
        if held {
            pressed = Some(hit);
        }
        let mut moved = None;
        if (held || tapped)
            && let (Some(r), Some((_, y))) = (ui.rect(bid), ui.pointer())
        {
            // by the thumb's centre, over the 52 pixels it travels
            let v = 1.0 - ((y - r.y - 5.5 * px) / (52.0 * px)).clamp(0.0, 1.0);
            let mb = level_from_slider((v * 2.0 - 1.0) * EQ_MAX_MB as f32 / 100.0);
            moved = (mb != cx.sound().eq_levels_mb[band]).then_some((band, mb));
        }
        let dragged = ui.memory::<bool>(sub(bid, 1));
        if held {
            *dragged = true;
            if let Some(change) = moved {
                equalizer::shape(cx, &[change]);
            }
        } else if std::mem::take(dragged) || tapped {
            match moved {
                Some(change) => equalizer::shape_and_done(cx, &[change]),
                None => equalizer::done(cx),
            }
        }
    }

    let now = cx.sound();
    Panel {
        parts: lowered(skin::eq_parts(&now.eq_levels_mb, now.eq_on, pressed), top),
        boxes,
    }
}

#[derive(Default)]
struct List {
    /// The first row shown; a fraction so that small wheel steps add up.
    top: f32,
    current: Option<(usize, model::SongId)>,
}

pub fn forget_scroll(ui: &mut Ui) {
    *ui.memory::<List>(id("mini.skin.list")) = List::default();
}

/// True while the pointer is over the playlist window, where the wheel scrolls and leaves the volume alone.
pub fn over_playlist(ui: &Ui) -> bool {
    ui.rect(id("mini.skin.playlist"))
        .zip(ui.pointer())
        .is_some_and(|(r, (x, y))| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h)
}

pub fn playlist<'a>(ui: &mut Ui, cx: &mut AppCx<'a, '_>, skin: &Skin, top: u32, px: f32) -> Panel<'a> {
    let state = cx.state;
    let base = id("mini.skin.list");
    let queue = &state.player.queue;
    let current = queue
        .get(state.player.index)
        .map(|s| (state.player.index, s.id.clone()));
    let playing = current.as_ref().map(|(i, _)| *i);
    let max = queue.len().saturating_sub(skin::PL_ROWS) as f32;
    let wheel = if over_playlist(ui) { ui.wheel_y() } else { 0.0 };
    let mut boxes = Vec::new();

    let (close_held, close, el) = button(ui, sub(base, u64::MAX), Hit::PlClose, "Close queue", top, px);
    boxes.push(el);
    if close {
        forget_scroll(ui);
        cx.msg(Msg::Shell(ShellMsg::MiniPl));
    }

    let bar = sub(base, u64::MAX - 1);
    let (held, tapped, handle) = button(ui, bar, Hit::PlScroll, "Scroll the queue", top, px);
    let dragged = ((held || tapped) && max > 0.0)
        .then(|| ui.rect(bar).zip(ui.pointer()))
        .flatten()
        .map(|(r, (_, y))| ((y - r.y - 9.0 * px) / ((r.h - 18.0 * px).max(1.0))).clamp(0.0, 1.0) * max);

    let list = ui.memory::<List>(base);
    if list.current != current {
        list.current = current;
        let first = list.top.floor() as usize;
        if let Some(c) = playing
            && !(first..first + skin::PL_ROWS).contains(&c)
        {
            list.top = c as f32;
        }
    }
    list.top = dragged.unwrap_or(list.top + wheel / 16.0).clamp(0.0, max);
    let (first, scrolled) = (list.top.floor() as usize, if max > 0.0 { list.top / max } else { 0.0 });

    let color = |[r, g, b]: [u8; 3]| Color::hex(u32::from_be_bytes([0, r, g, b]));
    let y0 = (top + 20) as f32 * px;
    boxes.push(
        div()
            .passive(id("mini.skin.playlist"))
            .absolute()
            .left(0.0)
            .top(top as f32 * px)
            .size(skin::SIZE.0 as f32 * px, skin::PL_H as f32 * px),
    );
    boxes.push(
        div()
            .passive(base)
            .absolute()
            .left(12.0 * px)
            .top(y0)
            .size(243.0 * px, (skin::PL_H - 58) as f32 * px)
            .bg(color(skin.colors.bg)),
    );
    for (row, (i, song)) in queue.iter().enumerate().skip(first).take(skin::PL_ROWS).enumerate() {
        let rid = sub(base, i as u64);
        if ui.clicked(rid) {
            cx.send(audio::Command::SkipTo(i));
        }
        let line = format!("{}. {} - {}", i + 1, song.artist, song.title);
        let ink = if playing == Some(i) {
            skin.colors.current
        } else {
            skin.colors.normal
        };
        let style = TextStyle::albert(9.0 * px, 600).color(color(ink)).lines(1);
        let mut el = div()
            .id(rid)
            .absolute()
            .left(12.0 * px)
            .top(y0 + (6 + skin::ROW_H * row as u32) as f32 * px)
            .size(243.0 * px, skin::ROW_H as f32 * px)
            .role(Role::Button)
            .label(line.clone())
            .cursor(Cursor::Pointer)
            .child(text(line, style).absolute().left(3.0 * px).top(0.0).w(237.0 * px));
        if playing == Some(i) {
            el = el.bg(color(skin.colors.selected));
        }
        boxes.push(el);
    }
    boxes.push(handle);

    Panel {
        parts: lowered(skin::pl_parts(scrolled, close_held), top),
        boxes,
    }
}
