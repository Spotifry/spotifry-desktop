//! Search (mockup `search.html`): the big field with the jump list under it, recent searches and moods when idle, and the
//! results by kind.

use crate::pages::mood::{MOODS, Mood, mood_art};
use crate::widgets::{SongRowArgs, cover, song_row};
use crate::{
    AppCx, AppState, Dialog, Effect, LibraryView, Load, LoadKey, LoadValue, Msg as AppMsg, NavMsg, Page, Pref, Route,
    Services,
};
use audio::{Command, local_matches};
use engine::widgets::{FieldOpts, kbd, text_field};
use engine::{
    Color, Cursor, El, Id, Key, Mods, Motion, Role, Shadow, Shortcut, Side, Span, TextStyle, Track, Ui, col, div, icon,
    id, row, spans, sub, text,
};
use model::{QueueSong, Song};
use sources::PageLink;
use std::time::Duration;

/// What Search looks for.
pub type SearchKind = sources::SearchType;

pub const FAIL_TEXT: &str = "Couldn't search. Check your connection, then try again.";

const KINDS: [SearchKind; 5] = [
    SearchKind::Songs,
    SearchKind::Videos,
    SearchKind::Albums,
    SearchKind::Artists,
    SearchKind::Playlists,
];
const MAX_RECENT: usize = 10;
const GROUP_MAX: usize = 8;
const OWN_SONGS: usize = 5;
const PLAYLISTS: usize = 4;
const LOCAL_RESULTS: usize = 3;
const SUGGEST_WAIT: f32 = 0.25;
const TILE_COLUMNS: usize = 5;
const MOOD_GAP: f32 = 14.0;

/// What the page keeps in the app state; the search kind lasts the whole session.
#[derive(Debug)]
pub struct SearchState {
    /// What is typed in the field.
    pub field: String,
    /// What the results are for; empty before the first search.
    pub term: String,
    pub kind: SearchKind,
    /// Grows with every search and every retry, so the same words search again.
    pub run: u32,
    pub open_list: bool,
    /// The picked row of the jump list.
    pub sel: Option<usize>,
    /// Ctrl or ⌘ K asked for the field; the page takes the keyboard on its next frame.
    pub want_focus: bool,
    /// The recent searches as the store has them (the page keeps this in step).
    pub recent: Vec<String>,
}

impl Default for SearchState {
    fn default() -> Self {
        Self {
            field: String::new(),
            term: String::new(),
            kind: SearchKind::Songs,
            run: 0,
            open_list: false,
            sel: None,
            want_focus: false,
            recent: vec![],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Edit(String),
    Submit,
    Clear,
    Kind(SearchKind),
    Retry,
    /// Search these words again.
    Recent(String),
    ForgetRecent(String),
    ClearRecent,
    ListMove(i32),
    ListPick,
    OpenMood(&'static str),
    OpenRadio,
    /// An index into the song rows shown (the ones on this computer first).
    Play(usize),
    OpenPage(PageLink),
    Save(usize),
    Menu(usize, (f32, f32)),
    // the page's own: below
    /// A click on a row of the jump list.
    Pick(usize),
    CloseList,
    OpenList,
    /// Take the keyboard in the field.
    Focus,
    FocusTaken,
    Recents(Vec<String>),
    /// The results for the shown search are needed.
    Ask,
    /// The words typed so far have rested long enough to ask for suggestions.
    AskSuggest(String),
}

/// One row of the jump list.
#[derive(Clone, Debug, PartialEq)]
pub enum JumpItem {
    Suggest(String),
    /// YouTube's best artist for the typed words, with its line ("Artist · 2M monthly audience").
    Artist(PageLink, String),
    /// With the grey line under the title.
    Song(Song, String),
    /// A song YouTube suggests, with its artist (and plays) line.
    Online(Song, String),
    /// With "12 songs".
    Playlist(model::Playlist, String),
    GoTo(&'static str, Route),
    SearchFor(String),
}

impl JumpItem {
    fn group(&self) -> &'static str {
        match self {
            Self::Suggest(_) => "",
            Self::Artist(..) => "Artist",
            Self::Song(..) => "Your songs",
            Self::Online(..) => "Songs",
            Self::Playlist(..) => "Playlists",
            Self::GoTo(..) => "Go to",
            Self::SearchFor(_) => "",
        }
    }
}

/// "No albums found."
pub fn empty_text(kind: SearchKind) -> String {
    format!("No {} found.", kind.word())
}

/// The recent searches after `q`: trimmed, skipped when it has no letter or digit, the same text in any case moves to
/// the front, ten at most.
pub fn add_recent(list: &[String], q: &str) -> Vec<String> {
    let q = q.trim();
    if !q.chars().any(char::is_alphanumeric) {
        return list.to_vec();
    }
    let lower = q.to_lowercase();
    let mut out = vec![q.to_string()];
    out.extend(list.iter().filter(|x| x.to_lowercase() != lower).cloned());
    out.truncate(MAX_RECENT);
    out
}

/// A suggestion split into what was typed (normal) and the rest (bold).
pub fn suggest_parts(typed: &str, suggestion: &str) -> (String, String) {
    let mut kept = 0;
    let mut want = typed.chars().flat_map(char::to_lowercase);
    for (at, c) in suggestion.char_indices() {
        // a character may lower-case to several; all of them must match
        let mut low = c.to_lowercase();
        if !low.all(|l| want.next() == Some(l)) {
            return (String::new(), suggestion.to_string());
        }
        kept = at + c.len_utf8();
        if want.clone().next().is_none() {
            break;
        }
    }
    if want.next().is_some() {
        return (String::new(), suggestion.to_string());
    }
    (suggestion[..kept].to_string(), suggestion[kept..].to_string())
}

/// "Album · Frank Ocean", "Artist", "Playlist · 42 songs".
pub fn tile_line(link: &PageLink) -> String {
    let with = |head: &str, tail: String| {
        if tail.is_empty() {
            head.to_string()
        } else {
            format!("{head} · {tail}")
        }
    };
    match link.kind {
        SearchKind::Artists => "Artist".into(),
        SearchKind::Playlists => with(
            "Playlist",
            link.songs.map_or(String::new(), |n| {
                format!("{n} {}", if n == 1 { "song" } else { "songs" })
            }),
        ),
        _ => with(
            if link.songs == Some(1) { "Single" } else { "Album" },
            link.by.trim().to_string(),
        ),
    }
}

/// Searching these words: the effects of it (the recent list), nothing for blank words. 07 sends
/// `Msg::Search(search::Msg::Recent(words))` to run one; that is what also sets the term and opens the page.
pub fn search(words: &str) -> Vec<Effect> {
    let w = words.trim();
    if w.is_empty() {
        return vec![];
    }
    vec![Effect::Pref(Pref::RecentSearchAdd(w.to_string()))]
}

fn go_to() -> [(&'static str, Route); 7] {
    [
        ("Home", Route::Home),
        ("Library", Route::Library(LibraryView::Songs)),
        ("Playlists", Route::Library(LibraryView::Playlists)),
        ("Radio", Route::Radio),
        ("Settings", Route::Settings),
        ("Now playing", Route::NowPlaying),
        // the Search page itself, with nothing typed: the moods
        ("Moods and genres", Route::Search),
    ]
}

/// The rows of the jump list for the typed text, in the order they show.
pub fn jump_items(state: &AppState, q: &str) -> Vec<JumpItem> {
    let q = q.trim();
    // with nothing typed the page's own recent chips are the list (mockup), so no dropdown repeats them
    if q.is_empty() {
        return vec![];
    }
    let mut out: Vec<JumpItem> = vec![];
    // as on the phone: the words, the best artist, then (after your own songs) the songs YouTube suggests
    let sugg = match state.loaded.get(&LoadKey::Suggest(q.to_string())) {
        Load::Ready(LoadValue::Suggestions(s)) => Some(s),
        _ => None,
    };
    if let Some(s) = sugg {
        out.extend(s.words.iter().take(GROUP_MAX).cloned().map(JumpItem::Suggest));
        if let Some(a) = &s.artist {
            out.push(JumpItem::Artist(a.clone(), s.artist_line.clone()));
        }
    }
    let mut own: Vec<Song> = vec![];
    for s in state
        .data
        .saved
        .iter()
        .chain(&state.data.recent)
        .chain(&state.data.folder_songs)
    {
        if !own.iter().any(|o| o.id == s.id) {
            own.push(s.clone());
        }
    }
    for s in local_matches(&own, q, OWN_SONGS) {
        let line = if s.id.is_local() {
            format!("{} · on this computer", s.artist)
        } else if state.data.saved_ids.contains(&s.id) {
            format!("{} · saved", s.artist)
        } else {
            s.artist.clone()
        };
        out.push(JumpItem::Song(s, line));
    }
    if let Some(s) = sugg {
        let mine = |id: &model::SongId| out.iter().any(|i| matches!(i, JumpItem::Song(o, _) if o.id == *id));
        let online: Vec<JumpItem> = s
            .songs
            .iter()
            .filter(|song| !mine(&song.id))
            .take(OWN_SONGS)
            .map(|song| {
                let line = match s.plays.get(&song.id.0) {
                    Some(p) => format!("{} · {p}", song.artist),
                    None => song.artist.clone(),
                };
                JumpItem::Online(song.clone(), line)
            })
            .collect();
        out.extend(online);
    }
    let lower = q.to_lowercase();
    out.extend(
        state
            .data
            .playlists
            .iter()
            .filter(|p| p.playlist.name.to_lowercase().contains(&lower))
            .take(PLAYLISTS)
            .map(|p| {
                let n = p.song_count;
                JumpItem::Playlist(
                    p.playlist.clone(),
                    format!("{n} {}", if n == 1 { "song" } else { "songs" }),
                )
            }),
    );
    out.extend(
        go_to()
            .into_iter()
            .filter(|(name, _)| name.to_lowercase().contains(&lower))
            .take(GROUP_MAX)
            .map(|(name, r)| JumpItem::GoTo(name, r)),
    );
    out.push(JumpItem::SearchFor(q.to_string()));
    out
}

fn play_one(song: Song, from: &str) -> Effect {
    Effect::Player(Command::PlayList {
        songs: vec![QueueSong::from(song)],
        start: 0,
        from: Some(from.into()),
    })
}

// returns what opening the page needs, like a found page's load
fn nav(state: &mut AppState, n: NavMsg) -> Vec<Effect> {
    crate::update(state, AppMsg::Nav(n))
}

/// The results for the shown search are fetched once per `(term, kind, run)`.
fn ask(state: &mut AppState) -> Vec<Effect> {
    let st = &state.pages.search;
    if st.term.is_empty() {
        return vec![];
    }
    let key = LoadKey::Search {
        q: st.term.clone(),
        kind: st.kind,
        run: st.run,
    };
    if state.loaded.start(&key) {
        vec![Effect::Load(key)]
    } else {
        vec![]
    }
}

fn remember(state: &mut AppState, q: &str) {
    let st = &mut state.pages.search;
    st.recent = add_recent(&st.recent, q);
}

/// Runs a search: the words become the term, the run counter grows and the Search tab opens.
fn run_search(state: &mut AppState, words: &str) -> Vec<Effect> {
    let mut fx = search(words);
    if fx.is_empty() {
        return fx;
    }
    remember(state, words);
    let st = &mut state.pages.search;
    st.term = words.trim().to_string();
    st.field = st.term.clone();
    st.run += 1;
    st.open_list = false;
    st.sel = None;
    fx.extend(ask(state));
    fx.extend(nav(state, NavMsg::Tab(Route::Search)));
    fx
}

fn close_and_clear(state: &mut AppState) {
    let st = &mut state.pages.search;
    st.field.clear();
    st.open_list = false;
    st.sel = None;
}

fn pick(state: &mut AppState, item: JumpItem) -> Vec<Effect> {
    match item {
        JumpItem::Suggest(q) | JumpItem::SearchFor(q) => run_search(state, &q),
        JumpItem::Song(s, _) | JumpItem::Online(s, _) => {
            close_and_clear(state);
            vec![play_one(s, "Search")]
        }
        JumpItem::Artist(link, _) => {
            close_and_clear(state);
            nav(state, NavMsg::Go(Route::Found(link)))
        }
        JumpItem::Playlist(p, _) => {
            close_and_clear(state);
            nav(state, NavMsg::Go(Route::Playlist(p.id)))
        }
        JumpItem::GoTo(_, route) => {
            close_and_clear(state);
            if route == Route::Search {
                state.pages.search.term.clear();
            }
            let tab = matches!(
                route,
                Route::Home | Route::Library(_) | Route::Radio | Route::Settings | Route::Search
            );
            nav(state, if tab { NavMsg::Tab(route) } else { NavMsg::Go(route) })
        }
    }
}

/// The songs on screen: on this computer first (songs kind only), then the fetched ones.
fn shown_songs(state: &AppState) -> (Vec<Song>, Vec<Song>) {
    let st = &state.pages.search;
    let local = if st.kind == SearchKind::Songs {
        local_matches(&state.data.folder_songs, &st.term, LOCAL_RESULTS)
    } else {
        vec![]
    };
    let key = LoadKey::Search {
        q: st.term.clone(),
        kind: st.kind,
        run: st.run,
    };
    let remote = match state.loaded.get(&key) {
        Load::Ready(LoadValue::Tracks(t)) => t
            .iter()
            .map(|t| {
                let mut s = t.song.clone();
                if s.album.is_none() {
                    s.album = t.album.clone();
                }
                s
            })
            .collect(),
        _ => vec![],
    };
    (local, remote)
}

pub(crate) fn update(state: &mut AppState, m: Msg) -> Vec<Effect> {
    match m {
        Msg::Edit(s) => {
            let st = &mut state.pages.search;
            st.field = s;
            st.open_list = true;
            st.sel = None;
            vec![]
        }
        Msg::Submit => {
            let w = state.pages.search.field.clone();
            run_search(state, &w)
        }
        Msg::Clear => {
            let st = &mut state.pages.search;
            st.field.clear();
            st.term.clear();
            st.sel = None;
            vec![]
        }
        Msg::Kind(k) => {
            state.pages.search.kind = k;
            ask(state)
        }
        Msg::Retry => {
            state.pages.search.run += 1;
            ask(state)
        }
        Msg::Recent(q) => run_search(state, &q),
        Msg::ForgetRecent(q) => {
            state.pages.search.recent.retain(|r| *r != q);
            vec![Effect::Pref(Pref::RecentSearchRemove(q))]
        }
        Msg::ClearRecent => {
            state.pages.search.recent.clear();
            vec![Effect::Pref(Pref::RecentSearchClear)]
        }
        Msg::ListMove(by) => {
            let n = jump_items(state, &state.pages.search.field).len() as i32;
            let st = &mut state.pages.search;
            if n > 0 {
                let at = st.sel.map_or(if by > 0 { -1 } else { n }, |s| s as i32);
                st.sel = Some((at + by).clamp(0, n - 1) as usize);
            }
            vec![]
        }
        Msg::ListPick => {
            let items = jump_items(state, &state.pages.search.field);
            match state.pages.search.sel.and_then(|i| items.into_iter().nth(i)) {
                Some(item) => pick(state, item),
                None => update(state, Msg::Submit),
            }
        }
        Msg::Pick(i) => {
            state.pages.search.sel = Some(i);
            update(state, Msg::ListPick)
        }
        Msg::OpenMood(name) => crate::pages::mood::update(state, crate::pages::mood::Msg::Open(name)),
        Msg::OpenRadio => nav(state, NavMsg::Tab(Route::Radio)),
        Msg::Play(i) => {
            let (local, remote) = shown_songs(state);
            let term = state.pages.search.term.clone();
            if i < local.len() {
                return vec![Effect::Player(Command::PlayList {
                    songs: local.into_iter().map(QueueSong::from).collect(),
                    start: i,
                    from: Some("Search".into()),
                })];
            }
            let start = i - local.len();
            if start >= remote.len() {
                return vec![];
            }
            vec![Effect::Player(Command::PlayList {
                songs: remote.into_iter().map(QueueSong::from).collect(),
                start,
                from: Some(format!("Search “{term}”")),
            })]
        }
        Msg::OpenPage(link) => nav(state, NavMsg::Go(Route::Found(link))),
        Msg::Save(i) => {
            let (local, remote) = shown_songs(state);
            match local.into_iter().chain(remote).nth(i) {
                Some(s) if !s.id.is_local() && !state.data.saved_ids.contains(&s.id) => vec![Effect::Save(s)],
                _ => vec![],
            }
        }
        Msg::Menu(i, at) => {
            let (local, remote) = shown_songs(state);
            local.into_iter().chain(remote).nth(i).map_or(vec![], |song| {
                vec![Effect::Dialog(Dialog::SongMenu {
                    song,
                    extra: vec![],
                    at,
                })]
            })
        }
        Msg::CloseList => {
            let st = &mut state.pages.search;
            st.open_list = false;
            st.sel = None;
            vec![]
        }
        Msg::OpenList => {
            state.pages.search.open_list = true;
            vec![]
        }
        Msg::Focus => {
            let st = &mut state.pages.search;
            st.want_focus = true;
            st.open_list = true;
            vec![]
        }
        Msg::FocusTaken => {
            state.pages.search.want_focus = false;
            vec![]
        }
        Msg::Recents(list) => {
            state.pages.search.recent = list;
            vec![]
        }
        Msg::Ask => ask(state),
        Msg::AskSuggest(q) => {
            let key = LoadKey::Suggest(q.trim().to_string());
            if !q.trim().is_empty() && state.loaded.start(&key) {
                vec![Effect::Load(key)]
            } else {
                vec![]
            }
        }
    }
}

/// `LoadKey::Search` and `LoadKey::Suggest`.
pub(crate) fn run_load(s: &Services, key: LoadKey) {
    let (catalog, post) = (s.catalog.clone(), s.post.clone());
    s.rt.spawn(async move {
        let got = match &key {
            LoadKey::Search { q, kind, .. } => match kind {
                SearchKind::Songs | SearchKind::Videos => catalog
                    .search(q, *kind)
                    .await
                    .map(LoadValue::Tracks)
                    .map_err(|e| e.to_string()),
                _ => catalog
                    .search_pages(q, *kind)
                    .await
                    .map(LoadValue::Pages)
                    .map_err(|e| e.to_string()),
            },
            LoadKey::Suggest(q) => Ok(LoadValue::Suggestions(catalog.suggestions(q).await)),
            _ => return,
        };
        post.send(AppMsg::Loaded(key, got));
    });
}

// ---- drawing ----

/// The page: what it keeps between frames is the song rows it draws and when the field last changed.
pub struct SearchPage {
    edited_at: f32,
    asked: String,
    rows: Vec<Song>,
}

impl SearchPage {
    pub fn new() -> Self {
        Self {
            edited_at: f32::NEG_INFINITY,
            asked: String::new(),
            rows: vec![],
        }
    }
}

impl Default for SearchPage {
    fn default() -> Self {
        Self::new()
    }
}

fn send(cx: &mut AppCx, m: Msg) {
    cx.msg(AppMsg::Search(m));
}

/// ↑ and ↓ as steps. A plain arrow in a focused field belongs to the field (05 keeps it), so Alt with an arrow steps too.
fn list_step(ui: &mut Ui) -> i32 {
    let alt = |key| Shortcut {
        key,
        mods: Mods {
            alt: true,
            ..Mods::default()
        },
    };
    if ui.key_pressed(Key::Down) || ui.shortcut(&alt(Key::Down)) {
        1
    } else if ui.key_pressed(Key::Up) || ui.shortcut(&alt(Key::Up)) {
        -1
    } else {
        0
    }
}

fn small_group<'a>(ui: &Ui, title: &'static str, first: bool) -> El<'a> {
    text(title, TextStyle::albert(12.0, 400).color(ui.theme().ink(0.45)).lines(1)).margin(
        if first { 4.0 } else { 10.0 },
        0.0,
        4.0,
        12.0,
    )
}

fn jump_row<'a>(ui: &mut Ui, cx: &mut AppCx, rid: Id, i: usize, item: &JumpItem, typed: &str, on: bool) -> El<'a> {
    let th = *ui.theme();
    if ui.clicked(rid) {
        send(cx, Msg::Pick(i));
    }
    let lit = on || ui.hovered(rid);
    let base = row()
        .id(rid)
        .w_full()
        .align_center()
        .gap(14.0)
        .pad(9.0, 12.0, 9.0, 12.0)
        .radius(9.0)
        .bg(if lit { th.ink(0.07) } else { Color::TRANSPARENT })
        .cursor(Cursor::Pointer)
        .role(Role::Button);
    let search_icon = || icon("search", 16.0, th.ink(0.45));
    match item {
        JumpItem::Suggest(q) => {
            let (head, tail) = suggest_parts(typed, q);
            base.label(q.clone()).child(search_icon()).child(spans(
                vec![Span::new(head), Span::new(tail).weight(600).color(th.ink)],
                TextStyle::albert(15.0, 400).color(th.ink(0.7)).lines(1),
            ))
        }
        JumpItem::Artist(a, line) => base
            .label(a.name.clone())
            .pad(6.0, 12.0, 6.0, 12.0)
            .child(cover(ui, a.thumbnail_url.as_deref(), 36.0, 18.0, false))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(text(
                        a.name.clone(),
                        TextStyle::albert(15.0, 600).color(th.ink).lines(1),
                    ))
                    .child(text(
                        if line.is_empty() {
                            "Artist".to_string()
                        } else {
                            line.clone()
                        },
                        TextStyle::albert(12.0, 400).color(th.ink(0.5)).lines(1),
                    )),
            )
            .child(text("Open", TextStyle::albert(12.0, 400).color(th.ink(0.35)).lines(1))),
        JumpItem::Song(s, line) | JumpItem::Online(s, line) => base
            .label(s.title.clone())
            .pad(6.0, 12.0, 6.0, 12.0)
            .child(cover(ui, s.thumbnail_url.as_deref(), 36.0, 4.0, false))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(text(
                        s.title.clone(),
                        TextStyle::albert(15.0, 600).color(th.ink).lines(1),
                    ))
                    .child(text(
                        line.clone(),
                        TextStyle::albert(12.0, 400).color(th.ink(0.5)).lines(1),
                    )),
            )
            .child(text("Play", TextStyle::albert(12.0, 400).color(th.ink(0.35)).lines(1))),
        JumpItem::Playlist(p, hint) => base
            .label(p.name.clone())
            .child(icon("playlists", 16.0, th.ink(0.45)))
            .child(
                text(p.name.clone(), TextStyle::albert(15.0, 400).color(th.ink(0.7)).lines(1))
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(text(
                hint.clone(),
                TextStyle::albert(12.0, 400).color(th.ink(0.35)).lines(1),
            )),
        JumpItem::GoTo(name, _) => base
            .label(*name)
            .child(icon("search", 16.0, th.ink(0.45)))
            .child(text(*name, TextStyle::albert(15.0, 400).color(th.ink(0.7)).lines(1))),
        JumpItem::SearchFor(q) => base.label(format!("Search for {q}")).child(search_icon()).child(text(
            format!("Search for “{q}”"),
            TextStyle::albert(15.0, 400).color(th.ink(0.7)).lines(1),
        )),
    }
}

/// The list under the field.
fn jump_list<'a>(ui: &mut Ui, cx: &mut AppCx, items: &[JumpItem], typed: &str, sel: Option<usize>) -> El<'a> {
    let th = *ui.theme();
    let mut list = col()
        .id(id("search.list"))
        .cursor(engine::Cursor::Default)
        .absolute()
        .left(-14.0)
        .right(180.0)
        .top(76.0)
        .z(8)
        .pad(8.0, 8.0, 8.0, 8.0)
        .radius(12.0)
        .bg(th.pop)
        .shadow(Shadow::css(0.0, 24.0, 60.0, Color::rgba(0.0, 0.0, 0.0, 0.55)));
    let mut last = "";
    for (i, item) in items.iter().enumerate() {
        let g = item.group();
        if i > 0 && g != last {
            list = list.child(div().w_full().h(1.0).bg(th.ink(0.07)).margin(6.0, 8.0, 6.0, 8.0));
        }
        if g != last && !g.is_empty() {
            list = list.child(small_group(ui, g, i == 0));
        }
        last = g;
        list = list.child(jump_row(
            ui,
            cx,
            sub(id("search.list"), i as u64 + 1),
            i,
            item,
            typed,
            sel == Some(i),
        ));
    }
    list
}

fn idle_head<'a>(ui: &mut Ui, cx: &mut AppCx, recent: &[String]) -> El<'a> {
    let th = *ui.theme();
    let clear = id("search.clear_recent");
    if ui.clicked(clear) {
        send(cx, Msg::ClearRecent);
    }
    let head = row()
        .align_baseline()
        .gap(14.0)
        .margin(0.0, 0.0, 12.0, 0.0)
        .child(text(
            "Recent searches",
            TextStyle::manrope(15.0, 700).color(th.ink(0.6)).lines(1),
        ))
        .child(
            text(
                "Clear",
                TextStyle::albert(13.0, 400)
                    .color(if ui.hovered(clear) { th.ink } else { th.ink(0.45) })
                    .lines(1),
            )
            .id(clear)
            .cursor(Cursor::Pointer)
            .role(Role::Button)
            .label("Clear recent searches"),
        );
    let mut chips = row().wrap().gap(8.0);
    for (i, r) in recent.iter().enumerate() {
        let (cid, x) = (sub(id("search.chip"), i as u64), sub(id("search.chip_x"), i as u64));
        if ui.clicked(x) {
            send(cx, Msg::ForgetRecent(r.clone()));
        } else if ui.clicked(cid) {
            send(cx, Msg::Recent(r.clone()));
        }
        let lit = ui.hovered(cid) || ui.hovered(x);
        let forget = row()
            .id(x)
            .size(24.0, 24.0)
            .no_shrink()
            .circle()
            .align_center()
            .justify_center()
            .bg(if ui.hovered(x) { th.ink(0.1) } else { Color::TRANSPARENT })
            .cursor(Cursor::Pointer)
            .role(Role::Button)
            .label("Forget")
            .tooltip("Forget", None, Side::Top)
            .child(text("×", TextStyle::albert(16.0, 400).color(th.ink(0.5)).lines(1)));
        chips = chips.child(
            row()
                .id(cid)
                .h(36.0)
                .align_center()
                .gap(2.0)
                .pad(0.0, 6.0, 0.0, 14.0)
                .radius(18.0)
                .bg(th.ink(if lit { 0.11 } else { 0.07 }))
                .cursor(Cursor::Pointer)
                .role(Role::Button)
                .label(r.clone())
                .child(text(r.clone(), TextStyle::albert(14.0, 400).color(th.ink).lines(1)))
                .child(forget),
        );
    }
    col().child(head).child(chips)
}

fn mood_tile<'a>(ui: &mut Ui, cx: &mut AppCx, n: u64, m: &Mood) -> El<'a> {
    let (tid, name) = (sub(id("search.mood"), n), m.name);
    if ui.clicked(tid) {
        send(cx, Msg::OpenMood(name));
    }
    let hover = ui.flag(sub(tid, 1), ui.hovered(tid), Motion::small(ui.reduce_motion()));
    let white = |a: f32| Color::rgba(1.0, 1.0, 1.0, a);
    div()
        .id(tid)
        .h(92.0)
        .radius(10.0)
        .bg(Color::hex(m.color))
        .clip()
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(name)
        .child(
            mood_art(m.art, 92.0, Color::hex(m.color))
                .absolute()
                .right(0.0)
                .top(0.0),
        )
        .child(
            div()
                .absolute()
                .inset(0.0)
                .gradient(160.0, &[(0.0, white(0.08)), (1.0, Color::rgba(0.0, 0.0, 0.0, 0.35))]),
        )
        .child(
            text(
                m.line,
                TextStyle::albert(12.0, 400)
                    .color(white(0.8))
                    .line_height(1.35)
                    .lines(3),
            )
            .absolute()
            .left(16.0)
            .right(16.0)
            .top(14.0)
            .opacity(hover),
        )
        .child(
            text(name, TextStyle::manrope(17.0, 700).color(white(1.0)).lines(1))
                .absolute()
                .left(16.0)
                .bottom(14.0),
        )
}

fn radio_tile<'a>(ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
    let th = *ui.theme();
    let tid = id("search.radio");
    if ui.clicked(tid) {
        send(cx, Msg::OpenRadio);
    }
    let white = |a: f32| Color::rgba(1.0, 1.0, 1.0, a);
    div()
        .id(tid)
        .col_span(2)
        .h(92.0)
        .radius(10.0)
        .bg(th.accent)
        .clip()
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label("Radio")
        .child(div().absolute().inset(0.0).gradient(
            160.0,
            &[
                (0.0, white(0.1)),
                (1.0, Color::rgba(80.0 / 255.0, 20.0 / 255.0, 0.0, 0.45)),
            ],
        ))
        .child(
            col()
                .absolute()
                .left(16.0)
                .bottom(14.0)
                .child(text("Radio", TextStyle::manrope(20.0, 700).color(white(1.0)).lines(1)))
                .child(text(
                    "Live stations and nonstop mixes.",
                    TextStyle::albert(12.0, 400).color(white(0.85)).lines(1),
                )),
        )
        .child(icon("radio", 26.0, white(1.0)).absolute().right(16.0).bottom(16.0))
}

fn idle<'a>(ui: &mut Ui, cx: &mut AppCx, recent: &[String]) -> El<'a> {
    let mut tiles = vec![radio_tile(ui, cx)];
    for (n, m) in MOODS.iter().enumerate() {
        tiles.push(mood_tile(ui, cx, n as u64, m));
    }
    col()
        .w_full()
        .margin(40.0, 0.0, 0.0, 0.0)
        .child_if(!recent.is_empty(), || idle_head(ui, cx, recent))
        .child(
            row()
                .w_full()
                .grid(&[Track::MinZeroFr(1.0); 6])
                .gap(MOOD_GAP)
                .margin(if recent.is_empty() { 0.0 } else { 40.0 }, 0.0, 0.0, 0.0)
                .children(tiles),
        )
}

fn message<'a>(ui: &Ui, lead: Option<El<'a>>, words: String) -> El<'a> {
    let th = *ui.theme();
    row()
        .align_center()
        .pad(60.0, 0.0, 0.0, 46.0)
        .child_opt(lead)
        .child(text(words, TextStyle::albert(15.0, 400).color(th.ink(0.6))))
}

fn searching<'a>(ui: &mut Ui) -> El<'a> {
    let d = dots(ui);
    message(ui, Some(d), "Searching…".into())
}

fn dots<'a>(ui: &mut Ui) -> El<'a> {
    let th = *ui.theme();
    // pulses even under reduce motion: it is the only sign that something is happening
    ui.keep_moving();
    let t = ui.time();
    row().gap(5.0).margin(0.0, 12.0, 0.0, 0.0).children((0..3).map(|i| {
        let beat = ((t - i as f32 * 0.15) * std::f32::consts::TAU).cos() * 0.5 + 0.5;
        div().size(5.0, 5.0).radius(2.5).bg(th.ink(0.2 + 0.3 * beat))
    }))
}

fn group_heading<'a>(ui: &Ui, title: &'static str, first: bool) -> El<'a> {
    text(title, TextStyle::albert(12.0, 400).color(ui.theme().ink(0.45)).lines(1)).margin(
        if first { 0.0 } else { 26.0 },
        0.0,
        6.0,
        0.0,
    )
}

fn kind_bar<'a>(ui: &mut Ui, cx: &mut AppCx, now: SearchKind) -> El<'a> {
    let th = *ui.theme();
    let mut bar = row().gap(26.0).margin(22.0, 0.0, 26.0, 0.0);
    for (n, k) in KINDS.into_iter().enumerate() {
        let kid = sub(id("search.kind"), n as u64);
        if ui.clicked(kid) {
            send(cx, Msg::Kind(k));
        }
        let on = k == now;
        let color = if on || ui.hovered(kid) { th.ink } else { th.ink(0.5) };
        bar = bar.child(
            col()
                .id(kid)
                .cursor(Cursor::Pointer)
                .role(Role::Tab)
                .label(k.label())
                .child(text(k.label(), TextStyle::albert(15.0, 600).color(color).lines(1)))
                .child(div().h(2.0).radius(1.0).margin(4.0, 0.0, 0.0, 0.0).bg(if on {
                    th.ink
                } else {
                    Color::TRANSPARENT
                })),
        );
    }
    bar
}

fn song_rows<'a>(ui: &mut Ui, cx: &mut AppCx, songs: &'a [Song], local: usize, kind: SearchKind) -> El<'a> {
    let st = cx.state;
    let th = *ui.theme();
    let now = st.player.current().map(|s| s.id.clone());
    let mut list = col().w_full();
    for (i, s) in songs.iter().enumerate() {
        if i == 0 && local > 0 {
            list = list.child(group_heading(ui, "On this computer", true));
        }
        if i == local && local > 0 {
            list = list.child(group_heading(ui, "From YouTube", false));
        }
        if i == 0 && local == 0 && kind == SearchKind::Videos {
            list = list.child(group_heading(ui, "Official videos first", true));
        }
        let args = SongRowArgs {
            id: sub(id("search.row"), i as u64),
            song: s,
            index: i,
            now: now.as_ref() == Some(&s.id),
            playing: st.player.playing,
            saved: st.data.saved_ids.contains(&s.id),
            download: st
                .data
                .downloads
                .get(&s.id.0)
                .cloned()
                .unwrap_or(audio::DownloadState::Idle),
            uncopied: None,
            select: None,
            handle: false,
            with_cover: true,
            save_button: true,
            compact: false,
        };
        let (el, r) = song_row(ui, cx, &args);
        if r.play {
            send(cx, Msg::Play(i));
        }
        if let Some(at) = r.menu {
            send(cx, Msg::Menu(i, at));
        }
        if r.save {
            send(cx, Msg::Save(i));
        }
        list = list.child(el);
    }
    let _ = th;
    list
}

/// `open` makes the message a click on a tile sends; `name` keeps the ids of two pages' grids apart.
pub(crate) fn page_tiles<'a>(
    ui: &mut Ui,
    cx: &mut AppCx,
    links: &[PageLink],
    name: &'static str,
    open: fn(PageLink) -> AppMsg,
) -> El<'a> {
    let th = *ui.theme();
    let gid = id(name);
    let width = ui.rect(gid).map(|r| r.w);
    if width.is_none() {
        ui.keep_moving();
    }
    let gap = 24.0;
    let size = ((width.unwrap_or(1000.0) - gap * (TILE_COLUMNS as f32 - 1.0)) / TILE_COLUMNS as f32).max(60.0);
    let items: Vec<El<'a>> = links
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let cid = sub(gid, i as u64 + 1);
            if ui.clicked(cid) {
                cx.msg(open(l.clone()));
            }
            let round = l.kind == SearchKind::Artists;
            let art = cover(
                ui,
                l.thumbnail_url.as_deref(),
                size,
                if round { size / 2.0 } else { 6.0 },
                true,
            );
            let lit = ui.flag(sub(cid, 1), ui.hovered(cid), Motion::small(ui.reduce_motion()));
            let lines = col()
                .gap(0.0)
                .child(
                    text(l.name.clone(), TextStyle::albert(14.0, 600).color(th.ink).lines(1))
                        .margin(12.0, 0.0, 2.0, 0.0),
                )
                .child(text(
                    tile_line(l),
                    TextStyle::albert(12.0, 400).color(th.ink(0.5)).lines(1),
                ));
            col()
                .id(cid)
                .min_w(0.0)
                .cursor(Cursor::Pointer)
                .role(Role::Button)
                .label(l.name.clone())
                .child(art.translate(0.0, -2.0 * lit))
                .child(if round { lines.align_center() } else { lines })
        })
        .collect();
    row()
        .passive(gid)
        .w_full()
        .grid(&[Track::MinZeroFr(1.0); TILE_COLUMNS])
        .gap_xy(28.0, gap)
        .children(items)
}

/// The kinds bar and what the search found.
fn results<'a>(ui: &mut Ui, cx: &mut AppCx, songs: &'a [Song], local: usize) -> El<'a> {
    let st = &cx.state.pages.search;
    let key = LoadKey::Search {
        q: st.term.clone(),
        kind: st.kind,
        run: st.run,
    };
    let kind = st.kind;
    let body = match cx.state.loaded.get(&key) {
        Load::Missing => {
            send(cx, Msg::Ask);
            searching(ui)
        }
        Load::Loading => searching(ui),
        Load::Failed(_) => {
            let th = *ui.theme();
            let retry = id("search.retry");
            if ui.clicked(retry) {
                send(cx, Msg::Retry);
            }
            col()
                .pad(60.0, 0.0, 0.0, 46.0)
                .child(text(FAIL_TEXT, TextStyle::albert(15.0, 400).color(th.ink(0.6))))
                .child(
                    text("Try again", TextStyle::albert(15.0, 600).color(th.ink).lines(1))
                        .id(retry)
                        .margin(14.0, 0.0, 0.0, 0.0)
                        .self_start()
                        .cursor(Cursor::Pointer)
                        .role(Role::Button)
                        .label("Try again"),
                )
        }
        Load::Ready(LoadValue::Tracks(_)) if songs.is_empty() => message(ui, None, empty_text(kind)),
        Load::Ready(LoadValue::Tracks(_)) => song_rows(ui, cx, songs, local, kind),
        Load::Ready(LoadValue::Pages(links)) if links.is_empty() => message(ui, None, empty_text(kind)),
        Load::Ready(LoadValue::Pages(links)) => {
            let links = links.clone();
            page_tiles(ui, cx, &links, "search.tiles", |l| AppMsg::Search(Msg::OpenPage(l)))
        }
        Load::Ready(_) => message(ui, None, empty_text(kind)),
    };
    col().w_full().child(kind_bar(ui, cx, kind)).child(body)
}

impl Page for SearchPage {
    fn view<'a>(&'a mut self, ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
        let th = *ui.theme();
        let st = &cx.state.pages.search;
        let fid = id("search.field");

        // the saved list is the store's; mirror it into the state for the list's rows
        let recent = cx.store.recent_searches.list();
        if recent != st.recent {
            send(cx, Msg::Recents(recent.clone()));
        }
        if st.want_focus {
            ui.focus(fid);
            ui.select_all(fid);
            send(cx, Msg::FocusTaken);
        }

        let mut value = st.field.clone();
        let opts = FieldOpts {
            placeholder: "Find any song",
            style: TextStyle::manrope(42.0, 700).color(th.ink),
            ..Default::default()
        };
        let (field, out) = text_field(ui, fid, &mut value, opts);
        let focused = ui.is_focused(fid);
        let was = std::mem::replace(ui.memory::<bool>(sub(fid, 9)), focused);
        if focused && !was {
            send(cx, Msg::OpenList);
        }
        if value != st.field {
            self.edited_at = ui.time();
            send(cx, Msg::Edit(value.clone()));
        }
        if out.submitted {
            send(cx, if st.sel.is_some() { Msg::ListPick } else { Msg::Submit });
        }
        if out.cancelled {
            send(cx, Msg::CloseList);
        }
        let step = list_step(ui);
        if step != 0 {
            send(cx, Msg::ListMove(step));
        }

        // suggested searches wait until the typing has rested
        let typed = st.field.trim().to_string();
        if focused && !typed.is_empty() {
            let wait = SUGGEST_WAIT - (ui.time() - self.edited_at);
            if wait > 0.0 {
                ui.wake_in(Duration::from_secs_f32(wait));
            } else if self.asked != typed {
                self.asked = typed.clone();
                send(cx, Msg::AskSuggest(typed.clone()));
            }
        }

        // the list stays while one of its rows is being pressed, though the press took the keyboard from the field
        let list_id = id("search.list");
        // the rows sit on top of the list, so ask whether the pointer is inside it rather than hovered()
        let over_list = matches!((ui.rect(list_id), ui.pointer()), (Some(r), Some((x, y))) if r.contains(x, y));
        let show_list = st.open_list && (focused || over_list);
        let items = if show_list {
            jump_items(cx.state, &st.field)
        } else {
            vec![]
        };
        let list = (show_list && !items.is_empty()).then(|| jump_list(ui, cx, &items, &typed, st.sel));

        // the field with its line
        let clear = id("search.clear");
        if ui.clicked(clear) {
            send(cx, Msg::Clear);
            send(cx, Msg::Focus);
        }
        let line = ui.anim_color(
            sub(fid, 7),
            if focused { th.ink(0.4) } else { th.ink(0.14) },
            Motion::small(ui.reduce_motion()),
        );
        // results with an empty field still get the ×, or nothing leads back to the moods
        let empty = st.field.is_empty() && st.term.is_empty();
        let clear_el = (!empty).then(|| {
            row()
                .id(clear)
                .size(32.0, 32.0)
                .no_shrink()
                .circle()
                .align_center()
                .justify_center()
                .bg(if ui.hovered(clear) {
                    th.ink(0.08)
                } else {
                    Color::TRANSPARENT
                })
                .cursor(Cursor::Pointer)
                .role(Role::Button)
                .label("Clear")
                .tooltip("Clear", None, Side::Top)
                .child(text(
                    "×",
                    TextStyle::albert(20.0, 400)
                        .color(if ui.hovered(clear) { th.ink } else { th.ink(0.5) })
                        .lines(1),
                ))
        });
        let cap = empty.then(|| kbd(ui, "C K", false));
        let bar = row()
            .w_full()
            .align_center()
            .gap(18.0)
            .pad(0.0, 0.0, 16.0, 0.0)
            .hairline(Side::Bottom, line)
            .child(icon("search", 30.0, th.ink(0.5)).no_shrink())
            .child(div().grow(1.0).min_w(0.0).child(field))
            .child_opt(clear_el)
            .child_opt(cap);
        let head = col().w_full().child(bar);

        // below the field
        let term = st.term.clone();
        let rows = &mut self.rows;
        let (local, remote) = shown_songs(cx.state);
        let local_n = local.len();
        *rows = local.into_iter().chain(remote).collect();
        let rows: &'a [Song] = rows;
        let below = if term.is_empty() {
            idle(ui, cx, &cx.state.pages.search.recent.clone())
        } else {
            results(ui, cx, rows, local_n)
        };
        // the list is a sibling of what's below, not of the field, so its z puts it over the page
        col().w_full().child(head).child(below).child_opt(list)
    }
}

#[cfg(test)]
mod suggest_tests {
    use crate::testkit::Harness;
    use crate::{Msg as AppMsg, NavMsg, Route};

    #[test]
    fn typing_brings_suggestions() {
        let mut h = Harness::start(1280, 800);
        h.post(AppMsg::Nav(NavMsg::Go(Route::Search)));
        h.click(engine::id("search.field"));
        h.type_text("frank");
        h.wait_until("suggestions loaded", |h| {
            matches!(
                h.state.loaded.get(&crate::LoadKey::Suggest("frank".into())),
                crate::Load::Ready(_)
            )
        });
        let items = super::jump_items(&h.state, "frank");
        assert!(matches!(items.first(), Some(super::JumpItem::Suggest(_))), "{items:?}");
        assert!(
            items.iter().any(|i| matches!(i, super::JumpItem::Online(..))),
            "{items:?}"
        );
        // pressing a suggestion searches for it (the press takes focus from the field; the list must stay until release)
        let super::JumpItem::Suggest(q) = items[0].clone() else {
            unreachable!()
        };
        h.frame();
        h.click(engine::sub(engine::id("search.list"), 1));
        assert_eq!(h.state.pages.search.field, q);
    }
}
