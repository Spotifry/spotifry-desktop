//! The queue (mockup `.np .queue`): recently played, the playing song and what comes next, in one scrolling list.

use crate::widgets::{cover, lift_row, time_text};
use crate::{AppCx, AppState, Effect};
use audio::Command;
use engine::{
    Color, Cursor, El, Id, Role, Side, Span, TextStyle, Track, Ui, col, div, icon, id, id_at, row, spans, sub, text,
};
use model::{QueueSong, RepeatMode, Song};

const ROW_H: f32 = 54.0; // 40 cover + 7 above and below

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// A queue index.
    Play(usize),
    /// An index into the recent list.
    PlayRecent(usize),
    /// A queue index.
    Remove(usize),
    /// A queue index.
    NotThisSong(usize),
    /// Positions among the upcoming rows.
    Dropped {
        from: usize,
        to: usize,
    },
    Close,
}

/// Queue indexes after the current song, in the order they will play.
pub fn upcoming(state: &AppState) -> Vec<usize> {
    let (i, len) = (state.player.index, state.player.queue.len());
    match &state.detail.order {
        Some(order) => match order.iter().position(|&q| q == i) {
            Some(at) => order[at + 1..].iter().copied().filter(|&q| q < len).collect(),
            None => vec![],
        },
        None => (i + 1..len).collect(),
    }
}

pub fn next_heading(from: Option<&str>) -> String {
    from.map_or("Next".into(), |f| format!("Next from {f}"))
}

pub fn nothing_next_note(repeat: RepeatMode, queue_len: usize) -> &'static str {
    match repeat {
        RepeatMode::One => "This song plays again when it ends.",
        RepeatMode::All if queue_len >= 2 => "The list starts again when this one ends.",
        _ => "Similar songs are added as this one plays.",
    }
}

/// The player's places (1 = next) for a drag among the upcoming rows.
pub fn move_places(upcoming: &[usize], from: usize, to: usize) -> (usize, usize) {
    let last = upcoming.len().saturating_sub(1);
    (from.min(last) + 1, to.min(last) + 1)
}

pub(crate) fn update(state: &mut AppState, m: Msg) -> Vec<Effect> {
    let id_at = |i: usize| state.player.queue.get(i).map(|s| s.id.clone());
    let player = |c| vec![Effect::Player(c)];
    match m {
        Msg::Play(i) => player(Command::SkipTo(i)),
        Msg::PlayRecent(i) => {
            let songs = state.data.recent.iter().cloned().map(QueueSong::from).collect();
            player(Command::PlayList {
                songs,
                start: i,
                from: Some("Recently played".into()),
            })
        }
        Msg::Remove(i) => id_at(i).map_or(vec![], |id| player(Command::Remove { index: i, id })),
        Msg::NotThisSong(i) => id_at(i).map_or(vec![], |id| {
            vec![
                Effect::NotSuggested(id.clone()),
                Effect::Player(Command::Remove { index: i, id }),
            ]
        }),
        Msg::Dropped { from, to } => {
            let (from, to) = move_places(&upcoming(state), from, to);
            player(Command::Move { from, to })
        }
        Msg::Close => {
            state.ui.panel_queue = false;
            vec![]
        }
    }
}

fn send(cx: &mut AppCx, m: Msg) {
    cx.msg(crate::Msg::Queue(m));
}

fn heading<'a>(first: bool, el: El<'a>) -> El<'a> {
    el.margin(if first { 0.0 } else { 22.0 }, 0.0, 6.0, 30.0)
}

fn small(th: &engine::Theme, a: f32) -> TextStyle {
    TextStyle::albert(12.0, 400).color(th.ink(a)).lines(1)
}

struct Line<'a> {
    rid: Id,
    song: &'a Song,
    /// What the grip and × do; `None` for rows that have neither.
    handles: Option<(Id, Id)>,
    now: bool,
    suggested: bool,
    tip: &'static str,
}

/// The row, and whether the row, the grip or the × was clicked.
fn qrow<'a>(ui: &mut Ui, l: &Line<'a>) -> (El<'a>, bool, bool) {
    let th = *ui.theme();
    let (hot, mut clicked_x) = (
        [Some(l.rid), l.handles.map(|h| h.0), l.handles.map(|h| h.1)]
            .into_iter()
            .flatten()
            .any(|i| ui.hovered(i)),
        false,
    );
    let mut lead = div().size(22.0, 22.0).no_shrink().justify_center().align_center();
    let mut tail = div().size(28.0, 28.0).no_shrink();
    if let Some((grip, x)) = l.handles {
        let a = if hot { 0.35 } else { 0.0 };
        lead = lead
            .id(grip)
            .cursor(Cursor::Grab)
            .role(Role::Button)
            .label("Drag to reorder")
            .child(icon("grip", 16.0, th.ink(a)));
        clicked_x = ui.clicked(x);
        let lit = ui.hovered(x);
        tail = row()
            .id(x)
            .size(28.0, 28.0)
            .no_shrink()
            .justify_center()
            .align_center()
            .radius(14.0)
            .bg(th.ink(if lit && hot { 0.08 } else { 0.0 }))
            .cursor(Cursor::Pointer)
            .role(Role::Button)
            .label(l.tip)
            .tooltip(l.tip, None, Side::Top)
            .child(icon(
                "close",
                14.0,
                th.ink(if !hot {
                    0.0
                } else if lit {
                    1.0
                } else {
                    0.5
                }),
            ));
    }
    let title = text(
        l.song.title.as_str(),
        TextStyle::albert(14.0, 600)
            .color(if l.now { th.accent } else { th.ink })
            .lines(1),
    );
    let by = if l.suggested {
        row()
            .gap(4.0)
            .align_center()
            .child(text(format!("{} · Suggested", l.song.artist), small(&th, 0.5)))
            .child(icon("sparkle", 11.0, th.ink(0.5)))
    } else {
        row().child(text(l.song.artist.as_str(), small(&th, 0.5)))
    };
    let end = if l.now {
        row().justify_end().child(icon("wave", 16.0, th.accent))
    } else {
        row()
            .justify_end()
            .child(time_text(u64::from(l.song.duration_sec) * 1000, 12.0, th.ink(0.4)))
    };
    let cv = cover(ui, l.song.thumbnail_url.as_deref(), 40.0, 4.0, false);
    let el = row()
        .id(l.rid)
        .w_full()
        .h(ROW_H)
        .no_shrink()
        .grid(&[
            Track::Px(22.0),
            Track::Px(40.0),
            Track::MinZeroFr(1.0),
            Track::Auto,
            Track::Px(28.0),
        ])
        .gap(12.0)
        .align_center()
        .pad(7.0, 8.0, 7.0, 0.0)
        .radius(8.0)
        .bg(if hot && !l.now {
            th.ink(0.05)
        } else {
            Color::TRANSPARENT
        })
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(l.song.title.as_str())
        .child(lead)
        .child(cv)
        .child(col().min_w(0.0).child(title).child(by))
        .child(end)
        .child(tail);
    (el, ui.clicked(l.rid), clicked_x)
}

/// The queue. `closable` (the side panel) adds a header with "Queue" and a close button.
pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx<'a, '_>, closable: bool) -> El<'a> {
    let th = *ui.theme();
    let st: &'a AppState = cx.state;
    let (list, up) = (id("queue.list"), upcoming(st));
    let current = st.player.current();
    let mut out: Vec<Msg> = vec![];

    // oldest at the top: the recent list is newest first
    let recent: Vec<(usize, &Song)> = st.data.recent.iter().enumerate().rev().collect();
    let mut body = col().w_full();
    body = body.child(heading(true, text("Recently played", small(&th, 0.5))));
    if recent.is_empty() {
        body = body.child(text("Nothing played yet.", small(&th, 0.4)).margin(0.0, 0.0, 0.0, 30.0));
    }
    for &(i, song) in &recent {
        let l = Line {
            rid: id_at("queue.old", i),
            song,
            handles: None,
            now: false,
            suggested: false,
            tip: "",
        };
        let (el, play, _) = qrow(ui, &l);
        if play {
            out.push(Msg::PlayRecent(i));
        }
        body = body.child(el.opacity(0.45));
    }

    body = body.child(heading(false, text("Now playing", small(&th, 0.5))));
    if let Some(song) = current {
        let l = Line {
            rid: id("queue.now"),
            song,
            handles: None,
            now: true,
            suggested: false,
            tip: "",
        };
        body = body.child(qrow(ui, &l).0);
    }

    let name = st.detail.from.as_deref();
    let head = match name {
        Some(n) => spans(
            vec![Span::new("Next from "), Span::new(n).color(th.ink(0.8)).weight(600)],
            small(&th, 0.5),
        ),
        None => text(next_heading(None), small(&th, 0.5)),
    };
    body = body.child(heading(false, head));

    let grip = |k: usize| id_at("queue.grip", k);
    let drag = ui.reorder(list, up.len(), ROW_H, grip);
    if let Some((from, to)) = drag.dropped {
        out.push(Msg::Dropped { from, to });
    }
    for (k, &qi) in up.iter().enumerate() {
        let Some(song) = st.player.queue.get(qi) else { continue };
        let suggested = st.detail.suggested.get(qi).copied().unwrap_or(false);
        let l = Line {
            rid: id_at("queue.row", k),
            song,
            handles: Some((grip(k), id_at("queue.x", k))),
            now: false,
            suggested,
            tip: if suggested { "Not this song" } else { "Remove" },
        };
        let (mut el, play, x) = qrow(ui, &l);
        if x {
            out.push(if suggested {
                Msg::NotThisSong(qi)
            } else {
                Msg::Remove(qi)
            });
        } else if play {
            out.push(Msg::Play(qi));
        }
        let dy = ui.reorder_shift(&drag, k, ROW_H);
        if drag.lifts(k) {
            el = lift_row(ui, el);
        }
        body = body.child(el.translate(0.0, dy));
    }
    body = body.child(
        text(
            nothing_next_note(st.player.repeat, st.player.queue.len()),
            small(&th, 0.4),
        )
        .margin(18.0, 0.0, 0.0, 30.0),
    );

    // opened with "Now playing" at the top: skip the recent rows (heading 16 + 6 below, 22 above Now playing)
    let target = if recent.is_empty() {
        0.0
    } else {
        16.0 + 6.0 + recent.len() as f32 * ROW_H + 22.0
    };
    // frames spent trying: the view's size is only known after the first draw
    let tries = ui.memory::<u8>(sub(list, 1));
    let spent = *tries;
    *tries = spent.saturating_add(1);
    if spent < 30 && ui.scroll_offset(list).1 < target - 1.0 {
        ui.scroll_to(list, target, false);
    }

    for m in out {
        send(cx, m);
    }
    let scroller = body.scroll_y(list).grow(1.0).pad(0.0, 12.0, 0.0, 0.0);
    if !closable {
        return col().w_full().h_full().child(scroller);
    }
    let x = id("queue.close");
    if ui.clicked(x) {
        send(cx, Msg::Close);
    }
    let bar = row()
        .align_center()
        .justify_between()
        .pad(0.0, 0.0, 12.0, 30.0)
        .child(text("Queue", TextStyle::albert(15.0, 600).color(th.ink)))
        .child(engine::widgets::icon_button(ui, x, "close", 28.0, 14.0, "Close"));
    col().w_full().h_full().child(bar).child(scroller)
}
