//! Now playing (mockup `.np`, take 7/8): the cover bleed, the song, its controls and the right column's tabs.

use crate::pages::radio::{on_air_line, star_button};
use crate::pages::{equalizer, lyrics};
use crate::widgets::time_text;
use crate::{AppCx, AppState, Dialog, Effect, LoadKey, NavMsg, Route, ShellMsg, art_at, desktop};
use engine::widgets::{SliderLook, slider, spinner};
use engine::{
    Color, Curve, El, Fit, Mask, Motion, Role, Side, Span, TextStyle, Tween, Ui, col, div, icon, id, image, row, spans,
    sub, text,
};
use model::{RepeatMode, Song};
use std::time::Instant;

const SHADE: Color = Color::rgba8(11, 10, 12, 1.0);
const BLEED_W: f32 = 700.0;
const LEFT: f32 = 56.0;
const BLOCK_W: f32 = 470.0;
const COLUMN_X: f32 = 740.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NpTab {
    #[default]
    Lyrics,
    Queue,
    Equalizer,
}

#[derive(Debug)]
pub struct NowPlayingState {
    pub tab: NpTab,
    pub full_lyrics: bool,
    pub sound_path: bool,
    /// When Now playing last opened, for its rise-in.
    pub opened_at: Instant,
    /// Where the progress bar is held while dragged; the seek goes on release.
    pub seek_drag: Option<u64>,
    /// The artist clicked, while their page is looked up.
    pub artist: Option<String>,
}

impl Default for NowPlayingState {
    fn default() -> Self {
        Self {
            tab: NpTab::Lyrics,
            full_lyrics: false,
            sound_path: false,
            opened_at: Instant::now(),
            seek_drag: None,
            artist: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Tab(NpTab),
    FullLyrics(bool),
    SoundPath(bool),
    Seek(u64),
    SeekDrag(Option<u64>),
    Shuffle,
    Prev,
    Toggle,
    Next,
    Repeat,
    /// The More button's corner, where the song menu opens.
    More((f32, f32)),
    /// 0..100
    Volume(f32),
    Mute,
    EditNote,
    /// The artist's page, by name; `GoArtist` follows once the lookup answers.
    OpenArtist(String),
    GoArtist,
}

/// "Discord · General" while the bot plays into a channel, else "Playing from <list>", else "Now playing".
pub fn from_line(detail: &audio::PlayerDetail, discord: Option<&str>) -> String {
    match (discord, &detail.from) {
        (Some(c), _) => format!("Discord · {c}"),
        (None, Some(f)) => format!("Playing from {f}"),
        (None, None) => "Now playing".into(),
    }
}

/// The by-line with the artist as a link to their page; a radio station has none.
fn by_row<'a>(ui: &mut Ui, cx: &mut AppCx, song: &Song, radio: bool) -> El<'a> {
    let th = *ui.theme();
    let style = |a: f32| TextStyle::albert(15.0, 400).color(th.ink(a)).lines(1);
    if radio || song.artist.is_empty() {
        return text(by_line(song), style(0.85));
    }
    let aid = id("np.artist");
    if ui.clicked(aid) {
        np_msg(cx, Msg::OpenArtist(song.artist.clone()));
    }
    let asked = cx.state.pages.now_playing.artist.as_deref() == Some(song.artist.as_str());
    if asked && super::song_list::artist_link(cx.state, &song.artist).is_some() {
        np_msg(cx, Msg::GoArtist);
    }
    let name = div()
        .id(aid)
        .min_w(0.0)
        .role(Role::Button)
        .label(format!("Open {}", song.artist))
        .cursor(engine::Cursor::Pointer)
        .child(text(
            song.artist.clone(),
            style(if ui.hovered(aid) { 1.0 } else { 0.85 }),
        ));
    let album = song.album.clone().filter(|a| !a.is_empty());
    row()
        .child(name)
        .child_opt(album.map(|a| text(format!(" · {a}"), style(0.85))))
}

/// "Artist", or "Artist · Album" when the song carries one.
pub fn by_line(song: &Song) -> String {
    match &song.album {
        Some(a) if !a.is_empty() => format!("{} · {a}", song.artist),
        _ => song.artist.clone(),
    }
}

pub fn shuffle_tip(shuffle: bool, smart: bool) -> &'static str {
    match (shuffle, smart) {
        (_, true) => "Smart shuffle on",
        (true, false) => "Shuffle on",
        (false, false) => "Shuffle off",
    }
}

pub fn repeat_tip(r: RepeatMode) -> &'static str {
    match r {
        RepeatMode::Off => "Repeat off",
        RepeatMode::All => "Repeat all",
        RepeatMode::One => "Repeat this song",
    }
}

pub(crate) fn update(state: &mut AppState, m: Msg) -> Vec<Effect> {
    use audio::Command as C;
    let np = &mut state.pages.now_playing;
    let player = |c| vec![Effect::Player(c)];
    match m {
        Msg::Tab(t) => np.tab = t,
        Msg::FullLyrics(on) => np.full_lyrics = on,
        Msg::SoundPath(on) => np.sound_path = on,
        Msg::SeekDrag(at) => np.seek_drag = at,
        Msg::OpenArtist(name) => {
            np.artist = Some(name.clone());
            if super::song_list::artist_link(state, &name).is_some() {
                return update(state, Msg::GoArtist);
            }
            let key = LoadKey::ArtistLookup(name);
            if state.loaded.start(&key) {
                return vec![Effect::Load(key)];
            }
        }
        Msg::GoArtist => {
            if let Some(link) = np.artist.take().and_then(|n| super::song_list::artist_link(state, &n)) {
                return crate::update(state, crate::Msg::Nav(NavMsg::Go(Route::Found(link))));
            }
        }
        Msg::Seek(ms) => {
            np.seek_drag = None;
            // the player sends its place only every quarter second: show the jump now, not the old place
            state.position_ms = ms;
            return player(C::Seek(ms));
        }
        Msg::Shuffle => return player(C::CycleShuffle),
        Msg::Prev => return player(C::Previous),
        Msg::Next => return player(C::Next),
        Msg::Repeat => return player(C::CycleRepeat),
        Msg::Toggle => return crate::window::corner::update(state, crate::window::corner::CornerMsg::Toggle),
        Msg::More(at) => {
            return state
                .shown_song()
                .map(|(song, _)| {
                    Effect::Dialog(Dialog::SongMenu {
                        song,
                        extra: vec![],
                        at,
                    })
                })
                .into_iter()
                .collect();
        }
        Msg::Volume(v) => return crate::update(state, crate::Msg::Shell(ShellMsg::SetVolume(v))),
        Msg::Mute => return crate::update(state, crate::Msg::Shell(ShellMsg::ToggleMute)),
        Msg::EditNote => {
            return state
                .shown_song()
                .map(|(song, _)| Effect::Dialog(Dialog::Note(song)))
                .into_iter()
                .collect();
        }
    }
    vec![]
}

/// After a move: opening Now playing restarts its rise-in; leaving it closes Full lyrics and Sound path.
pub(crate) fn on_nav(state: &mut AppState, was_key: u64) {
    let np = &mut state.pages.now_playing;
    if *state.nav.current() != Route::NowPlaying {
        np.full_lyrics = false;
        np.sound_path = false;
    } else if state.nav.key() != was_key {
        np.opened_at = Instant::now();
    }
}

/// Menus are about the song they opened on: a new song closes every open one. Once a frame, before overlays draw.
pub fn close_menus_on_song_change(ui: &mut Ui, cx: &mut AppCx) {
    let now = cx.state.player.current().map(|s| s.id.0.clone());
    let last = ui.memory::<Option<Option<String>>>(id("np.menu_song"));
    if last.as_ref().is_some_and(|l| *l != now) {
        cx.overlays.close_all();
    }
    *last = Some(now);
}

fn np_msg(cx: &mut AppCx, m: Msg) {
    cx.msg(crate::Msg::NowPlaying(m));
}

/// 0..1 of `ms` after `delay_ms` since Now playing opened.
fn since_open(ui: &mut Ui, cx: &AppCx, delay_ms: f32, t: Tween) -> f32 {
    if t.ms == 0 {
        return 1.0;
    }
    let ms = cx.state.pages.now_playing.opened_at.elapsed().as_secs_f32() * 1000.0 - delay_ms;
    let x = (ms / t.ms as f32).clamp(0.0, 1.0);
    if x < 1.0 {
        ui.keep_moving();
    }
    t.curve.at(x)
}

fn round_icon<'a>(
    ui: &mut Ui,
    bid: engine::Id,
    glyph: &'static str,
    color: Color,
    tip: &'a str,
    keys: Option<&'a str>,
) -> El<'a> {
    let hover = ui.hovered(bid);
    row()
        .id(bid)
        .size(36.0, 36.0)
        .no_shrink()
        .align_center()
        .justify_center()
        .circle()
        .bg(ui.theme().ink(if hover { 0.08 } else { 0.0 }))
        .role(Role::Button)
        .label(tip)
        .cursor(engine::Cursor::Pointer)
        .tooltip(tip, keys, Side::Top)
        .child(icon(glyph, 20.0, color))
}

/// Now playing, over the page and the rail, under the title bar (z 5) and its window buttons.
pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx<'a, '_>) -> El<'a> {
    let th = *ui.theme();
    let state = cx.state;
    let layer = div().absolute().inset(0.0).z(4).bg(SHADE);
    let np = &state.pages.now_playing;
    let Some((song, player)) = state.shown_song() else {
        let empty = col()
            .id(id("np.empty"))
            .cursor(engine::Cursor::Default)
            .absolute()
            .left(LEFT)
            .top(0.0)
            .bottom(0.0)
            .justify_center()
            .child(text("Nothing playing", TextStyle::manrope(40.0, 700).color(th.ink)))
            .child(
                text(
                    "Pick a song and it shows up here.",
                    TextStyle::albert(15.0, 400).color(th.ink(0.6)),
                )
                .margin(8.0, 0.0, 0.0, 0.0),
            );
        return layer.child(empty);
    };
    let reduce = cx.reduce_motion();
    let url = song.thumbnail_url.as_deref().map(|u| art_at(u, true));
    let wash = url.as_deref().and_then(|u| ui.images.get(u, 400.0, 400.0, 1.0));
    let layer = layer
        .clip()
        .child(
            image(wash, Fit::Cover)
                .absolute()
                .inset(-140.0)
                .blur(110.0)
                .saturation(1.35)
                .opacity(0.7),
        )
        .child(
            div()
                .absolute()
                .inset(0.0)
                .gradient(90.0, &[(0.0, SHADE.with_alpha(0.10)), (1.0, SHADE.with_alpha(0.45))]),
        );

    if np.full_lyrics {
        return layer.child(
            lyrics::view_full(ui, cx)
                .id(id("np.full"))
                .cursor(engine::Cursor::Default),
        );
    }

    // the bleed cover rises in, then the words
    let rise = since_open(
        ui,
        cx,
        0.0,
        Tween::new(if reduce { 120 } else { 500 }, Curve::Decelerate),
    );
    let words = since_open(ui, cx, 180.0, Motion::enter(reduce));
    let lift = if reduce { 0.0 } else { 8.0 * (1.0 - words) };
    let big = url.as_deref().and_then(|u| ui.images.get(u, BLEED_W, 800.0, 2.0));
    let bleed = div()
        .absolute()
        .left(0.0)
        .top(0.0)
        .bottom(0.0)
        .w(BLEED_W)
        .mask(Mask::linear((BLEED_W * 0.55, 0.0), (BLEED_W * 0.98, 0.0), 1.0, 0.0))
        .child(image(big, Fit::Cover).absolute().inset(0.0))
        .child(
            div()
                .absolute()
                .inset(0.0)
                .gradient(180.0, &[(0.48, SHADE.with_alpha(0.0)), (0.88, SHADE.with_alpha(0.78))]),
        )
        .group_opacity(rise)
        .translate(0.0, if reduce { 0.0 } else { 24.0 * (1.0 - rise) });

    let radio = audio::is_radio_id(&song.id.0);
    let block = left_block(ui, cx, &song, &player, radio)
        .translate(0.0, lift)
        .group_opacity(words);
    let column = right_column(ui, cx, radio).translate(0.0, lift).group_opacity(words);
    let tabs = tabs(ui, cx).translate(0.0, lift).group_opacity(words);
    layer.child(bleed).child(block).child(column).child(tabs)
}

/// "Back" in the title bar's place, drawn over the bar so its drag strip doesn't take the click. Hidden in Full lyrics.
pub fn back<'a>(ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
    if cx.state.pages.now_playing.full_lyrics {
        return div();
    }
    let left_inset = cx.win.as_ref().map_or(0.0, |w| w.chrome().left_inset);
    let bid = id("np.back");
    if ui.clicked(bid) {
        cx.msg(crate::Msg::Nav(NavMsg::Back));
    }
    let c = ui.theme().ink(if ui.hovered(bid) { 1.0 } else { 0.8 });
    // a pill in the cover's colour, darkened, so a bright cover never swallows the word; grey before a cover is known
    let url = cx
        .state
        .shown_song()
        .and_then(|(s, _)| s.thumbnail_url)
        .map(|u| crate::art_at(&u, false));
    let pill =
        crate::covers::held_tint(ui, id("np.back.tint"), url.as_deref()).map_or(Color::rgba8(70, 72, 78, 0.68), |t| {
            let (h, sat, _) = engine::color::hsv(t);
            engine::color::from_hsv(h, sat.min(0.45), 0.32).mul_alpha(0.72)
        });
    let ms = if cx.reduce_motion() { 0 } else { 600 };
    let pill = ui.anim_color(id("np.back.pill"), pill, Tween::new(ms, Curve::Ease));
    row()
        .id(bid)
        .absolute()
        .left(if left_inset > 0.0 { left_inset } else { 28.0 } - 10.0)
        .top(11.0)
        .z(6)
        .pad(7.0, 14.0, 7.0, 10.0)
        .radius(16.0)
        .bg(pill)
        .align_center()
        .gap(4.0)
        .role(Role::Button)
        .label("Back")
        .cursor(engine::Cursor::Pointer)
        .child(icon("back", 16.0, c))
        .child(text("Back", TextStyle::albert(13.0, 500).color(c)))
}

fn left_block<'a>(
    ui: &mut Ui,
    cx: &mut AppCx<'a, '_>,
    song: &Song,
    player: &model::PlayerState,
    radio: bool,
) -> El<'a> {
    let th = *ui.theme();
    let state = cx.state;
    let d = &state.detail;

    // where it plays from; the name in bold, a click opens the queue
    let discord = desktop::discord_channel(state);
    let line = from_line(d, discord.as_deref());
    let (lead, name) = match (&discord, &d.from) {
        (Some(c), _) => ("Discord · ".to_string(), c.clone()),
        (None, Some(f)) => ("Playing from ".to_string(), f.clone()),
        _ => (line.clone(), String::new()),
    };
    let fid = id("np.from");
    if ui.clicked(fid) {
        np_msg(cx, Msg::Tab(NpTab::Queue));
    }
    let from = row()
        .id(fid)
        .align_center()
        .gap(6.0)
        .role(Role::Button)
        .label(line)
        .cursor(engine::Cursor::Pointer)
        .child(icon("wave", 13.0, th.accent))
        .child(spans(
            vec![Span::new(lead), Span::new(name).color(th.ink).weight(700)],
            TextStyle::albert(12.0, 500).color(th.ink(0.75)).lines(1),
        ));

    let mut block = col()
        .absolute()
        .left(LEFT)
        .bottom(34.0)
        .w(BLOCK_W)
        .child(from)
        .child(
            text(song.title.clone(), TextStyle::manrope(38.0, 700).color(th.ink).lines(2)).margin(10.0, 0.0, 0.0, 0.0),
        )
        .child(by_row(ui, cx, song, radio).margin(4.0, 0.0, 0.0, 0.0));
    if !radio && let Some(note) = state.data.notes.get(&song.id).filter(|n| !n.is_empty()) {
        let nid = id("np.note");
        if ui.clicked(nid) {
            np_msg(cx, Msg::EditNote);
        }
        block = block.child(
            text(
                note.clone(),
                TextStyle::albert(15.0, 400).italic().color(th.ink(0.6)).lines(3),
            )
            .id(nid)
            .role(Role::Button)
            .cursor(engine::Cursor::Pointer)
            .tooltip("Edit note", None, Side::Top)
            .margin(8.0, 0.0, 0.0, 0.0),
        );
    }
    block
        .child(sound_line(ui, cx, song).margin(18.0, 0.0, 0.0, 0.0))
        .child(progress(ui, cx, player, radio).margin(18.0, 0.0, 0.0, 0.0))
        .child(controls(ui, cx, song, player, radio).margin(16.0, 0.0, 0.0, 0.0))
}

/// The sound the song plays in; a click shows the Sound path. The height stays while it is unknown.
fn sound_line<'a>(ui: &mut Ui, cx: &mut AppCx, song: &Song) -> El<'a> {
    let th = *ui.theme();
    let sid = id("np.sound");
    if ui.clicked(sid) {
        np_msg(cx, Msg::SoundPath(true));
    }
    let line = row().h(18.0).align_center();
    let Some(q) = cx.state.detail.quality.clone() else {
        return line;
    };
    let lossless = q == "Lossless" || q == "Hi-Res Lossless";
    let style = TextStyle::albert(13.0, 500);
    // where a light band crossing the mark and its label is now, when the song starts and every few seconds after
    let sweep = lossless.then(|| {
        const EVERY: f32 = 8.0;
        const SWEEP: f32 = 1.6;
        let now = ui.time();
        let seen = ui.memory::<Option<(String, f32)>>(sub(sid, 1));
        if seen.as_ref().is_none_or(|(s, _)| *s != song.id.0) {
            *seen = Some((song.id.0.clone(), now));
        }
        let t = now - seen.as_ref().map_or(now, |(_, t)| *t);
        let x = (t % EVERY) / SWEEP;
        if cx.reduce_motion() {
            return None;
        }
        if x >= 1.0 {
            ui.wake_in(std::time::Duration::from_secs_f32((EVERY - t % EVERY).max(0.05)));
            return None;
        }
        ui.keep_moving();
        Some(x)
    });
    let mark = |ink: f32| {
        if lossless {
            icon("lossless", 16.0, th.ink(ink))
        } else {
            icon("headphones", 14.0, th.ink(0.55))
        }
    };
    let width = 22.0 + ui.measure_text(&q, &style).0;
    // a brighter copy of mark and label, faded in and out around the band, so only their lines light up
    let band = sweep.flatten().map(|x| {
        let c = -10.0 + x * (width + 20.0);
        row()
            .absolute()
            .left(0.0)
            .top(0.0)
            .bottom(0.0)
            .align_center()
            .gap(6.0)
            .child(mark(1.0))
            .child(text(q.clone(), style.clone().color(th.ink(1.0))))
            .mask(Mask::linear((c - 9.0, 0.0), (c, 0.0), 0.0, 1.0))
            .mask(Mask::linear((c, 0.0), (c + 9.0, 0.0), 1.0, 0.0))
    });
    line.child(
        row()
            .id(sid)
            .align_center()
            .gap(6.0)
            .role(Role::Button)
            .label("Sound path")
            .cursor(engine::Cursor::Pointer)
            .tooltip("Sound path", None, Side::Top)
            .child(mark(0.5))
            .child(text(q.clone(), style.color(th.ink(if lossless { 0.65 } else { 0.75 }))))
            .child_opt(band),
    )
}

fn progress<'a>(ui: &mut Ui, cx: &mut AppCx, player: &model::PlayerState, radio: bool) -> El<'a> {
    let th = *ui.theme();
    if radio {
        return row().h(20.0).align_center().child(text(
            "LIVE",
            TextStyle::albert(12.0, 700).tracking(1.0 / 12.0).color(th.accent),
        ));
    }
    let st = cx.state;
    let len = player.duration_ms;
    let shown = st
        .pages
        .now_playing
        .seek_drag
        .unwrap_or(if st.player.current().is_some() {
            st.position_ms
        } else {
            0
        });
    let look = SliderLook {
        width: None,
        track: 3.0,
        fill: th.ink,
        knob: 10.0,
        knob_on_hover: true,
    };
    let (bar, moved, done) = slider(ui, id("np.seek"), shown as f32, 0.0, len.max(1) as f32, 0.0, look);
    match (moved, done) {
        (Some(v), true) => np_msg(cx, Msg::Seek(v as u64)),
        (Some(v), false) => np_msg(cx, Msg::SeekDrag(Some(v as u64))),
        // the slider reports no value when let go where the last drag left it, e.g. pinned at 0:00
        (None, true) if let Some(at) = cx.state.pages.now_playing.seek_drag => np_msg(cx, Msg::Seek(at)),
        _ => {}
    }
    let trimmed = st
        .detail
        .trim
        .as_ref()
        .is_some_and(|t| t.start_ms > 0 || t.end_ms.is_some());
    let cut = trimmed.then(|| {
        icon("cut", 13.0, th.ink(0.5))
            .id(id("np.trim"))
            .tooltip("Trimmed", None, Side::Top)
    });
    row()
        .w_pct(1.0)
        .align_center()
        .gap(12.0)
        .child(time_text(shown, 12.0, th.ink(0.5)))
        .child(div().grow(1.0).child(bar))
        .child_opt(cut)
        .child(time_text(len, 12.0, th.ink(0.5)))
}

fn controls<'a>(ui: &mut Ui, cx: &mut AppCx, song: &Song, player: &model::PlayerState, radio: bool) -> El<'a> {
    let th = *ui.theme();
    let st = cx.state;
    let ink = th.ink(0.7);
    let on = |b: bool| if b { th.accent } else { ink };
    let clicked = |ui: &mut Ui, cx: &mut AppCx, part: u64, m: Msg| {
        if ui.clicked(sub(id("np.ctl"), part)) {
            np_msg(cx, m);
        }
    };
    let bid = |part| sub(id("np.ctl"), part);

    // play / pause, with a ring while loading
    clicked(ui, cx, 3, Msg::Toggle);
    let playing = player.playing || st.detail.wants_play;
    let (glyph, tip) = if playing { ("pause", "Pause") } else { ("play", "Play") };
    let ring = st.detail.loading.then(|| {
        spinner(ui, 58.0, th.accent)
            .absolute()
            .left(-4.0)
            .top(-4.0)
            .size(58.0, 58.0)
    });
    let play = div().size(50.0, 50.0).no_shrink().child_opt(ring).child(
        row()
            .id(bid(3))
            .size(50.0, 50.0)
            .align_center()
            .justify_center()
            .circle()
            .bg(th.ink)
            .role(Role::Button)
            .label(tip)
            .cursor(engine::Cursor::Pointer)
            .tooltip(tip, Some("Space"), Side::Top)
            .child(icon(glyph, 20.0, Color::rgba8(8, 9, 11, 1.0))),
    );

    if radio {
        let starred = station_starred(cx, song);
        let (star, hit) = star_button(ui, starred, &song.title);
        if hit {
            toggle_station(cx, song);
        }
        return row().align_center().gap(22.0).child(play).child(star);
    }

    let more_id = bid(0);
    if ui.clicked(more_id) {
        let at = ui.rect(more_id).map_or((0.0, 0.0), |r| (r.x, r.y));
        np_msg(cx, Msg::More(at));
    }
    clicked(ui, cx, 1, Msg::Shuffle);
    clicked(ui, cx, 2, Msg::Prev);
    clicked(ui, cx, 4, Msg::Next);
    clicked(ui, cx, 5, Msg::Repeat);
    if ui.clicked(bid(6)) {
        cx.msg(crate::Msg::Lyrics(lyrics::Msg::OpenMenu));
    }
    if let Some(r) = ui.rect(bid(6)) {
        lyrics::menu(ui, cx, r, &song.id);
    }
    let shifted = lyrics::shift_of(st, &song.id) != 0;
    let smart = st.detail.smart;
    let shuffle_glyph = if smart { "smart-shuffle" } else { "shuffle" };
    let repeat_glyph = if player.repeat == RepeatMode::One {
        "repeat-one"
    } else {
        "repeat"
    };
    row()
        .align_center()
        .gap(22.0)
        .child(round_icon(ui, more_id, "more", ink, "More", None))
        .child(div().grow(1.0))
        .child(round_icon(
            ui,
            bid(1),
            shuffle_glyph,
            on(player.shuffle || smart),
            shuffle_tip(player.shuffle, smart),
            Some("S"),
        ))
        .child(round_icon(ui, bid(2), "prev", ink, "Previous song", Some("C ←")))
        .child(play)
        .child(round_icon(ui, bid(4), "next", ink, "Next song", Some("C →")))
        .child(round_icon(
            ui,
            bid(5),
            repeat_glyph,
            on(player.repeat != RepeatMode::Off),
            repeat_tip(player.repeat),
            Some("R"),
        ))
        // More and Lyrics sit at the two ends so play stays in the middle
        .child(div().grow(1.0))
        .child(round_icon(
            ui,
            bid(6),
            "lyrics",
            on(shifted || st.pages.lyrics.menu_open_for().is_some()),
            "Lyrics source and timing",
            None,
        ))
}

fn uuid_of(song: &Song) -> &str {
    song.id.0.strip_prefix("radio:").unwrap_or(&song.id.0)
}

fn favourites(cx: &AppCx) -> Vec<serde_json::Value> {
    let raw = cx.store.radio_favourites.raw().unwrap_or_default();
    serde_json::from_str(&raw).unwrap_or_default()
}

fn station_starred(cx: &AppCx, song: &Song) -> bool {
    let uuid = uuid_of(song);
    favourites(cx).iter().any(|s| s["stationuuid"] == uuid)
}

/// Adds the playing station to Your stations (newest first) or takes it out. Other entries are kept as written.
fn toggle_station(cx: &AppCx, song: &Song) {
    let uuid = uuid_of(song);
    let mut list = favourites(cx);
    let before = list.len();
    list.retain(|s| s["stationuuid"] != uuid);
    if list.len() == before {
        // the station's address is only in the last played station's entry
        let last: Option<serde_json::Value> = cx.store.last_station.raw().and_then(|r| serde_json::from_str(&r).ok());
        match last.filter(|s| s["stationuuid"] == uuid) {
            Some(s) => list.insert(0, s),
            None => return,
        }
    }
    cx.store
        .radio_favourites
        .set_raw(&serde_json::Value::Array(list).to_string());
}

fn right_column<'a>(ui: &mut Ui, cx: &mut AppCx<'a, '_>, radio: bool) -> El<'a> {
    let th = *ui.theme();
    let np = &cx.state.pages.now_playing;
    let column = |top: f32, bottom: f32| col().absolute().left(COLUMN_X).right(110.0).top(top).bottom(bottom);
    if np.sound_path {
        return column(52.0, 96.0).child(equalizer::sound_path(ui, cx));
    }
    match np.tab {
        NpTab::Lyrics if radio => {
            let on_air = cx.state.detail.on_air.as_deref();
            column(96.0, 96.0).justify_center().child(on_air_line(on_air, 24.0))
        }
        NpTab::Lyrics => {
            let (win_w, win_h) = cx.win.as_ref().map_or((1280.0, 800.0), |w| w.size());
            if let Some((song, _)) = cx.state.shown_song()
                && matches!(lyrics::lyrics_for(cx, &song.id), lyrics::LyricsState::None)
            {
                // nothing to open in Full lyrics, so its button goes too
                let (w, h) = (win_w - COLUMN_X - 110.0, win_h - 52.0 - 96.0);
                return column(52.0, 96.0).child(crate::pages::no_lyrics::view(ui, cx, &song, w, h));
            }
            let fid = id("np.full_lyrics");
            if ui.clicked(fid) {
                np_msg(cx, Msg::FullLyrics(true));
            }
            let c = th.ink(if ui.hovered(fid) { 0.85 } else { 0.5 });
            let full = row()
                .id(fid)
                .absolute()
                .right(0.0)
                .top(0.0)
                .align_center()
                .gap(6.0)
                .role(Role::Button)
                .label("Full lyrics")
                .cursor(engine::Cursor::Pointer)
                .child(icon("expand", 14.0, c))
                .child(text("Full lyrics", TextStyle::albert(13.0, 600).color(c)));
            let lines = lyrics::view_column(ui, cx, win_w - COLUMN_X - 110.0, win_h - 96.0 - 96.0);
            column(52.0, 0.0).child(full).child(lines.margin(44.0, 0.0, 0.0, 0.0))
        }
        NpTab::Queue => column(96.0, 96.0).child(crate::pages::queue::view(ui, cx, false)),
        NpTab::Equalizer => column(52.0, 96.0).child(equalizer::compact(ui, cx)),
    }
}

fn tabs<'a>(ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
    let th = *ui.theme();
    let st = cx.state;
    let open = st.pages.now_playing.tab;
    let mut tabs = row().align_center().gap(22.0);
    for (i, (t, name)) in [
        (NpTab::Lyrics, "Lyrics"),
        (NpTab::Queue, "Queue"),
        (NpTab::Equalizer, "Equalizer"),
    ]
    .into_iter()
    .enumerate()
    {
        let tid = sub(id("np.tab"), i as u64);
        if ui.clicked(tid) {
            np_msg(cx, Msg::Tab(t));
        }
        let lit = t == open || ui.hovered(tid);
        tabs = tabs.child(
            text(
                name,
                TextStyle::albert(13.0, 600).color(th.ink(if lit { 1.0 } else { 0.5 })),
            )
            .id(tid)
            .role(Role::Tab)
            .toggled(t == open)
            .label(name)
            .cursor(engine::Cursor::Pointer),
        );
    }

    // the volume; the Discord bot's volume is set in Discord
    let vol = st.ui.volume;
    let mute_id = id("np.mute");
    let bot = desktop::discord_channel(st).is_some();
    if ui.clicked(mute_id) {
        np_msg(cx, Msg::Mute);
    }
    let (glyph, tip) = if vol.muted {
        ("volume-off", "Unmute")
    } else {
        ("volume", "Mute")
    };
    let mute = div()
        .id(mute_id)
        .role(Role::Button)
        .label(tip)
        .cursor(engine::Cursor::Pointer)
        .tooltip(tip, Some("M"), Side::Top)
        .child(icon(glyph, 18.0, if vol.muted { th.accent } else { th.ink(0.7) }));
    let look = SliderLook {
        width: Some(72.0),
        track: 3.0,
        fill: th.ink(0.7),
        knob: 10.0,
        knob_on_hover: true,
    };
    let track = if bot {
        let (el, _, _) = slider(ui, id("np.volume"), 100.0, 0.0, 100.0, 1.0, look);
        div()
            .id(id("np.volume.bot"))
            .cursor(engine::Cursor::Default)
            .group_opacity(0.35)
            .tooltip("Set the bot's volume in Discord", None, Side::Top)
            .child(el)
    } else {
        let shown = if vol.muted { 0.0 } else { vol.level };
        let (el, moved, _) = slider(ui, id("np.volume"), shown, 0.0, 100.0, 1.0, look);
        if let Some(v) = moved {
            np_msg(cx, Msg::Volume(v));
        }
        el
    };
    row()
        .id(id("np.tabs"))
        .cursor(engine::Cursor::Default)
        .absolute()
        .right(56.0)
        .bottom(36.0)
        .align_center()
        .gap(12.0)
        .child(tabs)
        .child(row().align_center().gap(8.0).child(mute).child(track))
}

/// Esc on Now playing: Sound path closes first, then Full lyrics, then the page goes Back.
pub fn escape(state: &AppState) -> crate::Msg {
    let np = &state.pages.now_playing;
    if np.sound_path {
        crate::Msg::NowPlaying(Msg::SoundPath(false))
    } else if np.full_lyrics {
        crate::Msg::NowPlaying(Msg::FullLyrics(false))
    } else {
        crate::Msg::Nav(NavMsg::Back)
    }
}
