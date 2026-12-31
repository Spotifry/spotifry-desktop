//! Home (mockup `home-e1.html`): the song in the middle of things, then the sections in the order Edit Home keeps.

use super::home_layout::{Layout, Section};
use crate::widgets::{cover, text_action};
use crate::{
    AppCx, AppState, Dialog, Effect, LibraryView, Load, LoadKey, LoadValue, Msg as AppMsg, NavMsg, Page, Route,
    Services, SongMenuExtra,
};
use audio::Command;
use engine::widgets::{Tone, round_button};
use engine::{Color, Cursor, El, Role, Shadow, TextStyle, Ui, col, div, icon, id, row, text};
use model::{QueueSong, Song};
use store::TimeMix;

const RECENT: &str = "Recently played";

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    PlayHero,
    ShuffleRecent,
    SaveHero,
    /// A card of `mix_cards`.
    PlayMix(usize),
    /// The mix from the last played song.
    PlayMixFrom,
    /// The Most played list, from this place.
    PlayMost(Vec<Song>, usize),
    OpenArtist(store::PickedArtist),
    /// An index into the recent list.
    PlayRecent(usize),
    PlayForYou(usize),
    ForYouMenu(usize, (f32, f32)),
    SeeAll,
    OpenRadio,
    ImportPlaylist,
    /// Home wants the time mixes for this hour.
    AskMixes(u8),
    /// A list of a discovery shelf, from this place.
    Play(Vec<Song>, usize, String),
    Shuffle(Vec<Song>, String),
    /// An album, playlist or artist tile of a discovery shelf.
    OpenLink(sources::PageLink),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MixKind {
    Morning,
    Afternoon,
    Evening,
    Night,
}

impl MixKind {
    fn of(word: &str) -> Self {
        match word {
            "Morning" => Self::Morning,
            "Afternoon" => Self::Afternoon,
            "Evening" => Self::Evening,
            _ => Self::Night,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Morning => "Your mornings",
            Self::Afternoon => "Your afternoons",
            Self::Evening => "Your evenings",
            Self::Night => "Late nights",
        }
    }

    fn hours(self) -> &'static str {
        match self {
            Self::Morning => "5 am to 12 pm",
            Self::Afternoon => "12 pm to 6 pm",
            Self::Evening => "6 pm to 10 pm",
            Self::Night => "10 pm to 5 am",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MixCard {
    pub title: String,
    pub hours: String,
    pub now: bool,
    pub songs: Vec<Song>,
    pub from: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeroButton {
    Play,
    Pause,
    PlayAgain,
}

pub fn greeting(hour: u32, name: &str) -> String {
    let word = match hour {
        0..=11 => "Good morning",
        12..=17 => "Good afternoon",
        _ => "Good evening",
    };
    match name.trim() {
        "" => format!("{word}."),
        n => format!("{word}, {n}"),
    }
}

pub fn hour_kind(hour: u32) -> MixKind {
    match hour {
        5..=11 => MixKind::Morning,
        12..=17 => MixKind::Afternoon,
        18..=21 => MixKind::Evening,
        _ => MixKind::Night,
    }
}

/// The time mix for the current part of the day, then the mix from the last song, then the other time mixes.
pub fn mix_cards(mixes: &[TimeMix], last: Option<&Song>, hour: u32) -> Vec<MixCard> {
    let now = hour_kind(hour);
    let mut kinds: Vec<(MixKind, &TimeMix)> = mixes.iter().map(|m| (MixKind::of(m.kind), m)).collect();
    kinds.sort_by_key(|(k, _)| *k != now); // stable
    let lead = kinds.first().is_some_and(|(k, _)| *k == now) as usize;
    let from_last = last.map(|s| {
        let title = format!("Mix from {}", s.title);
        MixCard {
            from: title.clone(),
            title,
            hours: "then similar songs".into(),
            now: false,
            songs: vec![s.clone()],
        }
    });
    let mut cards: Vec<MixCard> = kinds
        .into_iter()
        .map(|(k, m)| MixCard {
            title: k.title().into(),
            hours: k.hours().into(),
            now: k == now,
            songs: m.songs.clone(),
            from: k.title().into(),
        })
        .collect();
    if let Some(c) = from_last {
        cards.insert(lead, c);
    }
    cards
}

pub fn hero_button(state: &AppState) -> HeroButton {
    let p = &state.player;
    if p.playing {
        HeroButton::Pause
    } else if p.current().is_some() && p.duration_ms > 0 && p.position_ms >= p.duration_ms {
        HeroButton::PlayAgain
    } else {
        HeroButton::Play
    }
}

pub fn hero_kicker(state: &AppState) -> String {
    if state.player.current().is_none() {
        return "Last played".into();
    }
    let lead = if state.player.playing { "Playing now" } else { "Paused" };
    match &state.detail.from {
        Some(f) => format!("{lead} · from {f}"),
        None => lead.into(),
    }
}

pub(super) fn local_hour() -> u32 {
    jiff::Zoned::now().hour() as u32
}

pub(super) fn cards_now(state: &AppState) -> Vec<MixCard> {
    let hour = local_hour();
    let mixes = match state.loaded.get(&LoadKey::Mixes(hour as u8)) {
        Load::Ready(LoadValue::Mixes(m)) => m.clone(),
        _ => vec![],
    };
    mix_cards(&mixes, state.data.recent.first(), hour)
}

fn play(songs: Vec<Song>, start: usize, from: &str) -> Vec<Effect> {
    let songs = songs.into_iter().map(QueueSong::from).collect();
    vec![Effect::Player(Command::PlayList {
        songs,
        start,
        from: Some(from.into()),
    })]
}

pub(crate) fn update(state: &mut AppState, m: Msg) -> Vec<Effect> {
    let go = |state: &mut AppState, n: NavMsg| crate::update(state, AppMsg::Nav(n));
    match m {
        Msg::PlayHero => match hero_button(state) {
            HeroButton::Pause => crate::update(state, AppMsg::Shell(crate::ShellMsg::PlayClicked)),
            HeroButton::PlayAgain => {
                let from = state.detail.from.clone();
                let songs = state.player.queue.iter().cloned().map(QueueSong::from).collect();
                vec![Effect::Player(Command::PlayList { songs, start: 0, from })]
            }
            HeroButton::Play => state.play_shown_cmd().map(Effect::Player).into_iter().collect(),
        },
        Msg::ShuffleRecent => {
            let songs = state.data.recent.iter().cloned().map(QueueSong::from).collect();
            vec![Effect::Player(Command::ShuffleList {
                songs,
                from: Some(RECENT.into()),
            })]
        }
        Msg::SaveHero => {
            let Some((song, _)) = state.shown_song().filter(|(s, _)| !s.id.is_local()) else {
                return vec![];
            };
            vec![if state.data.saved_ids.contains(&song.id) {
                Effect::Unsave(song.id)
            } else {
                Effect::Save(song)
            }]
        }
        Msg::PlayMix(i) => cards_now(state)
            .get(i)
            .map_or(vec![], |c| play(c.songs.clone(), 0, &c.from)),
        Msg::PlayMixFrom => state
            .data
            .recent
            .first()
            .map_or(vec![], |s| play(vec![s.clone()], 0, &format!("Mix from {}", s.title))),
        Msg::PlayRecent(i) => play(state.data.recent.clone(), i, RECENT),
        Msg::PlayMost(songs, i) => play(songs, i, "Most played"),
        Msg::Play(songs, i, from) => play(songs, i, &from),
        Msg::Shuffle(songs, from) => vec![Effect::Player(Command::ShuffleList {
            songs: songs.into_iter().map(QueueSong::from).collect(),
            from: Some(from),
        })],
        Msg::OpenLink(link) => go(state, NavMsg::Go(Route::Found(link))),
        Msg::OpenArtist(a) => {
            let link = sources::PageLink {
                kind: sources::SearchType::Artists,
                url: a.url,
                name: a.name,
                by: String::new(),
                thumbnail_url: a.thumbnail_url,
                songs: None,
                year: None,
            };
            go(state, NavMsg::Go(Route::Found(link)))
        }
        Msg::PlayForYou(i) => state
            .data
            .for_you
            .as_ref()
            .and_then(|l| l.get(i))
            .map_or(vec![], |s| play(vec![s.clone()], 0, "Recommendation")),
        Msg::ForYouMenu(i, at) => state.data.for_you.as_ref().and_then(|l| l.get(i)).map_or(vec![], |s| {
            vec![Effect::Dialog(Dialog::SongMenu {
                song: s.clone(),
                extra: vec![SongMenuExtra::NotThisSong],
                at,
            })]
        }),
        Msg::SeeAll => go(state, NavMsg::Tab(Route::Library(LibraryView::Songs))),
        Msg::OpenRadio => go(state, NavMsg::Tab(Route::Radio)),
        Msg::ImportPlaylist => vec![Effect::Dialog(Dialog::Import)],
        Msg::AskMixes(h) => {
            let key = LoadKey::Mixes(h);
            if state.loaded.start(&key) {
                vec![Effect::Load(key)]
            } else {
                vec![]
            }
        }
    }
}

/// Every listen, grouped into the parts of the day (`LoadKey::Mixes`).
pub(crate) fn run_load(s: &Services, key: LoadKey) {
    let (db, post) = (s.store.db.clone(), s.post.clone());
    s.rt.spawn(async move {
        let got = tokio::task::spawn_blocking(move || {
            db.listens_since(0)
                .map(|rows| store::time_mixes(&rows, &jiff::tz::TimeZone::system()))
                .map_err(|e| e.to_string())
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        post.send(AppMsg::Loaded(key, got.map(LoadValue::Mixes)));
    });
}

#[derive(Default)]
pub struct HomePage {
    /// What the For you shelf was last told.
    visible: Option<bool>,
    /// Edit Home is open.
    editing: bool,
    party: super::new_year::HomeParty,
}

impl HomePage {
    pub fn new() -> Self {
        Self::default()
    }
}

fn send(cx: &mut AppCx, m: Msg) {
    cx.msg(AppMsg::Home(m));
}

/// "Edit Home" with its pen, on the greeting line and at the foot of the page.
pub(super) fn edit_link<'a>(ui: &Ui, lid: engine::Id) -> El<'a> {
    let th = ui.theme();
    let hot = ui.hovered(lid);
    let ink = if hot { th.ink } else { th.ink(0.5) };
    row()
        .id(lid)
        .gap(6.0)
        .align_center()
        .pad(6.0, 10.0, 6.0, 10.0)
        .radius(15.0)
        .bg(th.ink(if hot { 0.07 } else { 0.0 }))
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label("Edit Home")
        .child(icon("edit", 14.0, ink))
        .child(text("Edit Home", TextStyle::albert(13.0, 600).color(ink).lines(1)))
}

impl Page for HomePage {
    fn view<'a>(&'a mut self, ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
        let th = *ui.theme();
        let on = *cx.nav.current() == Route::Home;
        if self.visible != Some(on) {
            self.visible = Some(on);
            cx.for_you_visible(on);
        }
        let st = cx.state;
        let hour = local_hour();
        if matches!(st.loaded.get(&LoadKey::Mixes(hour as u8)), Load::Missing) {
            send(cx, Msg::AskMixes(hour as u8));
        }
        let today = jiff::Zoned::now().date();
        let name = cx.settings.name();
        let hi = super::new_year::greeting(today, &name).unwrap_or_else(|| greeting(hour, &name));
        let hello = |words: String| text(words, TextStyle::albert(14.0, 400).color(th.ink(0.6)).lines(1));
        let (top_edit, foot_edit) = (id("home.edit"), id("home.edit_foot"));
        if ui.clicked(top_edit) || ui.clicked(foot_edit) {
            self.editing = true;
            ui.scroll_to(crate::window::host::scroll_id(st.nav.key()), 0.0, false);
        }
        let pid = id("home.page");
        let page_w = ui.rect(pid).map(|r| r.w);
        if page_w.is_none() {
            ui.keep_moving();
        }
        let page_w = page_w.unwrap_or(1088.0);
        if self.editing {
            let mut done = false;
            let body = super::home_edit::view(ui, cx, &mut done);
            self.editing = !done;
            let greet = hello(hi);
            return col()
                .passive(pid)
                .w_full()
                .child(greet)
                .child(body)
                .child(div().h(64.0));
        }
        let layout = Layout::read(&cx.settings);
        let shown = st.shown_song();
        let party = if on { self.party.view(ui, cx, today) } else { None };
        let mut page = col().passive(pid).w_full().child_opt(party);
        match &shown {
            Some((hero, state)) => {
                let greet = row()
                    .w_full()
                    .align_center()
                    .justify_between()
                    .child(hello(hi))
                    .child(edit_link(ui, top_edit).margin(-6.0, 0.0, -6.0, 0.0));
                page = page.child(greet).child(hero_block(ui, cx, hero, state));
            }
            None => {
                page = page.child(super::home_discover::fresh_top(
                    ui,
                    cx,
                    page_w,
                    layout.shown(Section::Trend),
                ))
            }
        }
        for s in layout.visible() {
            // with nothing played, Trending is the top block
            if shown.is_none() && s == Section::Trend {
                continue;
            }
            let hero = shown.as_ref().map(|(h, _)| h);
            page = page.child_opt(super::home_shelves::section(ui, cx, s, page_w, hero));
        }
        page.child(
            row()
                .w_full()
                .justify_center()
                .margin(72.0, 0.0, 0.0, 0.0)
                .child(edit_link(ui, foot_edit)),
        )
        .child(div().h(64.0))
    }
}

fn hero_block<'a>(ui: &mut Ui, cx: &mut AppCx, hero: &Song, shown: &model::PlayerState) -> El<'a> {
    let th = *ui.theme();
    let st = cx.state;
    let cid = id("home.cover");
    if ui.clicked(cid) {
        cx.msg(AppMsg::Nav(NavMsg::Go(Route::NowPlaying)));
    }
    let art = div()
        .id(cid)
        .no_shrink()
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label("Open Now playing")
        .shadow(Shadow::css(0.0, 30.0, 70.0, Color::rgba(0.0, 0.0, 0.0, 0.45)))
        .child(cover(ui, hero.thumbnail_url.as_deref(), 232.0, 8.0, true));

    let kind = hero_button(st);
    let (glyph, label) = match kind {
        HeroButton::Pause => ("pause", "Pause"),
        HeroButton::Play => ("play", "Play"),
        HeroButton::PlayAgain => ("play", "Play again"),
    };
    let play = id("home.play");
    if ui.clicked(play) {
        send(cx, Msg::PlayHero);
    }
    let _ = shown;
    let mut by = hero.artist.clone();
    if let Some(a) = hero.album.as_deref().filter(|a| !a.is_empty()) {
        by = format!("{by} · {a}");
    }
    let mut actions = row()
        .gap(26.0)
        .align_center()
        .margin(30.0, 0.0, 0.0, 0.0)
        .child(round_button(ui, play, glyph, 48.0, Tone::Accent, label));
    if st.data.recent.len() > 1 {
        let sh = id("home.shuffle");
        if ui.clicked(sh) {
            send(cx, Msg::ShuffleRecent);
        }
        actions = actions.child(text_action(ui, sh, Some("shuffle"), "Shuffle", false));
    }
    if !hero.id.is_local() {
        let (sv, saved) = (id("home.save"), st.data.saved_ids.contains(&hero.id));
        if ui.clicked(sv) {
            send(cx, Msg::SaveHero);
        }
        actions = actions.child(text_action(
            ui,
            sv,
            Some(if saved { "check" } else { "download" }),
            if saved { "Saved" } else { "Save" },
            saved,
        ));
    }
    let info = col()
        .grow(1.0)
        .min_w(0.0)
        .h(232.0)
        .justify_end()
        .child(text(
            hero_kicker(st),
            TextStyle::albert(13.0, 400).color(th.ink(0.6)).lines(1),
        ))
        .child(
            text(
                hero.title.clone(),
                TextStyle::manrope(76.0, 800).color(th.ink).line_height(0.95).lines(2),
            )
            .margin(10.0, 0.0, 0.0, 0.0),
        )
        .child(text(by, TextStyle::albert(17.0, 400).color(th.ink(0.75)).lines(1)).margin(12.0, 0.0, 0.0, 0.0))
        .child(actions);
    row()
        .w_full()
        .gap(40.0)
        .margin(26.0, 0.0, 0.0, 0.0)
        .child(art)
        .child(info)
}
