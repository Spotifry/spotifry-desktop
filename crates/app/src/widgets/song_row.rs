//! The song row of every list (mockup `.row`): cover, title and artist, album, a mark, the time or the actions.

use super::{cover, time_text};
use crate::AppCx;
use crate::pages::saving::save_ring;
use engine::widgets::{icon_button, tick};
use engine::{Cursor, El, Id, Mods, Role, Side, TextStyle, Ui, col, div, icon, row, sub, text};
use model::Song;

pub struct SongRowArgs<'a> {
    pub id: Id,
    pub song: &'a Song,
    pub index: usize,
    /// The current song: its title is accent.
    pub now: bool,
    pub playing: bool,
    pub saved: bool,
    pub download: audio::DownloadState,
    /// None: no mark column content for "not in the folder".
    pub uncopied: Option<bool>,
    /// Some: select mode, with this row's state.
    pub select: Option<bool>,
    /// Edit order: a grip in front.
    pub handle: bool,
    pub with_cover: bool,
    /// The Save button on hover (search results).
    pub save_button: bool,
    /// The artist page's two columns: no album.
    pub compact: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RowResponse {
    pub play: bool,
    /// Some(range): ctrl or select mode gives Some(false), shift gives Some(true).
    pub pick: Option<bool>,
    /// Where the menu opens: right click or More.
    pub menu: Option<(f32, f32)>,
    pub save: bool,
    pub drag_start: bool,
}

// sub-ids of the row's own boxes
const MORE: u64 = 1;
const SAVE: u64 = 2;
const HANDLE: u64 = 3;
const NOT_IN: u64 = 4;
const WAS_HELD: u64 = 5;

const PITCH: f32 = 14.0;

/// The file format of a local song ("FLAC", "MP3", "OPUS"); None for anything else.
pub fn row_kind_label(song: &Song) -> Option<String> {
    let path = song.id.local_path()?;
    Some(path.extension()?.to_string_lossy().to_uppercase())
}

pub fn artist_line(song: &Song, suggested: bool) -> String {
    if suggested {
        format!("{} · suggested for you", song.artist)
    } else {
        song.artist.clone()
    }
}

/// What a click on a row means: ctrl or shift picks (shift as a range, ctrl wins), a plain click picks in select mode and plays otherwise.
pub fn click_outcome(mods: Mods, selecting: bool) -> RowResponse {
    let mut out = RowResponse::default();
    if mods.command() {
        out.pick = Some(false);
    } else if mods.shift {
        out.pick = Some(true);
    } else if selecting {
        out.pick = Some(false);
    } else {
        out.play = true;
    }
    out
}

/// A click or right click on a row or tile.
fn press(ui: &Ui, id: Id, selecting: bool) -> RowResponse {
    let mut out = if ui.clicked(id) {
        click_outcome(ui.press_mods(), selecting)
    } else {
        RowResponse::default()
    };
    if ui.context_clicked(id) {
        out.menu = Some(ui.pointer().unwrap_or_default());
    }
    out
}

/// How many text lines sit under a grid cover `w` wide: title and artist, then the title alone, then none.
fn tile_lines(w: f32) -> usize {
    if w >= 120.0 {
        2
    } else if w >= 80.0 {
        1
    } else {
        0
    }
}

/// The height of the text under a grid cover `w` wide.
pub fn tile_text(w: f32) -> f32 {
    [0.0, 8.0 + 20.0, 8.0 + 20.0 + 18.0][tile_lines(w)]
}

/// The grid's song: a square cover over the title and artist, `w` wide. Clicks mean what they mean on a row.
pub fn song_tile<'a>(ui: &mut Ui, r: &SongRowArgs<'a>, w: f32) -> (El<'a>, RowResponse) {
    let th = *ui.theme();
    let song = r.song;
    let out = press(ui, r.id, r.select.is_some());
    let hot = ui.hovered(r.id);
    let picked = r.select == Some(true);
    let lines = tile_lines(w);
    let radius = (w * 0.1).min(10.0);
    let art = cover(ui, song.thumbnail_url.as_deref(), w, radius, true);
    let mark = if hot {
        Some(icon("play", 24.0, th.ink))
    } else if r.now {
        Some(bars(ui, r.playing))
    } else {
        None
    };
    let top = div()
        .w(w)
        .h(w)
        .no_shrink()
        .child(art.brightness(if hot { 0.55 } else { 1.0 }))
        .child(
            col()
                .absolute()
                .inset(0.0)
                .align_center()
                .justify_center()
                .child_opt(mark),
        )
        .child_if(r.now || picked, || {
            div().absolute().inset(0.0).radius(radius).border(2.0, th.accent)
        });
    let el = col()
        .id(r.id)
        .w(w)
        .no_shrink()
        .gap(8.0)
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(song.title.as_str())
        .child(top)
        .child_if(lines >= 1, || {
            text(
                song.title.as_str(),
                TextStyle::albert(14.0, 600)
                    .color(if r.now { th.accent } else { th.ink })
                    .lines(1),
            )
        })
        .child_if(lines >= 2, || {
            text(
                artist_line(song, false),
                TextStyle::albert(13.0, 400).color(th.ink(0.5)).lines(1),
            )
        });
    (el, out)
}

/// Edit order: the row being dragged, lifted (`ink.09`, shadow 0 14 34, shifted 6 px right). The page puts it where the pointer is.
pub fn lift_row<'a>(ui: &Ui, row: El<'a>) -> El<'a> {
    row.bg(ui.theme().ink(0.09))
        .shadow(engine::Shadow::css(
            0.0,
            14.0,
            34.0,
            engine::Color::rgba(0.0, 0.0, 0.0, 0.5),
        ))
        .translate(6.0, 0.0)
}

/// Edit order: the 2 px accent line where the dragged row would land.
pub fn drop_line<'a>(ui: &Ui) -> El<'a> {
    div().w_full().h(2.0).radius(1.0).bg(ui.theme().accent)
}

fn bars<'a>(ui: &mut Ui, on: bool) -> El<'a> {
    let accent = ui.theme().accent;
    let moving = on && !ui.reduce_motion();
    let phase = if moving {
        ui.keep_moving();
        ui.time() * std::f32::consts::TAU / 0.9
    } else {
        0.0
    };
    row()
        .h(16.0)
        .gap(2.0)
        .align_end()
        .children([0.0_f32, 2.1, 4.2].map(|o| {
            let h = 0.35 + 0.65 * ((phase + o).sin() + 1.0) / 2.0;
            div().w(3.0).h(16.0 * h).radius(1.0).bg(accent)
        }))
}

pub fn song_row<'a>(ui: &mut Ui, _cx: &mut AppCx, r: &SongRowArgs<'a>) -> (El<'a>, RowResponse) {
    let th = *ui.theme();
    let song = r.song;
    let (more, save, handle, not_in) = (sub(r.id, MORE), sub(r.id, SAVE), sub(r.id, HANDLE), sub(r.id, NOT_IN));
    let local = song.id.is_local();
    let saved = r.saved || r.download == audio::DownloadState::Saved;
    let hot = [r.id, more, save, handle].into_iter().any(|i| ui.hovered(i));

    let mut out = press(ui, r.id, r.select.is_some());
    let pointer = ui.pointer().unwrap_or_default();
    if ui.clicked(more) {
        out.menu = Some(ui.rect(more).map_or(pointer, |b| (b.x, b.y + b.h)));
    }
    out.save = ui.clicked(save);
    let held = r.handle && ui.pressed(handle);
    let was = std::mem::replace(ui.memory::<bool>(sub(r.id, WAS_HELD)), held);
    out.drag_start = held && !was;

    // columns: lead | cover or mark | title | album | mark | time or actions
    let lead = r.select.is_some() || r.handle;
    let mut tracks = vec![];
    if lead {
        tracks.push(engine::Track::Px(20.0));
    }
    tracks.push(engine::Track::Px(if r.with_cover { 44.0 } else { 28.0 }));
    tracks.push(engine::Track::MinZeroFr(1.3));
    if !r.compact {
        tracks.push(engine::Track::MinZeroFr(1.0));
    }
    tracks.extend([engine::Track::Px(60.0), engine::Track::Px(64.0)]);

    let lead_el = match (r.select, r.handle) {
        (Some(on), _) => Some(tick(ui, Some(on))),
        (None, true) => Some(
            row()
                .id(handle)
                .size(20.0, 20.0)
                .no_shrink()
                .justify_center()
                .cursor(Cursor::Grab)
                .role(Role::Button)
                .label("Drag to reorder")
                .child(icon("grip", 20.0, th.ink(0.4))),
        ),
        _ => None,
    };

    let mark = if r.with_cover {
        let art = song.thumbnail_url.as_deref();
        let pic = cover(ui, art, 44.0, 5.0, false);
        pic.brightness(if hot { 0.45 } else { 1.0 })
    } else {
        div().size(28.0, 44.0).no_shrink()
    };
    let overlay = if hot {
        Some(icon("play", 16.0, th.ink))
    } else if r.now && !r.with_cover {
        Some(bars(ui, r.playing))
    } else {
        None
    };
    let cell = div()
        .w(if r.with_cover { 44.0 } else { 28.0 })
        .h(44.0)
        .no_shrink()
        .child(mark)
        .child(
            col()
                .absolute()
                .inset(0.0)
                .align_center()
                .justify_center()
                .child_opt(overlay),
        );

    let second: El<'a> = match r.download {
        audio::DownloadState::Downloading(part) if part > 0.0 => row()
            .gap(6.0)
            .align_center()
            .child(text(
                format!("Saving · {}%", (part * 100.0).round() as u32),
                TextStyle::albert(13.0, 400).color(th.ink(0.5)).lines(1),
            ))
            .child(save_ring(part, 12.0, th.accent)),
        audio::DownloadState::Waiting => row()
            .gap(6.0)
            .align_center()
            .child(text(
                "Waiting",
                TextStyle::albert(13.0, 400).color(th.ink(0.5)).lines(1),
            ))
            .child(save_ring(0.0, 12.0, th.accent)),
        _ => text(
            artist_line(song, false),
            TextStyle::albert(13.0, 400).color(th.ink(0.5)).lines(1),
        ),
    };
    let title = text(
        song.title.as_str(),
        TextStyle::albert(15.0, 600)
            .color(if r.now { th.accent } else { th.ink })
            .lines(1),
    );
    let album = text(
        song.album.as_deref().unwrap_or(""),
        TextStyle::albert(13.0, 400).color(th.ink(0.45)).lines(1),
    );

    let kind = if saved {
        icon("check", 16.0, th.accent)
    } else if let Some(label) = row_kind_label(song) {
        text(
            label,
            TextStyle::albert(11.0, 700).tracking(0.02).color(th.ink(0.5)).lines(1),
        )
    } else if r.uncopied == Some(true) {
        row().id(not_in).child(icon("not-in", 16.0, th.ink(0.5))).tooltip(
            "Not in your Music folder yet",
            None,
            Side::Top,
        )
    } else {
        div()
    };

    let end = if hot {
        let mut acts = row().gap(2.0).justify_end();
        if r.save_button && !saved && !local {
            acts = acts.child(icon_button(ui, save, "download", 30.0, 16.0, "Save"));
        }
        acts.child(icon_button(ui, more, "more", 30.0, 16.0, "More"))
    } else {
        row().justify_end().child_if(song.duration_sec > 0, || {
            time_text(u64::from(song.duration_sec) * 1000, 13.0, th.ink(0.45))
        })
    };

    let bg = if r.select == Some(true) {
        th.accent.with_alpha(0.08)
    } else if hot {
        th.ink(0.05)
    } else {
        engine::Color::TRANSPARENT
    };
    let el = row()
        .id(r.id)
        .w_full()
        .h(60.0)
        .grid(&tracks)
        .gap(PITCH)
        .align_center()
        .pad(8.0, 10.0, 8.0, 10.0)
        .radius(8.0)
        .bg(bg)
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(song.title.as_str())
        .child_opt(lead_el)
        .child(cell)
        .child(col().gap(2.0).child(title).child(second))
        .child_if(!r.compact, || album)
        .child(kind)
        .child(end);
    // while its handle is held the row is the one being dragged; the page places it and draws `drop_line`
    let el = if held { lift_row(ui, el) } else { el };
    (el, out)
}

#[cfg(test)]
mod tile_tests {
    use super::tile_text;

    #[test]
    fn small_tiles_drop_their_words() {
        assert_eq!(tile_text(180.0), 46.0);
        assert_eq!(tile_text(100.0), 28.0);
        assert_eq!(tile_text(64.0), 0.0);
    }
}
