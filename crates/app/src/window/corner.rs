//! The round corner player (mockup `.corner`): the cover in a progress ring, the pill on hover or peek, and 07's tags.

use crate::pages::{corner_tags, song_cover};
use crate::widgets::cover;
use crate::{AppCx, AppState, Dialog, Effect, Msg, NavMsg, Route, ShellMsg};
use engine::widgets::press;
use engine::{
    Backdrop, Color, El, Motion, Rect, Role, Span, TextStyle, Ui, div, icon, id, id_at, paint, row, spans, sub,
};
use std::time::{Duration, Instant};

const RING: f32 = 76.0;
const SLOW_AFTER: Duration = Duration::from_secs(8);
const PEEK: Duration = Duration::from_secs(3);
/// What the pill says instead of the artist while a song takes long to load.
pub const SLOW_TEXT: &str = "Connection is slow";
const TAG_BG: Color = Color::rgba8(22, 23, 27, 0.85);

#[derive(Clone, Debug, PartialEq)]
pub enum CornerMsg {
    Open,
    Prev,
    Toggle,
    Next,
    /// Shows the pill for a while after the song changes.
    Peek(bool),
    /// A tag was clicked: the playing song's menu, at this point.
    OpenTag((f32, f32)),
}

/// How much of the ring is lit, 0..=1.
pub fn ring_fraction(pos_ms: u64, dur_ms: u64) -> f32 {
    if dur_ms == 0 {
        return 0.0;
    }
    (pos_ms as f32 / dur_ms as f32).clamp(0.0, 1.0)
}

/// Hidden with nothing to show, on Now playing (but not in Full lyrics) and while picking.
pub fn corner_visible(state: &AppState) -> bool {
    let on_np = *state.nav.current() == Route::NowPlaying && !state.pages.now_playing.full_lyrics;
    state.shown_song().is_some() && !on_np && !state.ui.picks.active
}

/// "Connection is slow" after 8 s of loading.
pub fn slow(loading_since: Option<Instant>, now: Instant) -> bool {
    loading_since.is_some_and(|s| now.saturating_duration_since(s) >= SLOW_AFTER)
}

/// 07's tags with their icon: the sleep tag comes first when the timer runs, the rest are speed.
pub fn shown_tags(cx: &AppCx) -> Vec<(&'static str, String)> {
    let sleeping = !matches!(cx.state.detail.sleep, audio::SleepState::Off);
    corner_tags(cx)
        .into_iter()
        .enumerate()
        .map(|(i, t)| (if i == 0 && sleeping { "moon" } else { "gauge" }, t))
        .collect()
}

pub(crate) fn update(state: &mut AppState, m: CornerMsg) -> Vec<Effect> {
    match m {
        CornerMsg::Open => crate::update(state, Msg::Nav(NavMsg::Go(Route::NowPlaying))),
        CornerMsg::Prev => vec![Effect::Player(audio::Command::Previous)],
        CornerMsg::Next => vec![Effect::Player(audio::Command::Next)],
        CornerMsg::Toggle if state.player.current().is_some() => {
            crate::update(state, Msg::Shell(ShellMsg::PlayClicked))
        }
        CornerMsg::Toggle => state.play_shown_cmd().map(Effect::Player).into_iter().collect(),
        CornerMsg::Peek(on) => {
            state.ui.corner_peek = on;
            // shortcut: a second song change within 3 s ends at the first one's timer, fine for a hint
            on.then(|| Effect::After(PEEK, Box::new(Msg::Corner(CornerMsg::Peek(false)))))
                .into_iter()
                .collect()
        }
        CornerMsg::OpenTag(at) => match state.shown_song() {
            Some((song, _)) => vec![Effect::Dialog(Dialog::SongMenu {
                song,
                extra: vec![],
                at,
            })],
            None => vec![],
        },
    }
}

fn round<'a>(ui: &mut Ui, cx: &mut AppCx, part: u64, glyph: &'static str, label: &'static str, m: CornerMsg) -> El<'a> {
    let th = *ui.theme();
    let bid = sub(id("corner.pill"), part);
    if ui.clicked(bid) {
        cx.msg(Msg::Corner(m));
    }
    let filled = part == 2;
    let el = row()
        .size(30.0, 30.0)
        .no_shrink()
        .align_center()
        .justify_center()
        .circle()
        .label(label)
        .child(icon(
            glyph,
            if filled { 12.0 } else { 14.0 },
            if filled { th.bg } else { th.ink(0.75) },
        ));
    if filled {
        el.id(bid).bg(th.ink).role(Role::Button)
    } else {
        press(ui, bid, el)
    }
}

pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx<'a, '_>) -> El<'a> {
    let state = cx.state;
    let th = *ui.theme();
    let reduce = cx.reduce_motion();
    let shown = ui.flag(id("corner.shown"), corner_visible(state), Motion::small(reduce));
    let Some((song, player)) = state.shown_song().filter(|_| shown > 0.0) else {
        return div();
    };
    let radio = audio::is_radio_id(&song.id.0);

    // peek when the song changes
    let last = ui.memory::<Option<String>>(id("corner.last"));
    if last.as_deref() != Some(song.id.0.as_str()) {
        let first = last.is_none();
        *last = Some(song.id.0.clone());
        if !first {
            cx.msg(Msg::Corner(CornerMsg::Peek(true)));
        }
    }
    let loading = state.detail.loading;
    let since = ui.memory::<Option<Instant>>(id("corner.loading"));
    *since = if loading {
        Some(since.unwrap_or_else(Instant::now))
    } else {
        None
    };
    let since = *since;
    let now = Instant::now();
    let is_slow = slow(since, now);
    if let Some(s) = since.filter(|_| !is_slow) {
        ui.wake_in((s + SLOW_AFTER).saturating_duration_since(now));
    }

    // the ring
    let ring_id = id("corner.ring");
    if ui.clicked(ring_id) {
        cx.msg(Msg::Corner(CornerMsg::Open));
    }
    // the last played song shown paused sits at its start
    let pos = if state.player.current().is_some() {
        state.position_ms
    } else {
        0
    };
    let part = ring_fraction(pos, player.duration_ms);
    let turn = if loading && !reduce {
        ui.keep_moving();
        ui.time().rem_euclid(1.0)
    } else {
        0.0
    };
    let (track, accent) = (th.ink(0.14), th.accent);
    let arc = paint(move |p, r| {
        let c = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        p.scene.arc(c, 36.0, 2.5, 0.0, 1.0, track);
        if loading {
            p.scene.arc(c, 36.0, 2.5, turn, turn + 0.25, accent);
        } else if !radio {
            p.scene.arc(c, 36.0, 2.5, 0.0, part, accent);
        }
    })
    .absolute()
    .inset(0.0);
    let art = if radio {
        song_cover(ui, &song, 62.0, 31.0)
    } else {
        cover(ui, song.thumbnail_url.as_deref(), 62.0, 31.0, false)
    };
    let ring = div()
        .id(ring_id)
        .size(RING, RING)
        .no_shrink()
        .role(Role::Button)
        .label("Open Now playing")
        .cursor(engine::Cursor::Pointer)
        .child(div().absolute().left(7.0).top(7.0).child(art))
        .child(arc);

    // the pill
    let wrap = id("corner");
    let open = ui.hovered(wrap) || state.ui.corner_peek;
    let t = ui.flag(sub(wrap, 1), open, Motion::enter(reduce));
    let pill = (t > 0.0).then(|| {
        let tail = if is_slow {
            SLOW_TEXT.to_string()
        } else if radio {
            state.detail.on_air.clone().unwrap_or_else(|| "Live radio".into())
        } else {
            song.artist.clone()
        };
        let words = spans(
            vec![
                Span::new(song.title.clone()),
                Span::new(format!(" · {tail}")).color(th.ink(0.5)).weight(500),
            ],
            TextStyle::albert(13.0, 600).color(th.ink),
        );
        let playing = player.playing || state.detail.wants_play;
        let mut pill = row()
            .align_center()
            .gap(10.0)
            .pad(8.0, 8.0, 8.0, 16.0)
            .radius(24.0)
            .bg(th.pop)
            .child(words);
        if !radio {
            pill = pill.child(round(ui, cx, 1, "prev", "Previous song", CornerMsg::Prev));
        }
        let (glyph, label) = if playing { ("pause", "Pause") } else { ("play", "Play") };
        pill = pill.child(round(ui, cx, 2, glyph, label, CornerMsg::Toggle));
        if !radio {
            pill = pill.child(round(ui, cx, 3, "next", "Next song", CornerMsg::Next));
        }
        // a click on the words, between the buttons or in the gap to the ring stops here, not on the page behind
        row()
            .id(sub(wrap, 2))
            .pad(0.0, 14.0, 0.0, 0.0)
            .child(pill)
            .group_opacity(t)
            .translate(8.0 * (1.0 - t), 0.0)
    });

    // 07's tags, left of the ring; they give way to the pill
    let mut tags = row().absolute().right(110.0).bottom(46.0).gap(8.0);
    for (i, (glyph, words)) in shown_tags(cx).into_iter().enumerate() {
        let tid = id_at("corner.tag", i);
        if ui.clicked(tid) {
            let at = ui.rect(tid).map_or((0.0, 0.0), |r: Rect| (r.x, r.y));
            cx.msg(Msg::Corner(CornerMsg::OpenTag(at)));
        }
        tags = tags.child(
            row()
                .id(tid)
                .align_center()
                .gap(6.0)
                .pad(5.0, 10.0, 5.0, 10.0)
                .radius(13.0)
                .bg(TAG_BG)
                .backdrop(Backdrop::blur(Rect::default(), 10.0))
                .border(1.0, th.ink(0.10))
                .role(Role::Button)
                .label(words.clone())
                .cursor(engine::Cursor::Pointer)
                .child(icon(glyph, 13.0, th.accent))
                .child(engine::text(words, TextStyle::albert(12.0, 600).color(th.ink(0.75)))),
        );
    }

    let corner = row()
        .passive(wrap)
        .absolute()
        .right(28.0)
        .bottom(26.0)
        .align_center()
        .child_opt(pill)
        .child(ring);
    div()
        .absolute()
        .inset(0.0)
        .z(6)
        .group_opacity(shown)
        .child(tags.group_opacity(1.0 - t))
        .child(corner)
}
