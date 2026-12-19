//! Moods and genres: the tile list, the pictures on the tiles and a mood's page of playlists.

use crate::pages::search::page_tiles;
use crate::{AppCx, AppState, Effect, Load, LoadKey, LoadValue, Msg as AppMsg, NavMsg, Page, Route, Services};
use engine::{Color, Cursor, El, Path, PathStyle, Role, TextStyle, Ui, col, id, paint, text};
use sources::{Catalog, PageLink, Sources};
use std::collections::HashMap;

/// Playlists a mood page is filled with.
const ENOUGH: usize = 10;
/// How strongly a tile's picture shows over its colour.
const ART_ALPHA: f32 = 0.22;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MoodArt {
    Waves,
    You,
    Target,
    Dumbbell,
    Confetti,
    Rain,
    Moon,
    Sun,
    Heart,
    Microphone,
    Drum,
    Cassette,
    Speaker,
    Vinyl,
    Bolt,
    PianoKeys,
    LevelBars,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mood {
    pub name: &'static str,
    pub line: &'static str,
    pub query: &'static str,
    pub color: u32,
    pub art: MoodArt,
}

const fn mood(name: &'static str, line: &'static str, query: &'static str, color: u32, art: MoodArt) -> Mood {
    Mood {
        name,
        line,
        query,
        color,
        art,
    }
}

use MoodArt as A;

pub const MOODS: [Mood; 16] = [
    mood(
        "Chill",
        "Easy songs that keep things slow and quiet.",
        "chill hits",
        0x15594C,
        A::Waves,
    ),
    mood(
        "Focus",
        "Mostly wordless music for reading or work.",
        "focus instrumental",
        0x2F4A7A,
        A::Target,
    ),
    mood(
        "Workout",
        "Fast, hard songs to keep you moving.",
        "workout music playlist",
        0xA32A1E,
        A::Dumbbell,
    ),
    mood(
        "Party",
        "Loud songs everyone can dance and sing to.",
        "party hits",
        0xA8186A,
        A::Confetti,
    ),
    mood(
        "Sad",
        "Slow songs for when you need to feel it.",
        "sad songs playlist",
        0x3F4C63,
        A::Rain,
    ),
    mood(
        "Sleep",
        "Soft, slow songs for falling asleep.",
        "soft songs for sleeping",
        0x27235E,
        A::Moon,
    ),
    mood(
        "Feel good",
        "Bright songs to lift your day.",
        "feel good hits",
        0x7A4200,
        A::Sun,
    ),
    mood(
        "Love songs",
        "Slow songs about falling for someone.",
        "love songs hits",
        0x99204C,
        A::Heart,
    ),
    mood(
        "Indo pop",
        "New hits and old favourites from Indonesia.",
        "top hits indonesia",
        0x74298A,
        A::Microphone,
    ),
    mood(
        "Dangdut",
        "Indonesia's own drum-led dance music, old and new.",
        "dangdut hits",
        0x195B27,
        A::Drum,
    ),
    mood(
        "Indie",
        "Guitars and small bands away from the big charts.",
        "indie hits",
        0x5A4C18,
        A::Cassette,
    ),
    mood(
        "Hip-hop",
        "Rap and beats, from the classics to now.",
        "hip hop hits",
        0x4A3F9A,
        A::Speaker,
    ),
    mood(
        "R&B",
        "Smooth voices over soft, soulful grooves.",
        "r&b hits",
        0x5C2A63,
        A::Vinyl,
    ),
    mood(
        "Rock",
        "Loud guitars and big choruses, old and new.",
        "rock hits",
        0x2C2F36,
        A::Bolt,
    ),
    mood(
        "Jazz",
        "Swing, horns and piano to sit back with.",
        "jazz classics",
        0x724510,
        A::PianoKeys,
    ),
    mood(
        "Dance",
        "House, techno and other club music.",
        "electronic dance hits",
        0x005A68,
        A::LevelBars,
    ),
];

/// The Radio page's two nonstop cards that Search's moods don't have. Ruling: the plan's `&[&str]` type is a slip, 07 passes
/// them to `mood_lists` like any mood.
pub const ALL_DAY: Mood = mood(
    "All day",
    "Bright songs for any hour.",
    "top hits all day playlist",
    0x7A4200,
    A::Sun,
);
pub const NIGHT_DRIVE: Mood = mood(
    "Night drive",
    "Smooth songs for the road at night.",
    "night drive playlist",
    0x1F2A52,
    A::Moon,
);

/// "For this morning" on Home.
pub const ENERGY: Mood = mood(
    "Energy",
    "Upbeat songs to get you going.",
    "energy boost playlist",
    0xA32A1E,
    A::Bolt,
);

/// Home's Throwback row: the mood page lists each decade's playlists.
pub const DECADES: [Mood; 5] = [
    mood("70s", "Hits from the seventies.", "70s hits", 0x5A4630, A::Vinyl),
    mood("80s", "Hits from the eighties.", "80s hits", 0x5A3050, A::Cassette),
    mood("90s", "Hits from the nineties.", "90s hits", 0x2F4A5A, A::Speaker),
    mood(
        "00s",
        "Hits from the two thousands.",
        "2000s hits",
        0x4A4A2A,
        A::Microphone,
    ),
    mood(
        "10s",
        "Hits from the twenty tens.",
        "2010s hits",
        0x3A3A5A,
        A::LevelBars,
    ),
];

pub fn find(name: &str) -> Option<Mood> {
    MOODS
        .iter()
        .chain([&ALL_DAY, &NIGHT_DRIVE, &ENERGY])
        .chain(&DECADES)
        .find(|m| m.name == name)
        .copied()
}

/// The playlists of a mood, checked until `enough` have five songs or more (03 does the checking).
pub async fn mood_lists_in(catalog: &dyn Catalog, mood: &Mood, enough: usize) -> sources::Result<Vec<PageLink>> {
    sources::mood_lists(catalog, mood.query, enough).await
}

/// The same over the real sources, as 07's Radio page calls it.
pub async fn mood_lists(sources: &Sources, mood: &Mood, enough: usize) -> sources::Result<Vec<PageLink>> {
    mood_lists_in(&*sources.youtube, mood, enough).await
}

/// An answer is kept only when it is `Ok` with `enough` links; any other asks again on the next visit.
pub fn cache_rule(answer: &Result<Vec<PageLink>, String>, enough: usize) -> bool {
    answer.as_ref().is_ok_and(|l| l.len() >= enough)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Open(&'static str),
    Retry,
    OpenList(PageLink),
    /// The page asks for its playlists when it has none.
    Ask,
}

/// The visit counter of each mood: a new number is a new question.
#[derive(Debug, Default)]
pub struct MoodState {
    pub asked: HashMap<&'static str, u32>,
}

fn key(state: &AppState, name: &'static str) -> LoadKey {
    LoadKey::Mood(name, state.pages.mood.asked.get(name).copied().unwrap_or(0))
}

fn ask(state: &mut AppState, name: &'static str) -> Vec<Effect> {
    let k = key(state, name);
    if state.loaded.start(&k) {
        vec![Effect::Load(k)]
    } else {
        vec![]
    }
}

fn shown(state: &AppState) -> Option<&'static str> {
    match state.nav.current() {
        Route::MoodList(n) => Some(n),
        _ => None,
    }
}

pub(crate) fn update(state: &mut AppState, m: Msg) -> Vec<Effect> {
    match m {
        Msg::Open(name) => {
            crate::update(state, AppMsg::Nav(NavMsg::Go(Route::MoodList(name))));
            let answer = match state.loaded.get(&key(state, name)) {
                Load::Ready(LoadValue::Pages(l)) => Some(Ok(l.clone())),
                Load::Failed(e) => Some(Err(e)),
                _ => None,
            };
            if answer.is_some_and(|a| !cache_rule(&a, ENOUGH)) {
                *state.pages.mood.asked.entry(name).or_default() += 1;
            }
            ask(state, name)
        }
        Msg::Retry => {
            let Some(name) = shown(state) else { return vec![] };
            *state.pages.mood.asked.entry(name).or_default() += 1;
            ask(state, name)
        }
        Msg::Ask => shown(state).map_or(vec![], |n| ask(state, n)),
        // opening the page brings its load; dropping it leaves the page on "Opening…"
        Msg::OpenList(link) => crate::update(state, AppMsg::Nav(NavMsg::Go(Route::Found(link)))),
    }
}

pub(crate) fn run_load(s: &Services, key: LoadKey) {
    let (catalog, post) = (s.catalog.clone(), s.post.clone());
    s.rt.spawn(async move {
        let LoadKey::Mood(name, _) = key else { return };
        let got = match find(name) {
            Some(m) => mood_lists_in(&*catalog, &m, ENOUGH)
                .await
                .map(LoadValue::Pages)
                .map_err(|e| e.to_string()),
            None => Err(format!("no mood called {name}")),
        };
        post.send(AppMsg::Loaded(key, got));
    });
}

// ---- the pictures (K/MoodArt.kt, same coordinates in a 100 by 100 box) ----

type Pt = (f32, f32);

/// Maps a point of the 100 by 100 box, turned by `rot` (degrees about a point), to the screen.
struct Pen {
    origin: Pt,
    k: f32,
    rot: Option<(f32, Pt)>,
    path: Path,
    at: Pt,
}

impl Pen {
    fn map(&self, (x, y): Pt) -> Pt {
        let (x, y) = match self.rot {
            Some((deg, (px, py))) => {
                let (s, c) = deg.to_radians().sin_cos();
                (px + (x - px) * c - (y - py) * s, py + (x - px) * s + (y - py) * c)
            }
            None => (x, y),
        };
        (self.origin.0 + x * self.k, self.origin.1 + y * self.k)
    }
    fn move_to(&mut self, p: Pt) {
        let q = self.map(p);
        self.path.move_to(q.0, q.1);
        self.at = p;
    }
    fn line_to(&mut self, p: Pt) {
        let q = self.map(p);
        self.path.line_to(q.0, q.1);
        self.at = p;
    }
    fn cubic_to(&mut self, a: Pt, b: Pt, p: Pt) {
        let (a, b, q) = (self.map(a), self.map(b), self.map(p));
        self.path.cubic_to(a.0, a.1, b.0, b.1, q.0, q.1);
        self.at = p;
    }
    fn quad_to(&mut self, c: Pt, p: Pt) {
        let o = self.at;
        let third = |from: Pt| (from.0 + (c.0 - from.0) * 2.0 / 3.0, from.1 + (c.1 - from.1) * 2.0 / 3.0);
        self.cubic_to(third(o), third(p), p);
    }
}

enum Op {
    Fill(Path),
    Stroke(Path, f32, bool),
}

/// One picture's shapes in drawing order; a cut is drawn in the tile's own colour, so it is a real hole.
struct Art {
    ops: Vec<(Op, bool)>,
    origin: Pt,
    k: f32,
    rot: Option<(f32, Pt)>,
}

const KAPPA: f32 = 0.552_284_8;

impl Art {
    fn pen(&self) -> Pen {
        Pen {
            origin: self.origin,
            k: self.k,
            rot: self.rot,
            path: Path::new(),
            at: (0.0, 0.0),
        }
    }
    fn spin(&mut self, deg: f32, about: Pt, f: impl FnOnce(&mut Self)) {
        self.rot = Some((deg, about));
        f(self);
        self.rot = None;
    }
    fn oval_path(&self, x: f32, y: f32, w: f32, h: f32) -> Path {
        let (rx, ry, cx, cy) = (w / 2.0, h / 2.0, x + w / 2.0, y + h / 2.0);
        let (hx, hy) = (rx * KAPPA, ry * KAPPA);
        let mut p = self.pen();
        p.move_to((cx + rx, cy));
        p.cubic_to((cx + rx, cy + hy), (cx + hx, cy + ry), (cx, cy + ry));
        p.cubic_to((cx - hx, cy + ry), (cx - rx, cy + hy), (cx - rx, cy));
        p.cubic_to((cx - rx, cy - hy), (cx - hx, cy - ry), (cx, cy - ry));
        p.cubic_to((cx + hx, cy - ry), (cx + rx, cy - hy), (cx + rx, cy));
        p.path.close();
        p.path
    }
    fn block_path(&self, x: f32, y: f32, w: f32, h: f32, r: f32) -> Path {
        let r = r.min(w / 2.0).min(h / 2.0);
        let (l, t, rt, b, hd) = (x, y, x + w, y + h, r * KAPPA);
        let mut p = self.pen();
        p.move_to((l + r, t));
        p.line_to((rt - r, t));
        p.cubic_to((rt - r + hd, t), (rt, t + r - hd), (rt, t + r));
        p.line_to((rt, b - r));
        p.cubic_to((rt, b - r + hd), (rt - r + hd, b), (rt - r, b));
        p.line_to((l + r, b));
        p.cubic_to((l + r - hd, b), (l, b - r + hd), (l, b - r));
        p.line_to((l, t + r));
        p.cubic_to((l, t + r - hd), (l + r - hd, t), (l + r, t));
        p.path.close();
        p.path
    }
    fn push(&mut self, op: Op, cut: bool) {
        self.ops.push((op, cut));
    }
    fn dot(&mut self, x: f32, y: f32, r: f32) {
        let p = self.oval_path(x - r, y - r, r * 2.0, r * 2.0);
        self.push(Op::Fill(p), false);
    }
    fn ring(&mut self, x: f32, y: f32, r: f32, w: f32) {
        let p = self.oval_path(x - r, y - r, r * 2.0, r * 2.0);
        self.push(Op::Stroke(p, w, false), false);
    }
    fn block(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32) {
        let p = self.block_path(x, y, w, h, r);
        self.push(Op::Fill(p), false);
    }
    fn cut(&mut self, x: f32, y: f32, r: f32) {
        let p = self.oval_path(x - r, y - r, r * 2.0, r * 2.0);
        self.push(Op::Fill(p), true);
    }
    fn cut_ring(&mut self, x: f32, y: f32, r: f32, w: f32) {
        let p = self.oval_path(x - r, y - r, r * 2.0, r * 2.0);
        self.push(Op::Stroke(p, w, false), true);
    }
    fn cut_block(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32) {
        let p = self.block_path(x, y, w, h, r);
        self.push(Op::Fill(p), true);
    }
    fn fill(&mut self, f: impl FnOnce(&mut Pen)) {
        let mut p = self.pen();
        f(&mut p);
        p.path.close();
        self.push(Op::Fill(p.path), false);
    }
    fn line(&mut self, w: f32, round: bool, cut: bool, f: impl FnOnce(&mut Pen)) {
        let mut p = self.pen();
        f(&mut p);
        self.push(Op::Stroke(p.path, w, round), cut);
    }

    fn draw(&mut self, art: MoodArt) {
        match art {
            A::Waves => {
                for y in [26.0, 46.0, 66.0] {
                    self.line(6.0, true, false, |p| {
                        p.move_to((0.0, y));
                        let mut x = 0.0;
                        for _ in 0..4 {
                            p.quad_to((x + 15.0, y - 14.0), (x + 30.0, y));
                            p.quad_to((x + 45.0, y + 14.0), (x + 60.0, y));
                            x += 60.0;
                        }
                    });
                }
            }
            A::You => {
                self.dot(62.0, 34.0, 17.0);
                self.block(30.0, 58.0, 64.0, 44.0, 22.0);
            }
            A::Target => {
                self.ring(60.0, 42.0, 38.0, 6.0);
                self.ring(60.0, 42.0, 23.0, 6.0);
                self.dot(60.0, 42.0, 9.0);
            }
            A::Dumbbell => self.spin(-25.0, (58.0, 42.0), |a| {
                a.block(22.0, 37.0, 72.0, 10.0, 3.0);
                a.block(20.0, 18.0, 12.0, 48.0, 4.0);
                a.block(35.0, 24.0, 9.0, 36.0, 3.0);
                a.block(84.0, 18.0, 12.0, 48.0, 4.0);
                a.block(72.0, 24.0, 9.0, 36.0, 3.0);
            }),
            A::Confetti => {
                for (x, y, r) in [
                    (22.0, 20.0, 4.0),
                    (48.0, 46.0, 5.0),
                    (70.0, 14.0, 6.0),
                    (88.0, 56.0, 4.0),
                    (36.0, 74.0, 3.0),
                    (66.0, 82.0, 5.0),
                ] {
                    self.dot(x, y, r);
                }
                for (x, y, a) in [
                    (38.0, 26.0, 30.0),
                    (60.0, 34.0, -25.0),
                    (84.0, 30.0, 50.0),
                    (26.0, 52.0, -40.0),
                    (70.0, 60.0, 20.0),
                    (90.0, 82.0, -30.0),
                ] {
                    self.spin(a, (x, y), |s| s.block(x - 3.0, y - 7.0, 6.0, 14.0, 1.5));
                }
            }
            A::Rain => {
                self.dot(42.0, 30.0, 15.0);
                self.dot(62.0, 24.0, 20.0);
                self.dot(82.0, 32.0, 14.0);
                self.block(27.0, 30.0, 69.0, 16.0, 8.0);
                for (x, y) in [(42.0, 62.0), (62.0, 74.0), (82.0, 62.0)] {
                    self.fill(|p| {
                        p.move_to((x, y - 11.0));
                        p.cubic_to((x + 9.0, y + 1.0), (x + 7.0, y + 10.0), (x, y + 10.0));
                        p.cubic_to((x - 7.0, y + 10.0), (x - 9.0, y + 1.0), (x, y - 11.0));
                    });
                }
            }
            A::Moon => {
                self.dot(56.0, 42.0, 32.0);
                self.cut(70.0, 32.0, 28.0);
                for (x, y, r) in [
                    (78.0, 28.0, 3.5),
                    (92.0, 52.0, 2.5),
                    (70.0, 62.0, 2.0),
                    (18.0, 16.0, 2.5),
                ] {
                    self.dot(x, y, r);
                }
            }
            A::Sun => {
                self.dot(62.0, 42.0, 19.0);
                for i in 0..8 {
                    self.spin(45.0 * i as f32, (62.0, 42.0), |a| a.block(59.0, 4.0, 6.0, 14.0, 3.0));
                }
            }
            A::Heart => self.spin(10.0, (60.0, 46.0), |a| {
                a.fill(|p| {
                    p.move_to((60.0, 84.0));
                    p.cubic_to((16.0, 54.0), (20.0, 14.0), (42.0, 14.0));
                    p.cubic_to((51.0, 14.0), (58.0, 20.0), (60.0, 30.0));
                    p.cubic_to((62.0, 20.0), (69.0, 14.0), (78.0, 14.0));
                    p.cubic_to((100.0, 14.0), (104.0, 54.0), (60.0, 84.0));
                })
            }),
            A::Microphone => self.spin(30.0, (60.0, 46.0), |a| {
                a.dot(60.0, 22.0, 18.0);
                a.block(52.0, 44.0, 16.0, 52.0, 6.0);
            }),
            A::Drum => self.spin(10.0, (60.0, 50.0), |a| {
                let top = a.oval_path(26.0, 8.0, 68.0, 26.0);
                a.push(Op::Fill(top.clone()), false);
                a.block(26.0, 21.0, 68.0, 66.0, 10.0);
                a.push(Op::Stroke(top, 3.0, false), true);
                a.line(3.0, false, true, |p| {
                    p.move_to((30.0, 44.0));
                    let (mut x, mut y) = (30.0, 44.0);
                    for i in 0..6 {
                        x += 10.0;
                        y += if i % 2 == 0 { 34.0 } else { -34.0 };
                        p.line_to((x, y));
                    }
                });
            }),
            A::Cassette => {
                self.block(14.0, 20.0, 92.0, 60.0, 8.0);
                self.cut_block(28.0, 32.0, 64.0, 24.0, 12.0);
                self.dot(44.0, 44.0, 7.0);
                self.dot(76.0, 44.0, 7.0);
                self.cut_block(36.0, 66.0, 48.0, 5.0, 2.0);
            }
            A::Speaker => {
                self.block(30.0, 4.0, 58.0, 92.0, 8.0);
                self.cut(59.0, 62.0, 22.0);
                self.dot(59.0, 62.0, 13.0);
                self.cut(59.0, 25.0, 12.0);
                self.dot(59.0, 25.0, 6.0);
            }
            A::Vinyl => {
                self.dot(62.0, 42.0, 40.0);
                self.cut_ring(62.0, 42.0, 32.0, 2.0);
                self.cut_ring(62.0, 42.0, 25.0, 2.0);
                self.cut(62.0, 42.0, 12.0);
                self.dot(62.0, 42.0, 4.0);
            }
            A::Bolt => self.fill(|p| {
                p.move_to((72.0, 4.0));
                for q in [(32.0, 54.0), (56.0, 54.0), (42.0, 96.0), (90.0, 36.0), (64.0, 36.0)] {
                    p.line_to(q);
                }
            }),
            A::PianoKeys => {
                self.block(10.0, 14.0, 100.0, 72.0, 4.0);
                for x in [30.0, 50.0, 70.0, 90.0] {
                    self.cut_block(x - 1.0, 14.0, 2.0, 72.0, 0.0);
                }
                for x in [30.0, 50.0, 90.0] {
                    self.cut_block(x - 6.0, 14.0, 12.0, 42.0, 2.0);
                }
            }
            A::LevelBars => {
                for (i, h) in [34.0, 62.0, 86.0, 52.0, 72.0].into_iter().enumerate() {
                    self.block(12.0 + 18.0 * i as f32, 94.0 - h, 12.0, h, 3.0);
                }
            }
        }
    }
}

/// The colour of a picture drawn at 22% white over the tile colour: shapes are solid in one colour and cuts take the
/// tile colour, which is what drawing them in one faded layer with real holes gives.
fn art_color(bg: Color) -> Color {
    let mix = |c: f32| c + (1.0 - c) * ART_ALPHA;
    Color::rgba(mix(bg.r), mix(bg.g), mix(bg.b), 1.0)
}

/// A tile's picture, `size` square (the tile's height), meant for the tile's right edge over its colour `bg`; the tile clips it.
pub fn mood_art<'a>(art: MoodArt, size: f32, bg: Color) -> El<'a> {
    paint(move |p, r| {
        // the art's box is as tall as the tile and sits at its right edge
        let mut a = Art {
            ops: vec![],
            origin: (r.x + r.w - size, r.y),
            k: size / 100.0,
            rot: None,
        };
        a.draw(art);
        let fill = art_color(bg);
        let k = a.k;
        for (op, cut) in a.ops {
            let color = if cut { bg } else { fill };
            match op {
                Op::Fill(path) => p.scene.path(p.text, &path, PathStyle::Fill, color),
                Op::Stroke(path, w, round) => p.scene.path(
                    p.text,
                    &path,
                    PathStyle::Stroke {
                        width: w * k,
                        dash: None,
                        round,
                    },
                    color,
                ),
            }
        }
    })
    .size(size, size)
}

// ---- the page ----

pub struct MoodPage {
    name: &'static str,
}

impl MoodPage {
    pub fn new(name: &'static str) -> Self {
        Self { name }
    }
}

fn send(cx: &mut AppCx, m: Msg) {
    cx.msg(AppMsg::Mood(m));
}

impl Page for MoodPage {
    fn view<'a>(&'a mut self, ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
        let th = *ui.theme();
        let name = self.name;
        let Some(m) = find(name) else {
            return col();
        };
        let words = |s: String| text(s, TextStyle::albert(15.0, 400).color(th.ink(0.6)));
        let body = match cx.state.loaded.get(&key(cx.state, name)) {
            Load::Missing => {
                send(cx, Msg::Ask);
                words("Finding playlists…".into())
            }
            Load::Loading => words("Finding playlists…".into()),
            Load::Failed(_) => {
                let retry = id("mood.retry");
                if ui.clicked(retry) {
                    send(cx, Msg::Retry);
                }
                col()
                    .child(words(format!("Couldn't load {name}. Check your connection.")))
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
            Load::Ready(LoadValue::Pages(l)) if !l.is_empty() => {
                let l = l.clone();
                page_tiles(ui, cx, &l, "mood.tiles", |l| AppMsg::Mood(Msg::OpenList(l)))
            }
            Load::Ready(_) => words(format!("No playlists found for {name} right now. Try again later.")),
        };
        col()
            .w_full()
            .child(crate::pages::song_list::back_link(ui, cx, "Back").margin(0.0, 0.0, 14.0, 0.0))
            .child(text(
                "Moods and genres",
                TextStyle::albert(12.0, 600).color(th.ink(0.5)).tracking(0.1),
            ))
            .child(text(name, TextStyle::manrope(54.0, 800).color(th.ink).lines(1)).margin(6.0, 0.0, 0.0, 0.0))
            .child(words(m.line.into()).margin(6.0, 0.0, 28.0, 0.0))
            .child(body)
    }
}
