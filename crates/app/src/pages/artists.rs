//! Your artists and the artist picker (`Route::Artists`; 07's first launch opens it with `first = true`).

use crate::widgets::cover;
use crate::{AppCx, AppState, Effect, Load, LoadKey, LoadValue, Msg as AppMsg, NavMsg, Page, Pref, Services};
use engine::widgets::{FieldOpts, text_field};
use engine::{Cursor, El, Role, Side, TextStyle, Ui, col, div, icon, id, row, sub, text};
use std::time::Duration;
use store::{MIN_ARTISTS, PickedArtist, STARTER_ARTISTS};

const WAIT: Duration = Duration::from_millis(400);
const SHOWN: usize = 12;
/// Starter lookups running at once.
const AT_ONCE: usize = 3;

/// What the picker keeps in the app state.
#[derive(Debug, Default)]
pub struct ArtistsState {
    pub first: bool,
    pub picked: Vec<PickedArtist>,
    pub query: String,
    /// Grows with every edit; a wait only counts when no later edit came.
    pub edits: u32,
    /// The words the shown results are for.
    pub asked: Option<String>,
    /// The artists in Settings, as of the last frame.
    pub settings: Vec<PickedArtist>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// The page opened: what Settings has now.
    Open {
        first: bool,
        settings: Vec<PickedArtist>,
    },
    Settings(Vec<PickedArtist>),
    Edit(String),
    /// The wait after edit number `n` is over.
    Searched(u32),
    /// Start the starters' lookups that are due.
    Pump,
    Toggle(PickedArtist),
    Done,
}

/// Add the artist, or take it out when its name (trimmed, any case) is already there.
pub fn toggle_pick(picked: &[PickedArtist], a: &PickedArtist) -> Vec<PickedArtist> {
    if picked.iter().any(|p| p.key() == a.key()) {
        picked.iter().filter(|p| p.key() != a.key()).cloned().collect()
    } else {
        picked.iter().cloned().chain([a.clone()]).collect()
    }
}

/// What Done saves: Settings' copy of an artist it has already (Home may have found its page meanwhile), the pick otherwise.
pub fn done(picked: &[PickedArtist], settings_artists: &[PickedArtist]) -> Vec<PickedArtist> {
    picked
        .iter()
        .map(|p| {
            settings_artists
                .iter()
                .find(|s| s.key() == p.key())
                .unwrap_or(p)
                .clone()
        })
        .collect()
}

/// A search needs a letter or a digit.
pub fn searchable(q: &str) -> bool {
    q.chars().any(char::is_alphanumeric)
}

fn needed(first: bool) -> usize {
    if first { MIN_ARTISTS } else { 0 }
}

/// The starters whose pages should be looked up now: up to three at a time.
pub fn next_lookups(state: &AppState) -> Vec<String> {
    let key = |n: &str| LoadKey::ArtistLookup(n.into());
    let busy = STARTER_ARTISTS
        .iter()
        .filter(|n| matches!(state.loaded.get(&key(n)), Load::Loading))
        .count();
    STARTER_ARTISTS
        .iter()
        .filter(|n| matches!(state.loaded.get(&key(n)), Load::Missing))
        .take(AT_ONCE.saturating_sub(busy))
        .map(|n| n.to_string())
        .collect()
}

/// The starter list, each with its page and picture once looked up.
pub fn starters(state: &AppState) -> Vec<PickedArtist> {
    STARTER_ARTISTS
        .iter()
        .map(|n| match state.loaded.get(&LoadKey::ArtistLookup(n.to_string())) {
            Load::Ready(LoadValue::Link(Some(l))) => PickedArtist {
                name: n.to_string(),
                url: l.url.clone(),
                thumbnail_url: l.thumbnail_url.clone(),
            },
            _ => PickedArtist {
                name: n.to_string(),
                url: String::new(),
                thumbnail_url: None,
            },
        })
        .collect()
}

/// The search's artists (12 at most).
pub fn results(state: &AppState) -> Load<Vec<PickedArtist>> {
    let Some(q) = &state.pages.artists.asked else {
        return Load::Missing;
    };
    match state.loaded.get(&LoadKey::ArtistSearch(q.clone())) {
        Load::Ready(LoadValue::Pages(l)) => Load::Ready(
            l.iter()
                .take(SHOWN)
                .map(|l| PickedArtist {
                    name: l.name.clone(),
                    url: l.url.clone(),
                    thumbnail_url: l.thumbnail_url.clone(),
                })
                .collect(),
        ),
        Load::Ready(_) | Load::Missing => Load::Missing,
        Load::Loading => Load::Loading,
        Load::Failed(e) => Load::Failed(e),
    }
}

pub(crate) fn update(state: &mut AppState, m: Msg) -> Vec<Effect> {
    match m {
        Msg::Open { first, settings } => {
            state.pages.artists = ArtistsState {
                first,
                picked: if first { vec![] } else { settings.clone() },
                settings,
                ..Default::default()
            };
            vec![]
        }
        Msg::Settings(s) => {
            let st = &mut state.pages.artists;
            let before = std::mem::replace(&mut st.settings, s);
            // a sync can change the list while the picker is open
            let has = |list: &[PickedArtist], a: &PickedArtist| list.iter().any(|x| x.key() == a.key());
            let (picked, now) = (&mut st.picked, &st.settings);
            picked.retain(|a| has(now, a) || !has(&before, a));
            for a in now.iter().filter(|a| !has(&before, a)) {
                if !has(picked, a) {
                    picked.push(a.clone());
                }
            }
            vec![]
        }
        Msg::Edit(q) => {
            let st = &mut state.pages.artists;
            st.edits += 1;
            if !searchable(&q) {
                st.asked = None;
            }
            st.query = q;
            if searchable(&st.query) {
                vec![Effect::After(WAIT, Box::new(AppMsg::Artists(Msg::Searched(st.edits))))]
            } else {
                vec![]
            }
        }
        Msg::Searched(n) => {
            let st = &mut state.pages.artists;
            let q = st.query.trim().to_string();
            if n != st.edits || !searchable(&q) {
                return vec![];
            }
            st.asked = Some(q.clone());
            let key = LoadKey::ArtistSearch(q);
            if state.loaded.start(&key) {
                vec![Effect::Load(key)]
            } else {
                vec![]
            }
        }
        Msg::Pump => next_lookups(state)
            .into_iter()
            .map(LoadKey::ArtistLookup)
            .filter(|k| state.loaded.start(k))
            .map(Effect::Load)
            .collect(),
        Msg::Toggle(a) => {
            let st = &mut state.pages.artists;
            st.picked = toggle_pick(&st.picked, &a);
            vec![]
        }
        Msg::Done => {
            let st = &state.pages.artists;
            if st.picked.len() < needed(st.first) {
                return vec![];
            }
            let mut fx = vec![Effect::Pref(Pref::Artists {
                before: st.settings.clone(),
                after: done(&st.picked, &st.settings),
            })];
            if !st.first {
                fx.extend(crate::update(state, AppMsg::Nav(NavMsg::Back)));
            }
            fx
        }
    }
}

/// `LoadKey::ArtistSearch`.
pub(crate) fn run_load(s: &Services, key: LoadKey) {
    let (catalog, post) = (s.catalog.clone(), s.post.clone());
    s.rt.spawn(async move {
        let LoadKey::ArtistSearch(q) = &key else { return };
        let got = catalog
            .search_pages(q, sources::SearchType::Artists)
            .await
            .map(LoadValue::Pages)
            .map_err(|e| e.to_string());
        post.send(AppMsg::Loaded(key, got));
    });
}

/// Runs after Done on a first launch.
pub type DoneFn = Box<dyn FnOnce(&mut AppCx) + Send>;

pub struct ArtistPicker {
    pub first: bool,
    pub done: Option<DoneFn>,
    pub starters: Vec<PickedArtist>,
    pub results: Load<Vec<PickedArtist>>,
    opened: bool,
}

impl ArtistPicker {
    /// `done` runs after Done saved the artists on a first launch; from Home the page just goes Back.
    pub fn new(first: bool, done: impl FnOnce(&mut AppCx) + Send + 'static) -> Self {
        Self {
            first,
            done: Some(Box::new(done)),
            starters: vec![],
            results: Load::Missing,
            opened: false,
        }
    }
}

fn send(cx: &mut AppCx, m: Msg) {
    cx.msg(AppMsg::Artists(m));
}

fn note<'a>(ui: &Ui, words: &'static str) -> El<'a> {
    text(words, TextStyle::albert(14.0, 400).color(ui.theme().ink(0.5))).margin(16.0, 0.0, 0.0, 0.0)
}

/// A round artist to tick: a ring in the accent colour when picked.
fn circle<'a>(ui: &mut Ui, cx: &mut AppCx, key: &'static str, i: usize, a: &PickedArtist, on: bool) -> El<'a> {
    let th = *ui.theme();
    let cid = sub(id(key), i as u64);
    if ui.clicked(cid) {
        send(cx, Msg::Toggle(a.clone()));
    }
    let photo = cover(ui, a.thumbnail_url.as_deref(), 100.0, 50.0, true).opacity(if on { 1.0 } else { 0.8 });
    let mut frame = div()
        .size(108.0, 108.0)
        .no_shrink()
        .radius(54.0)
        .align_center()
        .justify_center()
        .child(photo);
    if on {
        frame = frame.border(3.0, th.accent);
    }
    let mut style = TextStyle::albert(14.0, if on { 700 } else { 600 })
        .color(if on { th.accent } else { th.ink })
        .lines(2);
    style.align = engine::Align::Center;
    col()
        .id(cid)
        .w(120.0)
        .no_shrink()
        .align_center()
        .gap(8.0)
        .pad(4.0, 0.0, 4.0, 0.0)
        .radius(12.0)
        .cursor(Cursor::Pointer)
        .role(Role::Toggle)
        .label(a.name.clone())
        .child(frame)
        .child(text(a.name.clone(), style))
}

fn wrap<'a>(cells: Vec<El<'a>>) -> El<'a> {
    row().w_full().wrap().gap_xy(14.0, 14.0).children(cells)
}

impl Page for ArtistPicker {
    fn view<'a>(&'a mut self, ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
        let th = *ui.theme();
        let now = cx.settings.picked_artists();
        if !self.opened {
            self.opened = true;
            send(
                cx,
                Msg::Open {
                    first: self.first,
                    settings: now.clone(),
                },
            );
        } else if now != cx.state.pages.artists.settings {
            send(cx, Msg::Settings(now));
        }
        if !next_lookups(cx.state).is_empty() {
            send(cx, Msg::Pump);
        }
        let st = &cx.state.pages.artists;
        let first = self.first;
        let (picked, query) = (st.picked.clone(), st.query.clone());
        self.starters = starters(cx.state);
        self.results = results(cx.state);
        let is_on = |a: &PickedArtist| picked.iter().any(|p| p.key() == a.key());
        let enough = picked.len() >= needed(first);

        // the header
        let back = id("artists.back");
        if ui.clicked(back) {
            cx.msg(AppMsg::Nav(NavMsg::Back));
        }
        let back_color = th.ink(if ui.hovered(back) { 1.0 } else { 0.55 });
        let back_link = (!first).then(|| {
            row()
                .id(back)
                .self_start()
                .align_center()
                .gap(4.0)
                .margin(0.0, 0.0, 14.0, 0.0)
                .cursor(Cursor::Pointer)
                .role(Role::Button)
                .label("Back")
                .tooltip("Back", None, Side::Bottom)
                .child(icon("back", 16.0, back_color))
                .child(text("Back", TextStyle::albert(13.0, 500).color(back_color)))
        });
        let done_id = id("artists.done");
        if enough && ui.clicked(done_id) {
            send(cx, Msg::Done);
            if first && let Some(f) = self.done.take() {
                f(cx);
            }
        }
        let lit = enough && ui.hovered(done_id);
        let pill = row()
            .id(done_id)
            .h(40.0)
            .pad(0.0, 24.0, 0.0, 24.0)
            .align_center()
            .no_shrink()
            .radius(20.0)
            .bg(th.accent.with_alpha(if !enough {
                0.35
            } else if lit {
                0.9
            } else {
                1.0
            }))
            .cursor(if enough { Cursor::Pointer } else { Cursor::Default })
            .role(Role::Button)
            .label("Done")
            .child(text("Done", TextStyle::albert(14.0, 700).color(th.on_accent).lines(1)));
        let (title, line) = if first {
            (
                "Pick your artists",
                format!("Pick at least {MIN_ARTISTS}. Home is made from them, and you can change them later."),
            )
        } else {
            ("Your artists", "Home shows these, and a few songs from each.".into())
        };
        let head = row()
            .w_full()
            .align_center()
            .gap(24.0)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(text(title, TextStyle::manrope(46.0, 800).color(th.ink).lines(1)))
                    .child(text(line, TextStyle::albert(15.0, 400).color(th.ink(0.6))).margin(6.0, 0.0, 0.0, 0.0)),
            )
            .child(pill);

        // the search field
        let fid = id("artists.search");
        let mut value = query.clone();
        let (field, _) = text_field(
            ui,
            fid,
            &mut value,
            FieldOpts {
                placeholder: "Find an artist",
                style: TextStyle::albert(17.0, 500).color(th.ink),
                ..Default::default()
            },
        );
        if value != query {
            send(cx, Msg::Edit(value));
        }
        let count = if first && !enough {
            format!("{} picked · {} more to go", picked.len(), MIN_ARTISTS - picked.len())
        } else {
            format!("{} picked", picked.len())
        };
        let bar = row()
            .w_full()
            .align_center()
            .gap(16.0)
            .margin(22.0, 0.0, 0.0, 0.0)
            .pad(10.0, 16.0, 10.0, 16.0)
            .radius(14.0)
            .border(1.0, th.ink(0.14))
            .child(icon("search", 18.0, th.ink(0.5)).no_shrink())
            .child(div().grow(1.0).min_w(0.0).child(field))
            .child(text(count, TextStyle::albert(13.0, 400).color(th.ink(0.5)).lines(1)).no_shrink());

        // what the search found
        let found = match &self.results {
            Load::Missing => None,
            Load::Loading => Some(note(ui, "Searching…")),
            Load::Failed(_) => Some(note(ui, "Couldn't search. Check the connection.")),
            Load::Ready(list) if list.is_empty() => Some(note(ui, "No artist found")),
            Load::Ready(list) => {
                let cells = list
                    .iter()
                    .enumerate()
                    .map(|(i, a)| circle(ui, cx, "artists.found", i, a, is_on(a)))
                    .collect();
                Some(wrap(cells).margin(18.0, 0.0, 0.0, 0.0))
            }
        };
        let found_names: Vec<String> = match &self.results {
            Load::Ready(l) => l.iter().map(|a| a.key()).collect(),
            _ => vec![],
        };

        // the starters, then anyone picked who is in neither list
        let cells = self
            .starters
            .iter()
            .enumerate()
            .map(|(i, a)| circle(ui, cx, "artists.popular", i, a, is_on(a)))
            .collect();
        let extra: Vec<&PickedArtist> = picked
            .iter()
            .filter(|p| !self.starters.iter().any(|s| s.key() == p.key()) && !found_names.contains(&p.key()))
            .collect();
        let also = (!extra.is_empty()).then(|| {
            let cells = extra
                .iter()
                .enumerate()
                .map(|(i, a)| circle(ui, cx, "artists.also", i, a, true))
                .collect();
            col()
                .w_full()
                .child(crate::pages::kit::kicker("Also picked").margin(28.0, 0.0, 14.0, 0.0))
                .child(wrap(cells))
        });

        col()
            .w_full()
            .max_w(900.0)
            .child_opt(back_link)
            .child(head)
            .child(bar)
            .child_opt(found)
            .child(crate::pages::kit::kicker("Popular").margin(28.0, 0.0, 14.0, 0.0))
            .child(wrap(cells))
            .child_opt(also)
    }
}
