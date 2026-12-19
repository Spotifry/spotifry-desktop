//! Radio: nonstop mixes, the stations you starred, and the searchable list of live ones.

mod countries;
mod station;

use crate::pages::kit::Job;
use crate::{AppCx, Page};
use audio::Command;
use engine::widgets::{FieldOpts, Tone, chip, link, menu_item, menu_panel, text_field};
use engine::{
    Anchor, Color, Cursor, El, Fit, Overlay, Role, TextStyle, Track, Ui, col, div, icon, id, id_at, image, row, spacer,
    sub, text,
};
use model::{QueueSong, RadioStation, Song};
use sources::radio::{RADIO_GENRES, default_country};
use sources::{Catalog, RadioLookup};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

pub use countries::{country_name, filter_countries, genre_label};
pub use station::{
    CoverKind, cover_kind, on_air_line, play_station, song_cover, star_button, starred, station_cover, station_line,
    toggle_star,
};

const DEBOUNCE_MS: u64 = 350;

pub use crate::pages::mood::Mood;
use crate::pages::mood::{ALL_DAY, MOODS, NIGHT_DRIVE};

/// The mixes in page order; "Made for you" comes before them when there is one.
pub fn nonstop() -> Vec<Mood> {
    // Chill, Focus and Workout lead Search's moods
    vec![ALL_DAY, MOODS[0], MOODS[1], MOODS[2], NIGHT_DRIVE]
}

/// "Popular in Indonesia" until the listener searches or picks a genre.
pub fn list_title(query: &str, genre: Option<&str>, country: Option<&str>) -> String {
    if !query.trim().is_empty() || genre.is_some() {
        return "Results".into();
    }
    match country.and_then(country_name) {
        Some(n) => format!("Popular in {n}"),
        None => "Popular".into(),
    }
}

pub fn mix_failed(name: &str) -> String {
    format!("Couldn't start {name}. Check your connection and try again.")
}

/// Up to 40 songs from each of the first two lists the mood finds, one of each song. A failing list counts as empty;
/// `None` is a failure: no lists, or no songs.
pub async fn mix_songs(catalog: &dyn Catalog, mood: &Mood) -> Option<Vec<Song>> {
    let lists = sources::mood_lists(catalog, mood.query, 2).await.ok()?;
    let mut seen = std::collections::HashSet::new();
    let mut out = vec![];
    for l in &lists {
        let page = catalog.page(l).await.map(|p| p.songs).unwrap_or_default();
        out.extend(
            page.into_iter()
                .take(40)
                .map(|t| t.song)
                .filter(|s| seen.insert(s.id.clone())),
        );
    }
    (!out.is_empty()).then_some(out)
}

/// Each mix's four cover addresses, found once a run; a mix that failed is asked again next time the page opens.
static COVERS: OnceLock<Mutex<HashMap<&'static str, Vec<String>>>> = OnceLock::new();

fn covers_of(name: &str) -> Option<Vec<String>> {
    COVERS.get_or_init(Default::default).lock().unwrap().get(name).cloned()
}

fn first_covers(songs: &[Song]) -> Vec<String> {
    songs.iter().filter_map(|s| s.thumbnail_url.clone()).take(4).collect()
}

fn mix_command(songs: Vec<Song>, name: &str) -> Command {
    Command::ShuffleList {
        songs: songs.into_iter().map(QueueSong::from).collect(),
        from: Some(format!("Nonstop \u{b7} {name}")),
    }
}

type Found = (u64, Result<Vec<RadioStation>, ()>);
type MixJob = (Mood, Job<Option<Vec<Song>>>);

/// What the page asks the network: the app's radio list and catalog; `with_backend` lets the tests plug in others.
#[derive(Clone)]
pub struct Backend {
    pub radio: Arc<dyn RadioLookup>,
    pub catalog: Arc<dyn Catalog>,
}

impl Backend {
    fn of(cx: &AppCx) -> Self {
        Self {
            radio: cx.radio.clone(),
            catalog: cx.catalog.clone(),
        }
    }
}

pub struct RadioPage {
    backend: Backend,
    query: String,
    country: Option<&'static str>,
    genre: Option<&'static str>,
    menu: bool,
    menu_filter: String,
    retry: u32,
    fired: Option<(String, Option<&'static str>, Option<&'static str>, u32)>,
    /// The newest search's number; older answers are dropped.
    tag: u64,
    latest: Arc<AtomicU64>,
    jobs: Vec<Job<Found>>,
    /// `None` while finding.
    result: Option<Result<Vec<RadioStation>, ()>>,
    debounce_ms: u64,
    mix: Option<MixJob>,
    failed: Option<Mood>,
    /// Each mix's songs being found for its covers, started once when the page opens.
    covers: Option<Vec<MixJob>>,
}

impl RadioPage {
    pub fn new(cx: &AppCx) -> Self {
        Self::with_backend(Backend::of(cx))
    }

    pub fn with_backend(backend: Backend) -> Self {
        Self {
            backend,
            query: String::new(),
            country: default_country(),
            genre: None,
            menu: false,
            menu_filter: String::new(),
            retry: 0,
            fired: None,
            tag: 0,
            latest: Arc::new(AtomicU64::new(0)),
            jobs: vec![],
            result: None,
            debounce_ms: DEBOUNCE_MS,
            mix: None,
            failed: None,
            covers: None,
        }
    }

    /// Starts a search when the query, country, genre or a retry changed since the last one.
    fn fire(&mut self, cx: &AppCx) {
        let now = (self.query.clone(), self.country, self.genre, self.retry);
        if self.fired.as_ref() == Some(&now) {
            return;
        }
        self.fired = Some(now);
        self.tag += 1;
        self.latest.store(self.tag, Ordering::SeqCst);
        self.result = None;
        let (tag, latest, radio) = (self.tag, self.latest.clone(), self.backend.radio.clone());
        let (q, country, genre, wait) = (self.query.clone(), self.country, self.genre, self.debounce_ms);
        self.jobs.push(Job::spawn(cx, async move {
            if !q.is_empty() {
                tokio::time::sleep(Duration::from_millis(wait)).await;
                if latest.load(Ordering::SeqCst) != tag {
                    return (tag, Err(()));
                }
            }
            let got = radio.search(&q, country.unwrap_or(""), genre.unwrap_or(""), 100).await;
            (tag, got.map_err(|_| ()))
        }));
    }

    /// Takes what finished: the newest search's answer is shown, older ones are dropped; a mix that is ready plays.
    fn poll(&mut self, cx: &mut AppCx) {
        for job in &mut self.jobs {
            if let Some((tag, got)) = job.take()
                && tag == self.tag
            {
                self.result = Some(got);
            }
        }
        self.jobs.retain(Job::running);
        if let Some((mood, job)) = &mut self.mix
            && let Some(done) = job.take()
        {
            match done {
                Some(songs) => cx.send(mix_command(songs, mood.name)),
                None => self.failed = Some(*mood),
            }
            self.mix = None;
        }
    }

    /// Finds covers for the mixes that have none yet, in the background, once; keeps what comes back.
    fn find_covers(&mut self, cx: &AppCx) {
        let jobs = self.covers.get_or_insert_with(|| {
            nonstop()
                .into_iter()
                .filter(|m| covers_of(m.name).is_none())
                .map(|m| {
                    let catalog = self.backend.catalog.clone();
                    (m, Job::spawn(cx, async move { mix_songs(&*catalog, &m).await }))
                })
                .collect()
        });
        for (m, job) in jobs.iter_mut() {
            if let Some(Some(songs)) = job.take() {
                let urls = first_covers(&songs);
                if !urls.is_empty() {
                    COVERS
                        .get_or_init(Default::default)
                        .lock()
                        .unwrap()
                        .insert(m.name, urls);
                }
            }
        }
        jobs.retain(|(_, j)| j.running());
    }

    fn start_mix(&mut self, cx: &AppCx, mood: Mood) {
        if self.mix.is_some() {
            return;
        }
        self.failed = None;
        let catalog = self.backend.catalog.clone();
        self.mix = Some((mood, Job::spawn(cx, async move { mix_songs(&*catalog, &mood).await })));
    }
}

fn white(a: f32) -> Color {
    Color::hex(0xFFFFFF).with_alpha(a)
}

fn dots<'a>(color: Color) -> El<'a> {
    row()
        .gap(3.0)
        .align_center()
        .children([0.4, 0.7, 1.0].map(|a| div().size(4.0, 4.0).circle().bg(color.mul_alpha(a))))
}

/// One mix tile; true when clicked. `mosaic` is four covers, and with `true` the tile's colour lies over them.
fn tile<'a>(
    ui: &mut Ui,
    i: usize,
    name: &str,
    line: &str,
    color: Color,
    busy: bool,
    mosaic: Option<(Vec<Option<engine::Img>>, bool)>,
) -> (El<'a>, bool) {
    let bid = id_at("radio.tile", i);
    let hot = ui.hovered(bid);
    let mut el = col()
        .id(bid)
        .min_w(0.0)
        .aspect(1.0 / 1.08)
        .justify_end()
        .p(14.0)
        .radius(10.0)
        .clip()
        .bg(color)
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(name.to_string())
        .translate(0.0, if hot { -2.0 } else { 0.0 });
    if let Some((imgs, tinted)) = mosaic {
        let cells = imgs
            .into_iter()
            .map(|im| image(im, Fit::Cover).brightness(0.55).min_w(0.0));
        el = el
            .bg(if tinted { color } else { Color::hex(0x111111) })
            .child(
                div()
                    .absolute()
                    .inset(0.0)
                    .grid(&[Track::Fr(1.0), Track::Fr(1.0)])
                    .children(cells),
            )
            .child_if(tinted, || div().absolute().inset(0.0).bg(color.with_alpha(0.5)))
            .child(div().absolute().inset(0.0).gradient(
                180.0,
                &[
                    (0.0, Color::rgba(0.0, 0.0, 0.0, 0.1)),
                    (0.4, Color::rgba(0.0, 0.0, 0.0, 0.35)),
                    (1.0, Color::rgba(0.0, 0.0, 0.0, 0.88)),
                ],
            ));
    }
    let play = row()
        .absolute()
        .top(12.0)
        .right(12.0)
        .size(34.0, 34.0)
        .circle()
        .justify_center()
        .align_center()
        .bg(Color::rgba(0.0, 0.0, 0.0, 0.35))
        .opacity(if hot { 1.0 } else { 0.0 })
        .child(icon("play", 14.0, white(1.0)));
    let sub_line = if busy {
        row().align_center().gap(6.0).child(dots(white(1.0))).child(text(
            "Finding songs\u{2026}",
            TextStyle::albert(12.0, 400).color(white(0.75)),
        ))
    } else {
        row().child(text(
            line.to_string(),
            TextStyle::albert(12.0, 400)
                .color(white(0.75))
                .line_height(1.35)
                .lines(3),
        ))
    };
    el = el
        .child(play)
        .child(text(
            name.to_string(),
            TextStyle::manrope(18.0, 700).tracking(-0.02).color(white(1.0)).lines(2),
        ))
        .child(sub_line.margin(4.0, 0.0, 0.0, 0.0));
    (el, ui.clicked(bid))
}

fn cover(ui: &mut Ui, url: &str) -> Option<engine::Img> {
    ui.images.get(&crate::art_at(url, false), 96.0, 96.0, 2.0)
}

fn heading<'a>(title: &str, note: Option<&str>) -> El<'a> {
    let th = engine::Theme::default();
    row()
        .align_baseline()
        .gap(14.0)
        .margin(46.0, 0.0, 16.0, 0.0)
        .child(text(title.to_string(), TextStyle::manrope(20.0, 700).color(th.ink)))
        .child_opt(note.map(|n| text(n.to_string(), TextStyle::albert(13.0, 400).color(th.ink(0.45)))))
}

/// A line of words, with a "Try again" at its end when `again` has an id; true when that was clicked.
fn message<'a>(ui: &mut Ui, t: &str, again: Option<engine::Id>) -> (El<'a>, bool) {
    let th = *ui.theme();
    let words = text(t.to_string(), TextStyle::albert(14.0, 400).color(th.ink(0.6)));
    let btn = again.map(|i| {
        text("Try again", TextStyle::albert(14.0, 600).color(th.accent))
            .id(i)
            .cursor(Cursor::Pointer)
            .role(Role::Button)
            .label("Try again")
    });
    let clicked = again.is_some_and(|i| ui.clicked(i));
    (
        row()
            .align_center()
            .gap(10.0)
            .margin(14.0, 0.0, 0.0, 0.0)
            .child(words)
            .child_opt(btn),
        clicked,
    )
}

fn live_now<'a>(on_air: Option<&str>) -> El<'a> {
    on_air_line(on_air, 12.0)
}

fn station_tile<'a>(ui: &mut Ui, cx: &AppCx, s: &RadioStation, playing: bool) -> (El<'a>, bool) {
    let th = *ui.theme();
    let bid = id(&format!("radio.mine.{}", s.uuid));
    let hot = ui.hovered(bid);
    let words = if playing {
        live_now(cx.state.detail.on_air.as_deref())
    } else {
        row().child(
            text(
                station_line(s),
                TextStyle::albert(12.0, 400).color(th.ink(0.5)).lines(1),
            )
            .min_w(0.0),
        )
    };
    let el = col()
        .id(bid)
        .w(138.0)
        .no_shrink()
        .gap(0.0)
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(s.name.clone())
        .child(station_cover(ui, &s.name, s.logo.as_deref(), 138.0, 10.0).translate(0.0, if hot { -2.0 } else { 0.0 }))
        .child(
            text(
                s.name.clone(),
                TextStyle::albert(14.0, 600)
                    .color(if playing { th.accent } else { th.ink })
                    .lines(1),
            )
            .margin(10.0, 0.0, 0.0, 0.0),
        )
        .child(words);
    (el, ui.clicked(bid))
}

fn station_row<'a>(ui: &mut Ui, cx: &AppCx, s: &RadioStation, playing: bool, fav: bool) -> (El<'a>, bool, bool) {
    let th = *ui.theme();
    let bid = id(&format!("radio.row.{}", s.uuid));
    let hot = ui.hovered(bid);
    let (star, starred_now) = star_button(ui, fav, &s.uuid);
    let now = playing.then(|| live_now(cx.state.detail.on_air.as_deref()));
    let el = row()
        .id(bid)
        .w_full()
        .grid(&[
            Track::Px(46.0),
            Track::MinZeroFr(1.0),
            Track::MinZeroFr(1.0),
            Track::Px(40.0),
        ])
        .align_center()
        .gap(14.0)
        .pad(8.0, 10.0, 8.0, 10.0)
        .margin(0.0, 0.0, 0.0, -10.0)
        .radius(8.0)
        .bg(th.ink(if hot { 0.05 } else { 0.0 }))
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(s.name.clone())
        .child(station_cover(ui, &s.name, s.logo.as_deref(), 46.0, 7.0))
        .child(
            col()
                .min_w(0.0)
                .child(text(
                    s.name.clone(),
                    TextStyle::albert(15.0, 600)
                        .color(if playing { th.accent } else { th.ink })
                        .lines(1),
                ))
                .child(text(
                    station_line(s),
                    TextStyle::albert(13.0, 400).color(th.ink(0.5)).lines(1),
                )),
        )
        .child(row().min_w(0.0).child_opt(now))
        .child(star.opacity(if hot || fav { 1.0 } else { 0.0 }).self_end());
    (el, ui.clicked(bid) && !starred_now, starred_now)
}

impl Page for RadioPage {
    fn view<'a>(&'a mut self, ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
        self.poll(cx);
        self.fire(cx);
        self.find_covers(cx);
        let th = *ui.theme();
        let ink2 = th.ink(0.55);
        let playing_id = cx.state.player.current().map(|s| s.id.0.clone());
        let is_playing = |s: &RadioStation| playing_id.as_deref() == Some(&format!("radio:{}", s.uuid)[..]);

        let back = link(
            ui,
            id("radio.back"),
            "\u{2039} Back",
            TextStyle::albert(14.0, 600).color(th.ink(0.6)),
        );
        if ui.clicked(id("radio.back")) {
            cx.nav.back();
        }

        // nonstop music
        let for_you = cx.state.data.for_you.clone().filter(|v| !v.is_empty());
        let moods = nonstop();
        let busy = self.mix.as_ref().map(|(m, _)| m.name);
        let mut tiles = vec![];
        let mut start = None;
        let mut i = 0;
        if let Some(list) = &for_you {
            let imgs = list
                .iter()
                .take(4)
                .map(|s| s.thumbnail_url.as_deref().and_then(|u| cover(ui, u)))
                .collect();
            let (el, hit) = tile(
                ui,
                i,
                "Made for you",
                "From the songs you play most.",
                th.accent,
                false,
                Some((imgs, false)),
            );
            if hit {
                let songs = list.iter().cloned().map(QueueSong::from).collect();
                cx.send(Command::PlayList {
                    songs,
                    start: 0,
                    from: Some("Made for you".into()),
                });
            }
            tiles.push(el);
            i += 1;
        }
        for m in &moods {
            let mosaic = covers_of(m.name).map(|urls| (urls.iter().map(|u| cover(ui, u)).collect(), true));
            let (el, hit) = tile(ui, i, m.name, m.line, Color::hex(m.color), busy == Some(m.name), mosaic);
            if hit && busy.is_none() {
                start = Some(*m);
            }
            tiles.push(el);
            i += 1;
        }
        if let Some(m) = start {
            self.start_mix(cx, m);
        }
        let mut retry_mix = None;
        let failed_line = self.failed.map(|m| {
            let (el, again) = message(ui, &mix_failed(m.name), Some(id("radio.mix.again")));
            if again {
                retry_mix = Some(m);
            }
            el
        });
        if let Some(m) = retry_mix {
            self.start_mix(cx, m);
        }

        // your stations
        let mine = starred(cx);
        let mine_row = (!mine.is_empty()).then(|| {
            let cards = mine
                .iter()
                .map(|s| {
                    let (el, hit) = station_tile(ui, cx, s, is_playing(s));
                    if hit {
                        play_station(cx, s);
                    }
                    el
                })
                .collect::<Vec<_>>();
            col()
                .child(heading("Your stations", Some("star a station to keep it here")))
                .child(
                    row()
                        .gap(20.0)
                        .scroll_x(id("radio.mine"))
                        .pad(0.0, 0.0, 6.0, 0.0)
                        .children(cards),
                )
        });

        // live radio: search, country, genres
        let (field, out) = text_field(
            ui,
            id("radio.q"),
            &mut self.query,
            FieldOpts {
                placeholder: "Search stations",
                ..Default::default()
            },
        );
        let _ = out;
        let ctry_id = id("radio.country");
        let was_open = self.menu;
        if self.menu && ui.dismissed(id("radio.cmenu")) {
            self.menu = false;
        }
        if ui.clicked(ctry_id) && !was_open {
            self.menu = true;
            self.menu_filter.clear();
        }
        let ctry_name = self.country.and_then(country_name).unwrap_or("All countries");
        let ctry = row()
            .id(ctry_id)
            .align_center()
            .gap(6.0)
            .cursor(Cursor::Pointer)
            .role(Role::Button)
            .label("Country")
            .child(text(
                ctry_name,
                TextStyle::albert(14.0, 600).color(th.ink(0.75)).lines(1),
            ))
            .child(icon("chevron", 14.0, th.ink(0.75)));
        if self.menu
            && let Some(at) = ui.rect(ctry_id)
        {
            let menu = self.country_menu(ui);
            ui.overlay(Overlay {
                id: id("radio.cmenu"),
                anchor: Anchor::Below(at),
                modal: false,
                veil: false,
                el: menu,
            });
        }
        let find = row()
            .align_center()
            .gap(22.0)
            .pad(0.0, 0.0, 12.0, 0.0)
            .hairline(engine::Side::Bottom, th.ink(0.14))
            .child(icon("search", 18.0, th.ink(0.5)))
            .child(div().grow(1.0).min_w(0.0).child(field))
            .child(ctry);
        let genres = row().wrap().gap(2.0).margin(14.0, 0.0, 6.0, -11.0).children(
            RADIO_GENRES
                .iter()
                .zip(GENRE_LABELS)
                .enumerate()
                .map(|(n, (g, label))| {
                    let cid = id_at("radio.genre", n);
                    let on = self.genre == Some(*g);
                    if ui.clicked(cid) {
                        self.genre = if on { None } else { Some(*g) };
                    }
                    chip(ui, cid, label, on)
                }),
        );

        let title = text(
            list_title(&self.query, self.genre, self.country),
            TextStyle::albert(13.0, 600).color(th.ink(0.45)),
        )
        .margin(22.0, 0.0, 4.0, 0.0);
        let mut body = col().child(title);
        match self.result.take() {
            None => {
                body = body.child(
                    row()
                        .align_center()
                        .gap(8.0)
                        .margin(14.0, 0.0, 0.0, 0.0)
                        .child(dots(th.ink))
                        .child(text(
                            "Finding stations\u{2026}",
                            TextStyle::albert(14.0, 400).color(th.ink(0.6)),
                        )),
                );
            }
            Some(Err(())) => {
                let (el, again) = message(
                    ui,
                    "Couldn't load the station list. Check your connection.",
                    Some(id("radio.again")),
                );
                if again {
                    self.retry += 1;
                }
                body = body.child(el);
                self.result = Some(Err(()));
            }
            Some(Ok(list)) if list.is_empty() => {
                let (el, _) = message(ui, "No stations found. Try another word, genre or country.", None);
                body = body.child(el);
                self.result = Some(Ok(list));
            }
            Some(Ok(list)) => {
                let favs: Vec<String> = mine.iter().map(|s| s.uuid.clone()).collect();
                for s in &list {
                    let fav = favs.contains(&s.uuid);
                    let (el, play, star) = station_row(ui, cx, s, is_playing(s), fav);
                    if play {
                        play_station(cx, s);
                    }
                    if star {
                        toggle_star(cx, s);
                    }
                    body = body.child(el);
                }
                self.result = Some(Ok(list));
            }
        }

        // at the tab root there is nowhere to go back to, so no link (mockup)
        let back = cx
            .state
            .nav
            .previous()
            .is_some()
            .then(|| back.margin(0.0, 0.0, 14.0, 0.0));
        col()
            .child_opt(back)
            .child(text("Radio", TextStyle::manrope(46.0, 800).color(th.ink)))
            .child(
                text(
                    "Live stations and nonstop music",
                    TextStyle::albert(14.0, 400).color(ink2),
                )
                .margin(10.0, 0.0, 0.0, 0.0),
            )
            .child(heading("Nonstop music", Some("Endless songs, no ads")))
            .child(div().grid(&[Track::MinZeroFr(1.0); 6]).gap(14.0).children(tiles))
            .child_opt(failed_line)
            .child_opt(mine_row)
            .child(heading("Live radio", None))
            .child(find)
            .child(genres)
            .child(body)
            .child(spacer().h(24.0))
    }
}

/// `genre_label` of `RADIO_GENRES`, in the same order (a test keeps them in step); chips borrow their words.
const GENRE_LABELS: [&str; 10] = [
    "Pop",
    "Rock",
    "Hip hop",
    "Dance",
    "Electronic",
    "Jazz",
    "Classical",
    "Country",
    "Chill",
    "News",
];

impl RadioPage {
    fn country_menu(&mut self, ui: &mut Ui) -> El<'static> {
        let th = *ui.theme();
        let (field, _) = text_field(
            ui,
            id("radio.cfilter"),
            &mut self.menu_filter,
            FieldOpts {
                placeholder: "Find a country",
                style: TextStyle::albert(14.0, 500),
                autofocus: true,
                ..Default::default()
            },
        );
        let mut items = vec![
            div()
                .pad(8.0, 12.0, 8.0, 12.0)
                .hairline(engine::Side::Bottom, th.ink(0.1))
                .child(field),
        ];
        let mut pick: Option<Option<&'static str>> = None;
        let all = id("radio.c.all");
        let tone = |on| if on { Tone::Accent } else { Tone::Plain };
        items.push(menu_item(
            ui,
            all,
            None,
            "All countries",
            self.country.is_none().then_some("\u{2713}"),
            tone(self.country.is_none()),
        ));
        if ui.clicked(all) {
            pick = Some(None);
        }
        let mut list = vec![];
        for (n, (name, code)) in filter_countries(&self.menu_filter).into_iter().enumerate() {
            let cid = id_at("radio.c", n);
            let on = self.country == Some(code);
            list.push(menu_item(ui, cid, None, name, on.then_some("\u{2713}"), tone(on)));
            if ui.clicked(cid) {
                pick = Some(Some(code));
            }
        }
        items.push(col().max_h(320.0).scroll_y(sub(id("radio.cmenu"), 1)).children(list));
        if let Some(p) = pick {
            self.country = p;
            self.menu = false;
        }
        menu_panel(ui, id("radio.cmenu"), 220.0, items)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{self, with_fake_cx};
    use sources::{PageContent, Track};
    use std::time::Instant;

    fn mix_page(songs: std::ops::Range<u32>, name: &str) -> (String, PageContent) {
        let tracks = songs
            .map(|n| Track {
                song: testkit::song(&format!("s{n}")),
                album: None,
                is_video: false,
            })
            .collect();
        let url = format!("https://x/{name}");
        let page = PageContent {
            name: name.into(),
            by: "x".into(),
            kind: "Playlist".into(),
            year: None,
            thumbnail_url: None,
            songs: tracks,
        };
        (url, page)
    }

    fn mood(name: &'static str, query: &'static str) -> Mood {
        Mood {
            name,
            line: "",
            query,
            color: 0,
            art: crate::pages::mood::MoodArt::Sun,
        }
    }

    fn backend_of(f: sources::FakeSources) -> Backend {
        let f = Arc::new(f);
        Backend {
            radio: f.clone(),
            catalog: f,
        }
    }

    fn station(name: &str) -> RadioStation {
        RadioStation {
            uuid: name.into(),
            name: name.into(),
            url: "https://radio.example/s".into(),
            logo: None,
            country: String::new(),
            tags: String::new(),
            codec: "MP3".into(),
            bitrate: 128,
        }
    }

    /// "ja" answers late, everything else at once.
    struct Slow;

    #[async_trait::async_trait]
    impl RadioLookup for Slow {
        async fn search(&self, name: &str, _: &str, _: &str, _: u32) -> sources::Result<Vec<RadioStation>> {
            if name == "ja" {
                tokio::time::sleep(Duration::from_millis(700)).await;
                return Ok(vec![station("Old")]);
            }
            Ok(vec![station("New")])
        }
        async fn click(&self, _: &str) {}
    }

    fn names(p: &RadioPage) -> Vec<String> {
        match &p.result {
            Some(Ok(l)) => l.iter().map(|s| s.name.clone()).collect(),
            _ => vec![],
        }
    }

    #[test]
    fn list_title_words() {
        assert_eq!(list_title("", None, Some("ID")), "Popular in Indonesia");
        assert_eq!(list_title("", None, None), "Popular");
        assert_eq!(list_title("jazz", None, Some("ID")), "Results");
        assert_eq!(list_title("", Some("pop"), None), "Results");
    }

    #[test]
    fn mix_order() {
        assert_eq!(
            nonstop().iter().map(|m| m.name).collect::<Vec<_>>(),
            ["All day", "Chill", "Focus", "Workout", "Night drive"]
        );
    }

    #[test]
    fn mix_failed_words() {
        assert_eq!(
            mix_failed("Chill"),
            "Couldn't start Chill. Check your connection and try again."
        );
    }

    #[test]
    fn genre_words_match_the_table() {
        assert_eq!(RADIO_GENRES.map(genre_label), GENRE_LABELS);
    }

    #[test]
    fn old_search_result_is_ignored() {
        with_fake_cx(|cx| {
            let f = Arc::new(sources::FakeSources::default());
            let mut page = RadioPage::with_backend(Backend {
                radio: Arc::new(Slow),
                catalog: f,
            });
            page.debounce_ms = 10;
            page.country = None;
            page.query = "ja".into();
            page.fire(cx);
            std::thread::sleep(Duration::from_millis(150)); // "ja" is now inside its slow search
            page.query = "jazz".into();
            page.fire(cx);
            let t = Instant::now();
            while t.elapsed() < Duration::from_millis(1100) {
                page.poll(cx);
                std::thread::sleep(Duration::from_millis(20));
            }
            // "ja" answered at about 700 ms, after "jazz"
            assert_eq!(names(&page), ["New"]);
        });
    }

    fn wait_mix(page: &mut RadioPage, cx: &mut AppCx) {
        let t = Instant::now();
        while page.mix.is_some() && t.elapsed() < Duration::from_secs(5) {
            page.poll(cx);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn empty_mix_is_a_failure() {
        with_fake_cx(|cx| {
            let mut page = RadioPage::with_backend(backend_of(sources::FakeSources::default()));
            page.start_mix(cx, mood("Chill", "zzempty mix"));
            wait_mix(&mut page, cx);
            assert_eq!(page.failed.map(|m| m.name), Some("Chill"));
            assert!(page.mix.is_none());
        });
    }

    #[test]
    fn mix_takes_40_from_each_and_dedupes() {
        with_fake_cx(|cx| {
            let mut f = sources::FakeSources::default();
            f.pages
                .extend([mix_page(0..50, "zqmix alpha"), mix_page(30..80, "zqmix beta")]);
            let backend = backend_of(f);
            let m = mood("Chill", "zqmix");
            let songs = cx.rt.block_on(mix_songs(&*backend.catalog, &m)).expect("songs");
            assert_eq!(songs.len(), 70);
            let Command::ShuffleList { songs, from } = mix_command(songs, m.name) else {
                panic!("shuffled play")
            };
            assert_eq!((songs.len(), from.as_deref()), (70, Some("Nonstop \u{b7} Chill")));
        });
    }

    #[test]
    fn covers_are_the_first_four_with_art() {
        let mut songs: Vec<Song> = (0..6).map(|n| testkit::song(&format!("c{n}"))).collect();
        for (n, s) in songs.iter_mut().enumerate() {
            s.thumbnail_url = (n != 1).then(|| format!("https://i/{n}"));
        }
        assert_eq!(
            first_covers(&songs),
            ["https://i/0", "https://i/2", "https://i/3", "https://i/4"]
        );
    }

    #[test]
    fn page_draws_every_state() {
        with_fake_cx(|cx| {
            let mut f = sources::FakeSources::default();
            f.stations = vec![station("Harbor FM")];
            let mut page = RadioPage::with_backend(backend_of(f));
            page.country = None;
            let mut ui = engine::testing::ui_only();
            let _ = page.view(&mut ui, cx); // finding
            std::thread::sleep(Duration::from_millis(100));
            let _ = page.view(&mut ui, cx); // the list
            assert_eq!(names(&page), ["Harbor FM"]);
            page.menu = true;
            let _ = page.view(&mut ui, cx);
            let mut real = RadioPage::new(cx);
            let _ = real.view(&mut ui, cx);
            std::thread::sleep(Duration::from_millis(100));
            let _ = real.view(&mut ui, cx);
            assert!(matches!(real.result, Some(Ok(_))));
        });
    }
}
