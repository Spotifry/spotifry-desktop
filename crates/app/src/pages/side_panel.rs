//! The side panel on the right: what plays, its lyrics and what is next, or the queue. Docked on a wide window, laid
//! over the page on a narrow one. Its button sits in the title bar.

use crate::pages::lyrics::{LyricsState, lyrics_for, shift_of};
use crate::pages::{now_playing, queue, song_cover};
use crate::widgets::{clock, cover};
use crate::{AppCx, AppState, Effect, Msg, NavMsg, Route, ShellMsg, art_at};
use engine::widgets::{hover, press};
use engine::{Color, Cursor, El, Motion, Role, Shadow, Side, TextStyle, Ui, col, div, icon, id, id_at, row, text};
use sources::{LyricLine, Lyrics};

/// What the window must be wide for the panel to dock instead of lying over the page.
const DOCK_MIN: f32 = 1100.0;
const TOP_BAR: f32 = 64.0;
/// Free above the window's bottom edge for the corner player.
const BAR_ROOM: f32 = 128.0;
const ROW_H: f32 = 56.0;
/// "Open queue ›" under the rows, with its gap.
const LINK_H: f32 = 38.0;
/// What a section spends above its list: hairline 1, top padding 18, kicker 16, gap 12.
const SECTION_HEAD: f32 = 47.0;

/// Settings, Equalizer, Music bot and Now playing show the song themselves.
pub fn panel_allowed(r: &Route) -> bool {
    !matches!(
        r,
        Route::Settings | Route::Equalizer | Route::Skins | Route::MusicBot | Route::NowPlaying
    )
}

pub fn panel_width(win_w: f32) -> f32 {
    if win_w < 1150.0 { 330.0 } else { 380.0 }
}

/// Below 1100 the panel is not docked: while asked for it lies over the page.
pub fn panel_docked(win_w: f32, pref: bool, route: &Route) -> bool {
    panel_allowed(route) && win_w >= DOCK_MIN && pref
}

pub fn panel_tip(on: bool, allowed: bool) -> &'static str {
    if !allowed {
        "No side panel on this page"
    } else if on {
        "Hide lyrics and up next"
    } else {
        "Show lyrics and up next"
    }
}

/// The line before, the one being sung (true) and the one after. Blank lines are "♪", missing ones "".
pub fn mini_lines(lines: &[LyricLine], pos: i64) -> [(String, bool); 3] {
    let at = sources::lyrics::index_at(lines, pos);
    [-1, 0, 1].map(|d| {
        let k = at + d;
        let text = usize::try_from(k)
            .ok()
            .and_then(|k| lines.get(k))
            .map(|l| {
                if l.text.trim().is_empty() {
                    "♪"
                } else {
                    l.text.as_str()
                }
            })
            .unwrap_or("");
        (text.to_string(), d == 0 && k >= 0)
    })
}

/// How many whole Up next rows fit in `height`, which still has to hold the "Open queue ›" link.
pub fn fit_rows(height: f32) -> usize {
    ((height - LINK_H) / ROW_H).floor().max(0.0) as usize
}

fn win_size(cx: &AppCx) -> (f32, f32) {
    cx.win.as_ref().map_or((1280.0, 800.0), |w| w.size())
}

/// The width the panel takes from the page while docked or showing the queue, moving to its target.
pub fn room(ui: &mut Ui, cx: &AppCx) -> f32 {
    let (win_w, _) = win_size(cx);
    let (st, route) = (cx.state, cx.state.nav.current());
    let queue_open = st.ui.panel_queue && *route != Route::NowPlaying;
    let on = panel_docked(win_w, st.ui.panel_pref, route) || queue_open;
    let target = if on { panel_width(win_w) } else { 0.0 };
    ui.anim(id("sp.slot"), target, Motion::moving(cx.reduce_motion()))
}

/// The panel's button for the title bar.
pub fn button<'a>(ui: &mut Ui, cx: &mut AppCx<'a, '_>) -> El<'a> {
    let th = *ui.theme();
    let (win_w, _) = win_size(cx);
    let (st, route) = (cx.state, cx.state.nav.current());
    let allowed = panel_allowed(route);
    let on = allowed && (panel_docked(win_w, st.ui.panel_pref, route) || st.ui.panel_over);
    let bid = id("sp.button");
    if allowed && ui.clicked(bid) {
        cx.msg(Msg::Shell(ShellMsg::TogglePanel));
    }
    let tip = panel_tip(on, allowed);
    let tint = if !allowed {
        th.ink(0.6).mul_alpha(0.35)
    } else if on {
        th.accent
    } else {
        th.ink(0.7)
    };
    let hot = if allowed { hover(ui, bid) } else { 0.0 };
    let btn = row()
        .id(bid)
        .size(30.0, 30.0)
        .no_shrink()
        .align_center()
        .justify_center()
        .radius(8.0)
        .bg(th.ink(0.08 * hot))
        .role(Role::Button)
        .label(tip)
        .disabled(!allowed)
        .tooltip(tip, None, engine::Side::Bottom)
        .child(icon(if on { "panel-on" } else { "panel" }, 16.0, tint));
    if allowed { btn.cursor(Cursor::Pointer) } else { btn }
}

/// The panel: its slot or its lying over the page, with the click-beside that closes the latter.
pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx<'a, '_>) -> El<'a> {
    let (win_w, win_h) = win_size(cx);
    let wide = win_w >= DOCK_MIN;
    if wide != cx.state.ui.panel_wide {
        cx.msg(Msg::Shell(ShellMsg::Wide(wide)));
    }
    let st: &'a AppState = cx.state;
    let route = st.nav.current();
    let pw = panel_width(win_w);
    let slot = room(ui, cx);
    let queue_open = st.ui.panel_queue && *route != Route::NowPlaying;
    let over = st.ui.panel_over && panel_allowed(route) && !queue_open && !wide;
    let over_w = ui.anim(
        id("sp.over"),
        if over { pw } else { 0.0 },
        Motion::moving(cx.reduce_motion()),
    );
    let w = slot.max(over_w);
    if w < 0.5 {
        return div();
    }
    let th = *ui.theme();
    // the last played song's cover too, so a paused start isn't painted the accent
    let tint = st
        .shown_song()
        .and_then(|(s, _)| s.thumbnail_url)
        .map(|u| art_at(&u, false));
    let tint = crate::covers::held_tint(ui, engine::id("sp.tint"), tint.as_deref());
    let glow = ui.anim_color(
        id("sp.glow"),
        tint.unwrap_or(th.accent),
        engine::Tween::new(if cx.reduce_motion() { 0 } else { 600 }, engine::Curve::Ease),
    );
    let body = if queue_open {
        col()
            .w_full()
            .h_full()
            .pad(TOP_BAR, 0.0, 0.0, 0.0)
            .child(queue::view(ui, cx, true))
    } else {
        summary(ui, cx, pw, win_h)
    };
    let black = Color::rgba8(0, 0, 0, 1.0);
    // shortcut: the mockup's radial glow drawn as a vertical fade of the same stops, until the engine has radial gradients
    let lit = div().absolute().top(0.0).left(0.0).right(0.0).h(460.0).gradient(
        180.0,
        &[
            (0.0, glow.with_alpha(0.55)),
            (0.45, glow.with_alpha(0.18)),
            (0.75, glow.with_alpha(0.0)),
        ],
    );
    let surface = col()
        .absolute()
        .top(0.0)
        .bottom(0.0)
        .left(0.0)
        .w(pw)
        .bg(th.bg.lerp(black, 0.22))
        .hairline(Side::Left, th.ink(0.08))
        .clip()
        .child(lit)
        .child(body);
    let mut panel = div()
        .absolute()
        .top(0.0)
        .bottom(0.0)
        .right(0.0)
        .w(w)
        .z(4)
        .clip()
        .child(surface);
    if over_w > 0.5 {
        panel = panel.shadow(Shadow::css(0.0, 0.0, 24.0, Color::rgba8(0, 0, 0, 0.5)));
    }
    let scrim_id = id("sp.scrim");
    if over && ui.clicked(scrim_id) {
        cx.msg(Msg::Shell(ShellMsg::CloseOver));
    }
    div()
        .absolute()
        .inset(0.0)
        .child_if(over, || div().id(scrim_id).absolute().inset(0.0).top(TOP_BAR).z(4))
        .child(panel)
}

fn ink2(th: &engine::Theme) -> Color {
    th.ink(0.62)
}

fn summary<'a>(ui: &mut Ui, cx: &mut AppCx<'a, '_>, pw: f32, win_h: f32) -> El<'a> {
    let th = *ui.theme();
    let frame = col().w(pw).h_full().pad(TOP_BAR + 16.0, 24.0, BAR_ROOM, 24.0);
    let Some((song, _)) = cx.state.shown_song() else {
        return frame
            .child(
                div()
                    .size(112.0, 112.0)
                    .no_shrink()
                    .align_center()
                    .justify_center()
                    .radius(10.0)
                    .bg(th.ink(0.07))
                    .border(1.0, th.ink(0.14))
                    .child(icon("note", 34.0, th.ink(0.34))),
            )
            .child(text("Nothing playing", TextStyle::manrope(22.0, 700).color(th.ink)).margin(18.0, 0.0, 0.0, 0.0))
            .child(
                text(
                    "Pick a song and it shows up here.",
                    TextStyle::albert(14.0, 400).color(ink2(&th)),
                )
                .margin(6.0, 0.0, 0.0, 0.0),
            );
    };
    let radio = audio::is_radio_id(&song.id.0);
    let state = (!radio).then(|| lyrics_for(cx, &song.id));
    let found = match state {
        Some(LyricsState::Found(l)) => Some(l),
        _ => None,
    };
    let no_lyrics = matches!(state, Some(LyricsState::None | LyricsState::Failed));
    let st: &'a AppState = cx.state;

    let small = win_h < 960.0;
    let art = |ui: &mut Ui, size: f32, radius: f32| {
        if radio {
            song_cover(ui, &song, size, radius)
        } else {
            cover(ui, song.thumbnail_url.as_deref(), size, radius, true)
        }
    };
    let mut name = col()
        .min_w(0.0)
        .child(text(
            song.title.clone(),
            TextStyle::manrope(if small { 21.0 } else { 24.0 }, 700)
                .color(th.ink)
                .lines(2),
        ))
        .child(
            text(
                song.artist.clone(),
                TextStyle::albert(15.0, 400).color(ink2(&th)).lines(1),
            )
            .margin(4.0, 0.0, 0.0, 0.0),
        );
    if no_lyrics {
        name = name.child(
            row()
                .align_center()
                .gap(6.0)
                .margin(10.0, 0.0, 0.0, 0.0)
                .child(icon("lyrics", 13.0, th.ink(0.5)))
                .child(text(
                    "No lyrics for this song",
                    TextStyle::albert(13.0, 400).color(th.ink(0.5)).lines(1),
                )),
        );
    }
    if let Some(q) = st.detail.quality.clone().filter(|_| !radio) {
        name = name.child(
            row()
                .align_center()
                .gap(6.0)
                .margin(10.0, 0.0, 0.0, 0.0)
                .child(icon("headphones", 14.0, th.ink(0.55)))
                .child(text(q, TextStyle::albert(13.0, 500).color(th.ink(0.75)))),
        );
    }
    let head = if small {
        row()
            .align_center()
            .gap(16.0)
            .child(art(ui, 112.0, 10.0))
            .child(name.grow(1.0))
    } else {
        col().gap(18.0).child(art(ui, pw - 48.0, 12.0)).child(name)
    };
    let mut out = frame.child(head);

    if radio {
        let badge = text(
            "LIVE",
            TextStyle::albert(11.0, 800).tracking(0.8 / 11.0).color(th.accent),
        )
        .pad(4.0, 8.0, 4.0, 8.0)
        .radius(6.0)
        .bg(th.accent.with_alpha(0.16));
        let words = st.detail.on_air.clone().unwrap_or_else(|| "Live radio".into());
        return out.child(
            section(&th, "On air", Some(badge), false).child(
                col()
                    .child(text(words, TextStyle::albert(18.0, 700).color(th.ink).lines(2)))
                    .child(
                        text(
                            song.title.clone(),
                            TextStyle::albert(14.0, 400).color(ink2(&th)).lines(1),
                        )
                        .margin(4.0, 0.0, 0.0, 0.0),
                    ),
            ),
        );
    }

    if let Some(lyrics) = found {
        let shown: Vec<(String, bool)> = match lyrics {
            Lyrics::Timed { lines, .. } => {
                let pos = st.song_ms() as i64 + i64::from(shift_of(st, &song.id));
                mini_lines(lines, pos).into()
            }
            Lyrics::Plain(lines) => lines
                .iter()
                .filter(|l| !l.trim().is_empty())
                .take(3)
                .map(|l| (l.clone(), false))
                .collect(),
        };
        let mut block = col().gap(6.0);
        for (words, now) in shown {
            block = block.child(text(
                words,
                TextStyle::albert(17.0, 700)
                    .color(if now { th.ink } else { th.ink(0.34) })
                    .lines(1),
            ));
        }
        if ui.clicked(id("sp.full")) {
            cx.msg(Msg::Nav(NavMsg::Go(Route::NowPlaying)));
            cx.msg(Msg::NowPlaying(now_playing::Msg::FullLyrics(true)));
        }
        out = out.child(section(&th, "Lyrics", None, false).child(block).child(link_el(
            ui,
            "sp.full",
            "View full lyrics",
        )));
    }

    // Up next takes the height that is left above the corner player; it is read from the last frame
    let list = id("sp.next");
    let upcoming = queue::upcoming(st);
    let free = ui.rect(list).map(|r| r.h - SECTION_HEAD);
    if free.is_none() {
        ui.keep_moving();
    }
    let fit = fit_rows(free.unwrap_or(0.0));
    let mut next = section(&th, "Up next", None, true).passive(list);
    if upcoming.is_empty() {
        next = next.child(text(
            "Nothing after this song.",
            TextStyle::albert(13.0, 400).color(ink2(&th)),
        ));
    }
    for (k, &qi) in upcoming.iter().take(fit).enumerate() {
        let Some(s) = st.player.queue.get(qi) else { continue };
        let rid = id_at("sp.row", k);
        if ui.clicked(rid) {
            cx.msg(Msg::Run(Box::new(Effect::Player(audio::Command::SkipTo(qi)))));
        }
        let hot = ui.hovered(rid);
        let art = div()
            .size(44.0, 44.0)
            .no_shrink()
            .child(cover(ui, s.thumbnail_url.as_deref(), 44.0, 7.0, false))
            .child_if(hot, || {
                div()
                    .absolute()
                    .inset(0.0)
                    .align_center()
                    .justify_center()
                    .radius(7.0)
                    .bg(Color::rgba8(0, 0, 0, 0.35))
                    .child(icon("play", 18.0, Color::rgba8(255, 255, 255, 1.0)))
            });
        let el = row()
            .h(ROW_H)
            .no_shrink()
            .w_full()
            .align_center()
            .gap(12.0)
            .radius(10.0)
            .cursor(Cursor::Pointer)
            .label(s.title.clone())
            .child(art)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(text(
                        s.title.clone(),
                        TextStyle::albert(14.5, 700).color(th.ink).lines(1),
                    ))
                    .child(text(
                        s.artist.clone(),
                        TextStyle::albert(12.5, 400).color(ink2(&th)).lines(1),
                    )),
            )
            .child(text(
                clock(u64::from(s.duration_sec) * 1000),
                TextStyle::albert(12.5, 400).color(ink2(&th)),
            ));
        next = next.child(press(ui, rid, el));
    }
    if ui.clicked(id("sp.queue")) {
        cx.msg(Msg::Shell(ShellMsg::OpenQueue));
    }
    out.child(next.child(link_el(ui, "sp.queue", "Open queue")))
}

/// A part of the panel: a hairline above, an uppercase kicker with its one action on the right. `grow`: takes the
/// height that is left.
fn section<'a>(th: &engine::Theme, title: &str, action: Option<El<'a>>, grow: bool) -> El<'a> {
    let kicker = text(
        title.to_uppercase(),
        TextStyle::albert(12.0, 600).tracking(2.0 / 12.0).color(th.ink(0.75)),
    );
    let head = row()
        .h(16.0)
        .no_shrink()
        .align_center()
        .child(div().grow(1.0).child(kicker))
        .child_opt(action);
    let s = col()
        .w_full()
        .margin(24.0, 0.0, 0.0, 0.0)
        .hairline(Side::Top, th.ink(0.08))
        .pad(18.0, 0.0, 0.0, 0.0)
        .child(head)
        .child(div().h(12.0).no_shrink());
    if grow { s.grow(1.0).min_h(0.0).clip() } else { s }
}

/// "View full lyrics ›", "Open queue ›": a section's way further, in the accent colour.
fn link_el<'a>(ui: &mut Ui, key: &str, label: &str) -> El<'a> {
    let th = *ui.theme();
    let el = row()
        .h(32.0)
        .no_shrink()
        .align_center()
        .pad(0.0, 8.0, 0.0, 8.0)
        .radius(8.0)
        .margin(8.0, 0.0, 0.0, -8.0)
        .cursor(Cursor::Pointer)
        .label(label.to_string())
        .child(text(
            format!("{label} ›"),
            TextStyle::albert(13.5, 700).color(th.accent).lines(1),
        ));
    press(ui, id(key), el)
}
