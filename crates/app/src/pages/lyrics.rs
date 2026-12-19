//! Lyrics state, the Lyrics button's menu (source and timing), and the lyrics themselves in Now playing's column and
//! in Full lyrics.

use crate::pages::lyrics_motion::{
    CHAIN_LINES, SCROLL_DELAY_MS, STAGGER_MS, TRAVEL_MS, blur_px, chain_delay_ms, chains, focus_position, focus_scale,
    line_light, lit_alpha, rise_fraction, sweep_fraction, unlit_alpha, whole_words, word_offsets,
};
use crate::{AppCx, AppState, Effect, Load, LoadKey, LoadValue, Msg as AppMsg, Pref, Services};
use engine::{
    Align, Anchor, Color, Curve, El, Glow, Id, Overlay, Painter, Rect, Role, TextStyle, Ui, col, div, icon, id, paint,
    row, sub, text,
};
use model::SongId;
use sources::{LyricLine, LyricWord, Lyrics, LyricsKind};
use std::cell::RefCell;
use std::time::{Duration, Instant};

pub const SHIFT_MAX: i32 = 5000;
pub const SHIFT_STEP: i32 = 100;

#[derive(Clone, Debug, PartialEq)]
pub enum LyricsState {
    Loading,
    None,
    Failed,
    Found(Lyrics),
}

/// What the page keeps: the lyrics on show, which loads were asked for, the menu and each source's answer.
#[derive(Debug, Default)]
pub struct LyricsPage {
    shown: Option<(LoadKey, LyricsState)>,
    asked: RefCell<Vec<LoadKey>>,
    /// The song the menu is open for.
    menu: Option<SongId>,
    answers: Vec<(String, Result<Option<LyricsKind>, ()>)>,
}

impl LyricsPage {
    /// True the first time `key` is asked for.
    fn ask(&self, key: &LoadKey) -> bool {
        let mut a = self.asked.borrow_mut();
        let new = !a.contains(key);
        if new {
            a.push(key.clone());
        }
        new
    }

    pub fn menu_open_for(&self) -> Option<&SongId> {
        self.menu.as_ref()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    OpenMenu,
    CloseMenu,
    /// `None`: Automatic.
    Pick(Option<String>),
    /// Positive moves the lyrics earlier.
    Nudge(i32),
    ResetShift,
    SourceAnswer(String, Result<Option<LyricsKind>, ()>),
    /// The answer to a lyrics load is in `Loaded`: put it on show.
    Settle(LoadKey),
}

pub fn nudge_shift(ms: i32, by: i32) -> i32 {
    (ms + by).clamp(-SHIFT_MAX, SHIFT_MAX)
}

pub fn shift_label(ms: i32, full: bool) -> String {
    if ms == 0 {
        return if full { "Lyrics on time" } else { "On time" }.into();
    }
    let way = if ms > 0 { "earlier" } else { "later" };
    let by = format!("{:.1} s {way}", ms.abs() as f32 / 1000.0);
    if full { format!("Lyrics {by}") } else { by }
}

pub fn source_note(answer: Option<Result<Option<LyricsKind>, ()>>) -> &'static str {
    match answer {
        None => "Checking…",
        Some(Err(())) | Some(Ok(None)) => "Nothing for this song",
        Some(Ok(Some(LyricsKind::Word))) => "Word by word",
        Some(Ok(Some(LyricsKind::Line))) => "Line by line",
        Some(Ok(Some(LyricsKind::Plain))) => "Plain text",
    }
}

pub fn shift_of(state: &AppState, song: &SongId) -> i32 {
    state.data.settings.lyrics_shifts.get(&song.0).copied().unwrap_or(0)
}

fn pick_of(state: &AppState, song: &SongId) -> Option<String> {
    state.data.settings.lyrics_picks.get(&song.0).cloned()
}

/// The lyrics of `song` for the pick kept for it. Asks for them once; while a new pick loads, the old lyrics of the
/// same song stay up. A station has none.
pub fn lyrics_for<'a>(cx: &mut AppCx<'a, '_>, song: &SongId) -> &'a LyricsState {
    static LOADING: LyricsState = LyricsState::Loading;
    static NONE: LyricsState = LyricsState::None;
    let state: &'a AppState = cx.state;
    if audio::is_radio_id(&song.0) {
        return &NONE;
    }
    let page = &state.pages.lyrics;
    let key = LoadKey::Lyrics {
        song: song.clone(),
        pick: pick_of(state, song),
    };
    if let Some((k, l)) = &page.shown
        && *k == key
    {
        return l;
    }
    match state.loaded.get(&key) {
        Load::Missing => {
            if page.ask(&key) {
                cx.msg(AppMsg::Run(Box::new(Effect::Load(key))));
            }
        }
        Load::Ready(_) | Load::Failed(_) => cx.msg(AppMsg::Lyrics(Msg::Settle(key))),
        Load::Loading => {}
    }
    match &page.shown {
        Some((LoadKey::Lyrics { song: s, .. }, l)) if s == song => l,
        _ => &LOADING,
    }
}

pub(crate) fn update(state: &mut AppState, m: Msg) -> Vec<Effect> {
    let song = state.shown_song().map(|(s, _)| s.id);
    match m {
        Msg::OpenMenu => {
            let page = &mut state.pages.lyrics;
            page.menu = song;
            page.answers.clear();
            page.asked
                .borrow_mut()
                .retain(|k| !matches!(k, LoadKey::LyricsFrom { .. }));
        }
        Msg::CloseMenu => state.pages.lyrics.menu = None,
        Msg::SourceAnswer(source, a) => {
            let answers = &mut state.pages.lyrics.answers;
            answers.retain(|(s, _)| *s != source);
            answers.push((source, a));
        }
        Msg::Settle(key) => {
            let shown = match state.loaded.get(&key) {
                Load::Ready(LoadValue::Lyrics(Some(l))) => LyricsState::Found(l.clone()),
                Load::Ready(_) => LyricsState::None,
                Load::Failed(_) => LyricsState::Failed,
                _ => return vec![],
            };
            state.pages.lyrics.shown = Some((key, shown));
        }
        Msg::Pick(pick) => {
            let Some(song) = song else { return vec![] };
            let picks = &mut state.data.settings.lyrics_picks;
            match &pick {
                Some(p) => picks.insert(song.0.clone(), p.clone()),
                None => picks.remove(&song.0),
            };
            let key = LoadKey::Lyrics {
                song: song.clone(),
                pick: pick.clone(),
            };
            let mut out = vec![Effect::Pref(Pref::LyricsPick(song, pick))];
            if state.loaded.start(&key) {
                out.push(Effect::Load(key));
            }
            return out;
        }
        Msg::Nudge(by) => {
            let Some(song) = song else { return vec![] };
            let ms = nudge_shift(shift_of(state, &song), by);
            return set_shift(state, song, ms);
        }
        Msg::ResetShift => {
            let Some(song) = song else { return vec![] };
            return set_shift(state, song, 0);
        }
    }
    vec![]
}

fn set_shift(state: &mut AppState, song: SongId, ms: i32) -> Vec<Effect> {
    let shifts = &mut state.data.settings.lyrics_shifts;
    if ms == 0 {
        shifts.remove(&song.0);
    } else {
        shifts.insert(song.0.clone(), ms);
    }
    vec![Effect::Pref(Pref::LyricsShift(song, ms))]
}

/// The runner of the two lyrics loads; the answer comes back as a message.
pub(crate) fn run_load(s: &Services, key: LoadKey) {
    let (song_id, pick, source) = match &key {
        LoadKey::Lyrics { song, pick } => (song.clone(), pick.clone(), None),
        LoadKey::LyricsFrom { song, source } => (song.clone(), None, Some(source.clone())),
        _ => return,
    };
    let (lyrics, post, rt) = (s.lyrics.clone(), s.post.clone(), s.rt.clone());
    let from_player = s.player.state.borrow().current().filter(|c| c.id == song_id).cloned();
    let db = s.store.db.clone();
    rt.spawn(async move {
        let song = match from_player {
            Some(song) => Some(song),
            None => tokio::task::spawn_blocking(move || db.song(&song_id.0).ok().flatten())
                .await
                .ok()
                .flatten(),
        };
        let Some(song) = song else {
            post.send(AppMsg::Loaded(key, Ok(LoadValue::Lyrics(None))));
            return;
        };
        match source {
            Some(source) => {
                let kind = lyrics.from_source(&song, &source).await.map(|l| l.kind());
                post.send(AppMsg::Lyrics(Msg::SourceAnswer(source, Ok(kind))));
            }
            None => {
                let got = lyrics.get(&song, pick.as_deref()).await;
                post.send(AppMsg::Loaded(
                    key,
                    got.map(LoadValue::Lyrics).map_err(|e| e.to_string()),
                ));
            }
        }
    });
}

fn lid(part: u64) -> engine::Id {
    sub(id("lyb.menu"), part)
}

/// The Lyrics button's menu, above `button`, while it is open for the song on show.
pub fn menu(ui: &mut Ui, cx: &mut AppCx, button: Rect, song: &SongId) {
    let state = cx.state;
    if state.pages.lyrics.menu.as_ref() != Some(song) {
        return;
    }
    let th = *ui.theme();
    let oid = lid(0);
    if ui.dismissed(oid) {
        cx.msg(AppMsg::Lyrics(Msg::CloseMenu));
    }
    let found = lyrics_for(cx, song);
    let sources = cx.lyrics.enabled_sources();
    for name in &sources {
        let key = LoadKey::LyricsFrom {
            song: song.clone(),
            source: name.to_string(),
        };
        if matches!(found, LyricsState::Found(_) | LyricsState::None) && state.pages.lyrics.ask(&key) {
            cx.msg(AppMsg::Run(Box::new(Effect::Load(key))));
        }
    }
    let pick = pick_of(state, song);
    let ms = shift_of(state, song);
    let send = |ui: &mut Ui, cx: &mut AppCx, part, m: Msg| {
        if ui.clicked(lid(part)) {
            cx.msg(AppMsg::Lyrics(m));
        }
    };
    let head =
        |s: &str| text(s.to_string(), TextStyle::albert(12.0, 400).color(th.ink(0.45))).pad(6.0, 10.0, 4.0, 10.0);
    let choice = |ui: &mut Ui, part: u64, name: &str, note: &str, chosen: bool, live: bool| {
        let hot = live && ui.hovered(lid(part));
        let ink = if chosen {
            th.accent
        } else if live {
            th.ink(0.85)
        } else {
            th.ink(0.35)
        };
        row()
            .id(lid(part))
            .gap(8.0)
            .align_center()
            .pad(8.0, 10.0, 8.0, 10.0)
            .radius(8.0)
            .bg(th.ink(if hot { 0.07 } else { 0.0 }))
            .role(Role::MenuItem)
            .label(name.to_string())
            .child(text(name.to_string(), TextStyle::albert(14.0, 400).color(ink).lines(1)))
            .child(
                text(
                    note.to_string(),
                    TextStyle::albert(12.0, 400).color(th.ink(0.4)).lines(1),
                )
                .ml_auto(),
            )
            .child_opt(chosen.then(|| icon("check", 15.0, th.accent)))
    };
    send(ui, cx, 1, Msg::Pick(None));
    let mut items = vec![
        head("Lyrics from"),
        choice(ui, 1, "Automatic", "The best match", pick.is_none(), true),
    ];
    for (i, name) in sources.iter().enumerate() {
        let part = 10 + i as u64;
        let answer = state
            .pages
            .lyrics
            .answers
            .iter()
            .find(|(s, _)| s == name)
            .map(|(_, a)| *a);
        let note = source_note(answer);
        let live = note != source_note(Some(Ok(None)));
        if live && ui.clicked(lid(part)) {
            cx.msg(AppMsg::Lyrics(Msg::Pick(Some(name.to_string()))));
        }
        items.push(choice(ui, part, name, note, pick.as_deref() == Some(name), live));
    }
    if matches!(found, LyricsState::Found(Lyrics::Timed { .. })) {
        send(ui, cx, 2, Msg::Nudge(SHIFT_STEP));
        send(ui, cx, 3, Msg::ResetShift);
        send(ui, cx, 4, Msg::Nudge(-SHIFT_STEP));
        let step = |ui: &mut Ui, part, glyph: &str, tip: &'static str| {
            let hot = ui.hovered(lid(part));
            row()
                .id(lid(part))
                .size(28.0, 28.0)
                .circle()
                .align_center()
                .justify_center()
                .bg(th.ink(if hot { 0.08 } else { 0.0 }))
                .role(Role::Button)
                .label(tip)
                .tooltip(tip, None, engine::Side::Top)
                .child(text(
                    glyph.to_string(),
                    TextStyle::albert(16.0, 500).color(th.ink(0.85)),
                ))
        };
        let label_ink = if ms != 0 { th.accent } else { th.ink(0.85) };
        items.push(div().h(1.0).bg(th.ink(0.08)).margin(5.0, 8.0, 5.0, 8.0));
        items.push(head("Timing"));
        items.push(
            row()
                .align_center()
                .justify_between()
                .pad(2.0, 4.0, 4.0, 4.0)
                .child(step(ui, 2, "−", "Lyrics earlier"))
                .child(
                    row()
                        .id(lid(3))
                        .grow(1.0)
                        .justify_center()
                        .role(Role::Button)
                        .cursor(engine::Cursor::Pointer)
                        .tooltip("Click to reset", None, engine::Side::Top)
                        .child(text(
                            shift_label(ms, false),
                            TextStyle::albert(14.0, 400).color(label_ink),
                        )),
                )
                .child(step(ui, 4, "+", "Lyrics later")),
        );
    }
    let el = engine::widgets::menu_panel(ui, oid, 250.0, items);
    ui.overlay(Overlay {
        id: oid,
        anchor: Anchor::Above(button),
        modal: true,
        veil: false,
        el,
    });
}

// ---- following the song ----

/// How long reading by hand holds the page.
const MANUAL: Duration = Duration::from_secs(3);
/// The lyrics never run further than this past the last real position.
const SMOOTH_AHEAD_MS: i64 = 600;
/// Further than this from the real position is a seek: the clock goes straight there.
const SMOOTH_SNAP_MS: f64 = 400.0;
/// The sung line's glow: soft and faint, on lit text only (unlit text is drawn at 78% and stays under the threshold).
const GLOW_RADIUS: f32 = 10.0;
const GLOW_STRENGTH: f32 = 0.45;
const GLOW_THRESHOLD: f32 = 0.9;
/// Smaller differences are made up over about this long, so the clock never stalls or skips.
const SMOOTH_CATCH_MS: f64 = 250.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FollowMove {
    /// The line moved on by this many (a few) lines: every line travels home in a wave.
    Chain(i32),
    /// Back to the sung line after reading by hand.
    Glide,
    Jump,
    Stay,
}

/// A page move waiting for its 100 ms.
#[derive(Clone, Copy, Debug)]
pub struct Due {
    pub at: Instant,
    pub mv: FollowMove,
    pub prev: i32,
    pub to: i32,
}

/// A wave of lines travelling home: each started `delta` px off its place.
#[derive(Clone, Copy, Debug)]
pub struct Wave {
    pub at: Instant,
    pub delta: f32,
    pub prev: i32,
    pub to: i32,
}

#[derive(Clone, Debug)]
pub struct LyricsFollow {
    /// The line the page last moved to (-1: none yet).
    pub last: i32,
    /// The reader scrolled away, so the next move glides back.
    pub away: bool,
    pub manual_until: Option<Instant>,
    /// The position the lyrics read, before the song's shift.
    pub smooth: f64,
    /// When the clock last moved; none until the first frame.
    pub frame_at: Option<Instant>,
    pub raw_ms: u64,
    pub raw_at: Instant,
    pub due: Option<Due>,
    pub wave: Option<Wave>,
    pub clicked_at: Option<Instant>,
    pub song: Option<SongId>,
}

impl Default for LyricsFollow {
    fn default() -> Self {
        LyricsFollow {
            last: -1,
            away: false,
            manual_until: None,
            smooth: 0.0,
            frame_at: None,
            raw_ms: 0,
            raw_at: Instant::now(),
            due: None,
            wave: None,
            clicked_at: None,
            song: None,
        }
    }
}

/// The position the lyrics read: while playing, a clock that runs with the frames and drifts toward the player's
/// position (which comes four times a second, a little early or late) instead of stopping or skipping to meet it. A
/// seek, or a gap of more than 400 ms, goes straight there. Paused, it is the real one.
pub fn smooth_position(f: &mut LyricsFollow, raw: u64, playing: bool, now: Instant) -> i64 {
    if raw != f.raw_ms {
        f.raw_ms = raw;
        f.raw_at = now;
    }
    let ahead = now.saturating_duration_since(f.raw_at).as_millis() as i64;
    let real = (raw as i64 + if playing { ahead.min(SMOOTH_AHEAD_MS) } else { 0 }) as f64;
    let dt = f
        .frame_at
        .map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f64() * 1000.0);
    let first = f.frame_at.is_none();
    f.frame_at = Some(now);
    let guess = f.smooth + if playing { dt } else { 0.0 };
    let err = real - guess;
    f.smooth = if first || !playing || err.abs() > SMOOTH_SNAP_MS {
        real
    } else {
        (guess + err * (1.0 - (-dt / SMOOTH_CATCH_MS).exp())).max(f.smooth)
    };
    f.smooth.round() as i64
}

/// The reader used the wheel, dragged or pressed: the page waits 3 s after the last one.
pub fn note_manual(f: &mut LyricsFollow, now: Instant) {
    f.manual_until = Some(now + MANUAL);
    f.away = true;
}

pub fn manual(f: &LyricsFollow, now: Instant) -> bool {
    f.manual_until.is_some_and(|t| now < t)
}

/// What the page does now that the sung line is `target`.
pub fn follow_step(f: &mut LyricsFollow, target: i32) -> FollowMove {
    let prev = std::mem::replace(&mut f.last, target);
    if std::mem::take(&mut f.away) {
        FollowMove::Glide
    } else if target == prev {
        FollowMove::Stay
    } else if chains(prev, target) {
        FollowMove::Chain(target - prev)
    } else {
        FollowMove::Jump
    }
}

// ---- drawing ----

/// One of the two sizes the lyrics are set in.
#[derive(Clone, Copy)]
struct Setting {
    full: bool,
    size: f32,
    height: f32,
    gap: f32,
    /// How far down the column the sung line rests.
    rest: f32,
}

const COLUMN: Setting = Setting {
    full: false,
    size: 34.0,
    height: 1.28,
    gap: 24.0,
    rest: 0.30,
};
const FULL: Setting = Setting {
    full: true,
    size: 44.0,
    height: 1.3,
    gap: 26.0,
    rest: 0.27,
};

fn line_id(scroll: Id, i: usize) -> Id {
    sub(scroll, i as u64 + 1)
}

fn line_style(s: Setting) -> TextStyle {
    TextStyle::manrope(s.size, 700).line_height(s.height).tracking(-0.02)
}

fn word_of(offsets: &[usize], start: usize) -> usize {
    offsets
        .partition_point(|o| *o <= start)
        .saturating_sub(1)
        .min(offsets.len().saturating_sub(2))
}

struct Draw<'a> {
    shown: &'a str,
    line: &'a LyricLine,
    style: TextStyle,
    pos: i64,
    d: f32,
    near: bool,
    past: bool,
}

/// One line, drawn by hand: whole-line light, or the word sweep on a line with word times.
fn draw_line(p: &mut Painter, r: Rect, a: &Draw) {
    let rtl = p.text.is_rtl(a.shown);
    let mut style = a.style.clone();
    style.max_width = Some(r.w);
    if rtl {
        style.align = Align::Right;
    }
    let (unlit, lit) = (p.theme.ink(unlit_alpha(a.d)), p.theme.ink(lit_alpha(a.d)));
    let offsets = (a.near && !rtl && a.shown == a.line.text)
        .then(|| word_offsets(a.line))
        .flatten()
        .filter(|_| {
            let end = a.line.words.iter().map(|w| w.end_ms.max(w.start_ms)).max().unwrap_or(0);
            a.pos < end + crate::pages::lyrics_motion::SETTLE_MS
        });
    let Some(offsets) = offsets else {
        let k = if a.near {
            line_light(a.pos, a.line)
        } else if a.past {
            1.0
        } else {
            0.0
        };
        let alpha = unlit_alpha(a.d) + (lit_alpha(a.d) - unlit_alpha(a.d)) * k;
        let style = style.color(p.theme.ink(alpha));
        p.scene.text(p.text, a.shown, r.x, r.y, &style);
        return;
    };
    // each word's box, from its first glyph to the end of its last
    let laid = p.text.layout(a.shown, &style, 1.0);
    let mut boxes = vec![(f32::MAX, f32::MIN); a.line.words.len()];
    for g in &laid.glyphs {
        let b = &mut boxes[word_of(&offsets, g.start)];
        b.0 = b.0.min(g.left);
        b.1 = b.1.max(g.left + g.advance);
    }
    let whole = whole_words(&a.line.words);
    let (pos, words) = (a.pos, &a.line.words);
    let style = style.color(unlit);
    p.scene.text_glyphs(p.text, a.shown, r.x, r.y, &style, |g| {
        let k = word_of(&offsets, g.start);
        let word = &words[k];
        let span = &whole[k];
        let (first, last) = (&words[*span.start()], &words[*span.end()]);
        let together = LyricWord {
            start_ms: first.start_ms,
            end_ms: last.end_ms,
            text: String::new(),
        };
        let mut look = engine::gfx::GlyphLook::plain(unlit);
        look.dy = -2.5 * rise_fraction(pos, &together);
        let done = sweep_fraction(pos, word);
        if done >= 1.0 {
            look.color = lit;
        } else if done > 0.0 {
            // the lit part runs behind a soft 8 px edge
            let (l, rr) = boxes[k];
            let from = l + done * (rr - l + 8.0) - 8.0;
            look.sweep = Some((from, from + 8.0, unlit));
            look.color = lit;
        }
        look
    });
}

fn ease() -> Curve {
    Curve::Bezier(0.42, 0.0, 0.58, 1.0)
}

/// The lines that are timed, set in a scrolling column that follows the song.
fn timed<'a>(
    ui: &mut Ui,
    cx: &mut AppCx<'a, '_>,
    song: &SongId,
    lines: &'a [LyricLine],
    w: f32,
    h: f32,
    set: Setting,
) -> El<'a> {
    let state: &'a AppState = cx.state;
    let sid = id(if set.full { "lyr.scroll.full" } else { "lyr.scroll" });
    let reduce = cx.reduce_motion();
    let now = Instant::now();
    let shift = i64::from(shift_of(state, song));
    let mut f = std::mem::take(ui.memory::<LyricsFollow>(sid));
    if f.song.as_ref() != Some(song) {
        f = LyricsFollow {
            song: Some(song.clone()),
            ..Default::default()
        };
    }
    let pos = smooth_position(&mut f, state.song_ms(), state.player.playing, now) + shift;
    let starts: Vec<i64> = lines.iter().map(|l| l.at_ms).collect();
    let target = starts.partition_point(|s| *s <= pos) as i32 - 1;
    let n = lines.len();

    // reading by hand: the wheel, a drag or a press on the column
    let since_click = f
        .clicked_at
        .map_or(3.0, |c| now.saturating_duration_since(c).as_secs_f32().min(3.0));
    let pressed = ui.pressed(sid) || (0..n).any(|i| ui.pressed(line_id(sid, i)));
    let scrolled = ui.scrolled_recently(sid, since_click);
    if scrolled || pressed {
        note_manual(&mut f, now);
        f.due = None;
        f.wave = None;
    }
    let by_hand = manual(&f, now);
    // only a scroll or a press clears the blur; a resting pointer does not
    let reading = by_hand || ui.scrolled_recently(sid, 3.0);

    // where each line rests: the page scrolls to the sum of what is above it
    let est = set.size * set.height;
    let heights: Vec<f32> = (0..n).map(|i| ui.rect(line_id(sid, i)).map_or(est, |r| r.h)).collect();
    let rest_at = |i: i32| -> f32 { (0..i.max(0) as usize).map(|j| heights[j] + set.gap).sum() };

    if !by_hand {
        let prev = f.last;
        match follow_step(&mut f, target) {
            FollowMove::Stay => {}
            mv @ FollowMove::Chain(_) if !reduce => {
                f.due = Some(Due {
                    at: now + Duration::from_millis(SCROLL_DELAY_MS as u64),
                    mv,
                    prev,
                    to: target,
                });
            }
            mv => {
                f.due = Some(Due {
                    at: now,
                    mv,
                    prev,
                    to: target,
                })
            }
        }
    }
    if let Some(due) = f.due {
        let placed = due.to < 0 || ui.rect(line_id(sid, due.to as usize)).is_some();
        if now >= due.at && placed {
            f.due = None;
            let y = rest_at(due.to);
            match due.mv {
                FollowMove::Chain(_) => {
                    ui.scroll_to(sid, y, false);
                    if !reduce {
                        f.wave = Some(Wave {
                            at: now,
                            delta: y - rest_at(due.prev),
                            prev: due.prev,
                            to: due.to,
                        });
                    }
                }
                FollowMove::Glide => ui.scroll_to(sid, y, !reduce),
                _ => ui.scroll_to(sid, y, false),
            }
        } else {
            ui.keep_moving();
        }
    }
    let wave_ms = |i: i32, f: &mut LyricsFollow| -> f32 {
        let Some(wv) = f.wave else { return 0.0 };
        let t = now.saturating_duration_since(wv.at).as_millis() as i64;
        let x = (t - chain_delay_ms(i, wv.prev, wv.to)) as f32 / TRAVEL_MS as f32;
        wv.delta * (1.0 - ease().at(x))
    };
    if let Some(wv) = f.wave {
        let over = now.saturating_duration_since(wv.at).as_millis() as i64 > TRAVEL_MS + CHAIN_LINES * STAGGER_MS;
        if over {
            f.wave = None;
        } else {
            ui.keep_moving();
        }
    }
    if state.player.playing && n > 0 {
        ui.keep_moving();
    }

    let focus = if reduce {
        target as f32
    } else {
        focus_position(&starts, pos)
    };
    let mut inner = col()
        .gap(set.gap)
        .pad(set.rest * h, w * 0.09, (1.0 - set.rest) * h, 0.0);
    let style = line_style(set);
    for (i, line) in lines.iter().enumerate() {
        let lid = line_id(sid, i);
        if ui.clicked(lid) {
            // seeks count from the trim's start
            let ms = ((line.at_ms - shift).max(0) as u64).saturating_sub(cx.state.trim_start_ms());
            cx.msg(crate::Msg::NowPlaying(crate::pages::now_playing::Msg::Seek(ms)));
            f.manual_until = None;
            f.clicked_at = Some(now);
            f.wave = None;
        }
        let raw_d = i as f32 - focus;
        let d = if reading { raw_d.clamp(-1.0, 1.0) } else { raw_d };
        let shown = if line.text.trim().is_empty() {
            "♪"
        } else {
            line.text.as_str()
        };
        let draw = Draw {
            shown,
            line,
            style: style.clone(),
            pos,
            d,
            near: raw_d.abs() <= 2.0,
            past: raw_d < 0.0,
        };
        let sizing = text(shown, style.clone().color(ui.theme().ink(0.0)));
        let blur = if reading { 0.0 } else { blur_px(d) };
        let mut el = div()
            .w_full()
            .scale(focus_scale(d))
            .pivot(0.0, 0.5)
            .translate(0.0, wave_ms(i as i32, &mut f))
            .child(sizing)
            .child(paint(move |p, r| draw_line(p, r, &draw)).absolute().inset(0.0));
        if blur > 0.05 {
            el = el.blur(blur);
        }
        // a soft glow on what is lit in the sung line: only full-bright text passes the bloom's threshold
        let glow = 1.0 - raw_d.abs().min(1.0);
        if glow > 0.02 {
            el = el.glow(Glow {
                strength: GLOW_STRENGTH * glow,
                ..Glow::bloom(GLOW_RADIUS, GLOW_THRESHOLD)
            });
        }
        inner = inner.child(
            div()
                .id(lid)
                .w_full()
                .cursor(engine::Cursor::Pointer)
                .role(Role::Button)
                .label(shown)
                .child(el),
        );
    }
    *ui.memory::<LyricsFollow>(sid) = f;
    col().id(sid).scroll_y(sid).no_scrollbar().w(w).h(h).child(inner)
}

/// Lyrics without times: "Not timed", then the lines, scrolling.
fn plain<'a>(ui: &mut Ui, lines: &'a [String], w: f32, h: f32, full: bool) -> El<'a> {
    let th = *ui.theme();
    let size = if full { 34.0 } else { 30.0 };
    let mut inner = col()
        .gap(16.0)
        .pad(0.0, 24.0, 40.0, 0.0)
        .child(text("Not timed", TextStyle::albert(12.0, 400).color(th.ink(0.6))));
    for l in lines {
        inner = inner.child(text(
            l.as_str(),
            TextStyle::manrope(size, 700)
                .line_height(1.28)
                .tracking(-0.02)
                .color(th.ink(0.85)),
        ));
    }
    let sid = id(if full { "lyr.plain.full" } else { "lyr.plain" });
    col().id(sid).scroll_y(sid).no_scrollbar().w(w).h(h).child(inner)
}

fn message<'a>(ui: &Ui, s: &'static str, alpha: f32, w: f32, h: f32) -> El<'a> {
    let th = ui.theme();
    div()
        .w(w)
        .h(h)
        .child(text(s, TextStyle::albert(15.0, 400).color(th.ink(alpha))))
}

fn body<'a>(ui: &mut Ui, cx: &mut AppCx<'a, '_>, song: &SongId, w: f32, h: f32, set: Setting) -> El<'a> {
    match lyrics_for(cx, song) {
        LyricsState::Loading => message(ui, "Looking for lyrics…", 0.6, w, h),
        LyricsState::None => message(ui, "No lyrics for this song", 0.4, w, h),
        LyricsState::Failed => message(ui, "Couldn't load lyrics. Check your connection.", 0.6, w, h),
        LyricsState::Found(Lyrics::Timed { lines, .. }) => timed(ui, cx, song, lines, w, h, set),
        LyricsState::Found(Lyrics::Plain(lines)) => plain(ui, lines, w, h, set.full),
    }
}

/// Now playing's right column: the lyrics of the song on show, `w` by `h`.
pub fn view_column<'a>(ui: &mut Ui, cx: &mut AppCx<'a, '_>, w: f32, h: f32) -> El<'a> {
    let Some((song, _)) = cx.state.shown_song() else {
        return div().w(w).h(h);
    };
    body(ui, cx, &song.id, w, h, COLUMN)
}

/// Full lyrics (mockup `.np.full`): the song and its lyrics across the window, over the page's cover wash.
pub fn view_full<'a>(ui: &mut Ui, cx: &mut AppCx<'a, '_>) -> El<'a> {
    let th = *ui.theme();
    let (win_w, win_h) = cx.win.as_ref().map_or((1280.0, 800.0), |w| w.size());
    let layer = div().absolute().inset(0.0);
    let Some((song, _)) = cx.state.shown_song() else {
        return layer;
    };
    let st = cx.state;

    let back = id("lyr.back");
    if ui.clicked(back) {
        cx.msg(AppMsg::NowPlaying(crate::pages::now_playing::Msg::FullLyrics(false)));
    }
    let c = th.ink(if ui.hovered(back) { 1.0 } else { 0.6 });
    let back_el = row()
        .id(back)
        .absolute()
        .left(120.0)
        .top(62.0)
        .align_center()
        .gap(8.0)
        .role(Role::Button)
        .label("Now playing")
        .cursor(engine::Cursor::Pointer)
        .child(icon("back", 16.0, c))
        .child(text("Now playing", TextStyle::albert(13.0, 400).color(c)));

    let found = lyrics_for(cx, &song.id);
    let name = match found {
        LyricsState::Found(Lyrics::Timed { from, .. }) => from.clone(),
        _ => pick_of(st, &song.id).unwrap_or_else(|| "Automatic".into()),
    };
    let src = id("lyr.source");
    if ui.clicked(src) {
        cx.msg(AppMsg::Lyrics(Msg::OpenMenu));
    }
    if let Some(r) = ui.rect(src) {
        menu(ui, cx, r, &song.id);
    }
    let hot = |ui: &Ui, i: Id| th.ink(if ui.hovered(i) { 1.0 } else { 0.6 });
    let sc = hot(ui, src);
    let source = row()
        .id(src)
        .align_center()
        .gap(6.0)
        .role(Role::Button)
        .label("Lyrics from")
        .cursor(engine::Cursor::Pointer)
        .child(text("Lyrics from", TextStyle::albert(13.0, 400).color(sc)))
        .child(text(name, TextStyle::albert(13.0, 400).color(sc)).margin(0.0, 0.0, 0.0, -2.0))
        .child(icon("chevron-down", 14.0, sc));

    let mut tools = row().align_center().gap(28.0).ml_auto().child(source);
    if matches!(found, LyricsState::Found(Lyrics::Timed { .. })) {
        let ms = shift_of(st, &song.id);
        let step = |ui: &mut Ui, cx: &mut AppCx, part: u64, glyph: &'static str, tip: &'static str, by: i32| {
            let i = sub(id("lyr.shift"), part);
            if ui.clicked(i) {
                cx.msg(AppMsg::Lyrics(Msg::Nudge(by)));
            }
            let hover = ui.hovered(i);
            row()
                .id(i)
                .size(30.0, 30.0)
                .circle()
                .align_center()
                .justify_center()
                .bg(th.ink(if hover { 0.08 } else { 0.0 }))
                .role(Role::Button)
                .label(tip)
                .cursor(engine::Cursor::Pointer)
                .child(text(
                    glyph,
                    TextStyle::albert(17.0, 500).color(th.ink(if hover { 1.0 } else { 0.6 })),
                ))
        };
        let reset = id("lyr.shift.label");
        if ui.clicked(reset) {
            cx.msg(AppMsg::Lyrics(Msg::ResetShift));
        }
        let timing = row()
            .align_center()
            .gap(4.0)
            .child(step(ui, cx, 0, "−", "Lyrics earlier", SHIFT_STEP))
            .child(
                row()
                    .id(reset)
                    .min_w(118.0)
                    .justify_center()
                    .role(Role::Button)
                    .cursor(engine::Cursor::Pointer)
                    .child(text(
                        shift_label(ms, true),
                        TextStyle::albert(13.0, 400).color(th.ink(0.85)),
                    )),
            )
            .child(step(ui, cx, 1, "+", "Lyrics later", -SHIFT_STEP));
        tools = tools.child(timing);
    }
    let head = row()
        .absolute()
        .left(120.0)
        .right(120.0)
        .top(108.0)
        .align_center()
        .gap(16.0)
        .child(crate::widgets::cover(
            ui,
            song.thumbnail_url.as_deref(),
            56.0,
            6.0,
            false,
        ))
        .child(
            col()
                .child(text(
                    song.title.clone(),
                    TextStyle::manrope(22.0, 700)
                        .tracking(-0.02)
                        .color(th.ink(1.0))
                        .lines(1),
                ))
                .child(text(
                    song.artist.clone(),
                    TextStyle::albert(14.0, 400).color(th.ink(0.6)).lines(1),
                )),
        )
        .child(tools);

    let (w, h) = (win_w - 240.0, win_h - 230.0);
    let lines = body(ui, cx, &song.id, w, h, FULL);
    let url = song.thumbnail_url.as_deref().map(|u| crate::art_at(u, false));
    let tint = crate::covers::held_tint(ui, engine::id("lyrics.tint"), url.as_deref());
    layer
        .children(backdrop(tint, win_w.max(win_h)))
        .child(back_el)
        .child(head)
        .child(div().absolute().left(120.0).top(230.0).child(lines))
}

/// The phone's lyrics page held still: a veil of the cover's colour, deep at the bottom, and three soft patches of its
/// neighbouring hues where the phone's drift starts. Without a cover colour, the phone's slate.
fn backdrop<'a>(tint: Option<Color>, longest: f32) -> Vec<El<'a>> {
    let top = tint.unwrap_or(Color::hex(0x2A2E35));
    let bottom = top.lerp(Color::BLACK, 0.6);
    let veil = div()
        .absolute()
        .inset(0.0)
        .gradient(180.0, &[(0.0, top.with_alpha(0.8)), (1.0, bottom.with_alpha(0.92))]);
    let r = longest * 0.6;
    let patches = patch_colors(top).into_iter().enumerate().map(move |(i, c)| {
        let ph = i as f32 * 2.1;
        let at = (0.5 + 0.4 * ph.cos(), 0.5 + 0.4 * (ph * 0.8 + i as f32).sin());
        div()
            .absolute()
            .inset(0.0)
            .radial_gradient(r, r, at, &[(0.0, c.with_alpha(0.6)), (1.0, c.with_alpha(0.0))])
    });
    std::iter::once(veil).chain(patches).collect()
}

/// The phone's three patches: the colour turned 40 degrees each way round the wheel, and a darker shade of it.
fn patch_colors(c: Color) -> [Color; 3] {
    let turn = |by: f32| {
        let (h, s, v) = engine::color::hsv(c);
        engine::color::from_hsv(h + by, s, v)
    };
    [turn(-40.0), turn(40.0), c.lerp(Color::BLACK, 0.55)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::with_fake_cx;

    #[test]
    fn grey_patches_stay_grey() {
        for c in patch_colors(Color::rgba(0.3, 0.3, 0.3, 1.0)) {
            assert!((c.r - c.g).abs() < 1e-4 && (c.g - c.b).abs() < 1e-4);
        }
        let [a, b, _] = patch_colors(Color::hex(0xFF0000));
        assert!(
            a.b > a.g && b.g > b.b,
            "red turns toward magenta one way and orange the other"
        );
    }

    #[test]
    fn asks_once_and_a_station_never() {
        with_fake_cx(|cx| {
            let a = SongId("a".into());
            assert_eq!(*lyrics_for(cx, &a), LyricsState::Loading);
            assert_eq!(*lyrics_for(cx, &a), LyricsState::Loading);
            let asked = cx.take_queued_for_test();
            let key = LoadKey::Lyrics { song: a, pick: None };
            assert_eq!(asked, [AppMsg::Run(Box::new(Effect::Load(key)))]);
            assert_eq!(*lyrics_for(cx, &SongId("radio:x".into())), LyricsState::None);
            assert!(cx.take_queued_for_test().is_empty());
        });
    }
}
