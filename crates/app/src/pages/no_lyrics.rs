//! Now playing's lyrics column when the song has none: a quiet note first, then, after a moment, the next song big
//! with what follows it and songs like this one.

use super::lyrics;
use super::queue::{self, upcoming};
use crate::widgets::{clock, cover};
use crate::{AppCx, Effect, Load, LoadKey, LoadValue, Msg as AppMsg, Services};
use audio::Command;
use engine::{Cursor, El, Id, Role, TextStyle, Ui, col, div, icon, id, row, sub, text};
use model::Song;

/// How long the note stays alone before the next song fades in, and how long the fade takes.
const NOTE_FOR: f32 = 3.0;
const FADE: f32 = 0.6;

pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx<'a, '_>, song: &Song, w: f32, h: f32) -> El<'a> {
    let now = ui.time();
    let seen = ui.memory::<Option<(String, f32)>>(id("nolyr.seen"));
    if seen.as_ref().is_none_or(|(s, _)| *s != song.id.0) {
        *seen = Some((song.id.0.clone(), now));
    }
    let t = now - seen.as_ref().map_or(now, |(_, t)| *t);
    let reduce = cx.reduce_motion();

    let next = spotlight(ui, cx, song, w);
    let fade = match next {
        None => 0.0,
        Some(_) if reduce => f32::from(t >= NOTE_FOR),
        Some(_) => ((t - NOTE_FOR) / FADE).clamp(0.0, 1.0),
    };
    if next.is_some() && fade < 1.0 {
        if t < NOTE_FOR {
            ui.wake_in(std::time::Duration::from_secs_f32(NOTE_FOR - t));
        } else {
            ui.keep_moving();
        }
    }
    let mut layer = div().w(w).h(h);
    if fade < 1.0 {
        layer = layer.child(note(ui, w, h).absolute().left(0.0).top(0.0).group_opacity(1.0 - fade));
    }
    if let Some(next) = next.filter(|_| fade > 0.0) {
        layer = layer.child(
            next.absolute()
                .left(0.0)
                .top(0.0)
                .group_opacity(fade)
                .translate(0.0, 12.0 * (1.0 - fade)),
        );
    }
    layer
}

/// The quiet note: an icon, the line and why it may be so.
fn note<'a>(ui: &Ui, w: f32, h: f32) -> El<'a> {
    let th = ui.theme();
    col()
        .w(w)
        .h(h)
        .align_center()
        .justify_center()
        .gap(14.0)
        .pad(0.0, 0.0, 60.0, 0.0)
        .child(
            row()
                .size(64.0, 64.0)
                .radius(20.0)
                .bg(th.ink(0.08))
                .align_center()
                .justify_center()
                .child(icon("lyrics", 24.0, th.ink(0.75))),
        )
        .child(text(
            "No lyrics for this song",
            TextStyle::manrope(28.0, 800).color(th.ink(1.0)).lines(1),
        ))
        .child(
            text(
                "We looked in every lyrics source and found nothing. It may be an instrumental, or a live or remix version.",
                TextStyle::albert(15.0, 400)
                    .color(th.ink(0.6))
                    .line_height(1.5)
                    .align(engine::Align::Center),
            )
            .max_w(440.0),
        )
}

fn pill<'a>(ui: &Ui, bid: Id, glyph: Option<&'static str>, label: &'static str) -> El<'a> {
    let th = ui.theme();
    let c = th.ink(1.0);
    row()
        .id(bid)
        .role(Role::Button)
        .label(label)
        .cursor(Cursor::Pointer)
        .focusable()
        .align_center()
        .gap(8.0)
        .pad(10.0, 18.0, 10.0, if glyph.is_some() { 14.0 } else { 18.0 })
        .radius(22.0)
        .bg(th.ink(if ui.hovered(bid) { 0.16 } else { 0.09 }))
        .child_opt(glyph.map(|g| icon(g, 14.0, c)))
        .child(text(label, TextStyle::albert(14.0, 600).color(c)))
}

/// A small song line: cover, title, artist, and whatever sits at its end.
fn line<'a>(ui: &mut Ui, rid: Id, s: &Song, end: El<'a>) -> El<'a> {
    let th = *ui.theme();
    row()
        .id(rid)
        .w_full()
        .align_center()
        .gap(14.0)
        .pad(8.0, 10.0, 8.0, 8.0)
        .radius(10.0)
        .bg(th.ink(if ui.hovered(rid) { 0.06 } else { 0.0 }))
        .cursor(Cursor::Pointer)
        .child(cover(ui, s.thumbnail_url.as_deref(), 44.0, 6.0, false))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(
                    s.title.clone(),
                    TextStyle::albert(14.5, 700).color(th.ink(1.0)).lines(1),
                ))
                .child(text(
                    s.artist.clone(),
                    TextStyle::albert(12.5, 400).color(th.ink(0.55)).lines(1),
                )),
        )
        .child(end)
}

/// The next song big, then what plays after it and songs like this one; `None` when nothing plays next.
fn spotlight<'a>(ui: &mut Ui, cx: &mut AppCx<'a, '_>, song: &Song, w: f32) -> Option<El<'a>> {
    let th = *ui.theme();
    let st = cx.state;
    let order = upcoming(st);
    let first = *order.first()?;
    let next = st.player.queue.get(first)?.clone();
    let me = id("nolyr");
    let (search, play, skip) = (sub(me, 1), sub(me, 2), sub(me, 3));
    if ui.clicked(search) {
        cx.msg(AppMsg::Lyrics(lyrics::Msg::OpenMenu));
    }
    if ui.clicked(play) {
        cx.msg(AppMsg::Queue(queue::Msg::Play(first)));
    }
    if ui.clicked(skip) {
        cx.msg(AppMsg::Queue(queue::Msg::Remove(first)));
    }

    let top = row()
        .align_center()
        .gap(10.0)
        .child(icon("lyrics", 15.0, th.ink(0.5)))
        .child(text(
            "No lyrics for this song",
            TextStyle::albert(14.0, 400).color(th.ink(0.6)),
        ))
        .child(
            row()
                .id(search)
                .role(Role::Link)
                .label("Search lyrics")
                .cursor(Cursor::Pointer)
                .focusable()
                .child(text(
                    "Search lyrics",
                    TextStyle::albert(14.0, 600).color(if ui.hovered(search) { th.ink(1.0) } else { th.accent }),
                )),
        );

    let left = st.player.duration_ms.saturating_sub(cx.state.position_ms);
    let big = (w * 0.26).clamp(160.0, 240.0);
    let hero = row()
        .w(w)
        .align_center()
        .gap(30.0)
        .child(cover(ui, next.thumbnail_url.as_deref(), big, 12.0, true))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .child(text(
                    next.title.clone(),
                    TextStyle::manrope(36.0, 800).color(th.ink(1.0)).lines(2),
                ))
                .child(text(
                    next.artist.clone(),
                    TextStyle::albert(18.0, 400).color(th.ink(0.6)).lines(1),
                ))
                .child(
                    text(
                        format!("Starts in {}", clock(left)),
                        TextStyle::albert(14.0, 600).color(th.accent),
                    )
                    .margin(10.0, 0.0, 0.0, 0.0),
                )
                .child(
                    row()
                        .gap(10.0)
                        .margin(14.0, 0.0, 0.0, 0.0)
                        .child(pill(ui, play, Some("play"), "Play now"))
                        .child(pill(ui, skip, None, "Skip it")),
                ),
        );

    let heading =
        |s: &'static str| text(s, TextStyle::manrope(17.0, 700).color(th.ink(1.0))).margin(0.0, 0.0, 8.0, 8.0);
    let mut after = col().w_full().child(heading("After that"));
    let mut any_after = false;
    for (n, &qi) in order.iter().skip(1).take(3).enumerate() {
        let Some(s) = st.player.queue.get(qi) else { continue };
        let rid = sub(me, 100 + n as u64);
        if ui.clicked(rid) {
            cx.msg(AppMsg::Queue(queue::Msg::Play(qi)));
        }
        let length = text(
            clock(u64::from(s.duration_sec) * 1000),
            TextStyle::albert(12.5, 400).color(th.ink(0.5)),
        );
        after = after.child(line(ui, rid, s, length).role(Role::Button).label(s.title.clone()));
        any_after = true;
    }

    let mut like = col().w_full().child(heading("More like this"));
    let mut any_like = false;
    for (n, s) in like_this(cx, song).into_iter().take(3).enumerate() {
        let (rid, add) = (sub(me, 200 + n as u64), sub(me, 300 + n as u64));
        if ui.clicked(add) {
            let cmd = Command::AddToQueue(vec![s.clone().into()]);
            cx.msg(AppMsg::Run(Box::new(Effect::Player(cmd))));
        }
        let plus = row()
            .id(add)
            .role(Role::Button)
            .label("Add to queue")
            .cursor(Cursor::Pointer)
            .focusable()
            .size(32.0, 32.0)
            .circle()
            .align_center()
            .justify_center()
            .bg(th.ink(if ui.hovered(add) { 0.12 } else { 0.0 }))
            .child(icon("plus", 16.0, th.ink(0.8)));
        like = like.child(line(ui, rid, &s, plus));
        any_like = true;
    }

    let mut lists = row().w(w).gap(40.0).margin(44.0, 0.0, 0.0, 0.0);
    let half = (w - 40.0) / 2.0;
    if any_after {
        lists = lists.child(after.w(half));
    }
    if any_like {
        lists = lists.child(like.w(half));
    }
    Some(
        col()
            .w(w)
            .scroll_y(sub(me, 4))
            .no_scrollbar()
            .child(top)
            .child(text("Plays next", TextStyle::albert(13.0, 500).color(th.ink(0.5))).margin(64.0, 0.0, 14.0, 0.0))
            .child(hero)
            .child_if(any_after || any_like, || lists),
    )
}

/// Songs like this one, from YouTube Music's mix for it, leaving out what is queued already.
fn like_this(cx: &mut AppCx, song: &Song) -> Vec<Song> {
    let st = cx.state;
    let key = LoadKey::Related(Box::new(song.clone()));
    match st.loaded.get(&key) {
        Load::Ready(LoadValue::Songs(songs)) => songs
            .iter()
            .filter(|s| s.id != song.id && !st.player.queue.iter().any(|q| q.id == s.id))
            .cloned()
            .collect(),
        Load::Missing => {
            cx.msg(AppMsg::Fetch(key));
            vec![]
        }
        _ => vec![],
    }
}

pub(crate) fn run_load(s: &Services, key: LoadKey) {
    let LoadKey::Related(song) = &key else { return };
    let (catalog, post, song) = (s.catalog.clone(), s.post.clone(), (**song).clone());
    s.rt.spawn(async move {
        let got = catalog
            .related(&song)
            .await
            .map(LoadValue::Songs)
            .map_err(|e| e.to_string());
        post.send(AppMsg::Loaded(key, got));
    });
}
