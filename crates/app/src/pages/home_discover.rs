//! Home's discovery shelves (mockup `home-discover.html`): what YouTube Music shows signed out, charts, new releases,
//! moods. A shelf asks for its data only while it is drawn, so a hidden one is never fetched; answers live for the run
//! and a failed one is asked again after a few minutes.

use super::home::{MixKind, Msg, hour_kind, local_hour};
use super::home_layout::Section;
use super::home_shelves::{GAP, SHELF_GAP, art_box, card_of, columns, heading, list_row, person, send, tile_w};
use super::mood;
use crate::widgets::{clock, cover, shelf, text_action};
use crate::{AppCx, AppState, Feed, Load, LoadKey, LoadValue, Msg as AppMsg, Services};
use engine::widgets::{Tone, round_button};
use engine::{Color, Cursor, El, Id, Role, Shadow, TextStyle, Track, Ui, col, div, id, row, sub, text};
use model::Song;
use sources::{Charts, PageLink, SourceError};
use std::cell::RefCell;
use std::time::{Duration, Instant};

const RETRY: Duration = Duration::from_secs(5 * 60);
/// The countries after the reader's own on the Charts shelf.
const OTHER_CHARTS: [(&str, &str); 3] = [("ZZ", "Global"), ("US", "United States"), ("JP", "Japan")];
/// Moods and genres on Home, with what each is.
const MOOD_TILES: [(&str, &str); 8] = [
    ("Chill", "Mood"),
    ("Focus", "Mood"),
    ("Workout", "Mood"),
    ("Party", "Mood"),
    ("Sleep", "Mood"),
    ("Hip-hop", "Genre"),
    ("Rock", "Genre"),
    ("Jazz", "Genre"),
];

/// The country code Home asks the charts for, and its name: this computer's region, else the United States.
pub fn country() -> (&'static str, &'static str) {
    let code = sources::radio::default_country().unwrap_or("US");
    let name = sources::radio::RADIO_COUNTRIES
        .iter()
        .find(|(_, c)| *c == code)
        .map_or("United States", |(n, _)| *n);
    (code, name)
}

pub fn country_name() -> &'static str {
    country().1
}

pub fn time_word() -> &'static str {
    match hour_kind(local_hour()) {
        MixKind::Morning => "morning",
        MixKind::Afternoon => "afternoon",
        MixKind::Evening => "evening",
        MixKind::Night => "night",
    }
}

/// The mood For this <time> opens: morning Energy, afternoon Focus, evening Chill, night Sleep.
fn time_mood() -> &'static str {
    match hour_kind(local_hour()) {
        MixKind::Morning => "Energy",
        MixKind::Afternoon => "Focus",
        MixKind::Evening => "Chill",
        MixKind::Night => "Sleep",
    }
}

// ---- asking: one key per question, a new attempt number after a failure has waited ----

thread_local! {
    // the question, its attempt number, and when its last answer was first seen failed
    static ASKED: RefCell<Vec<(LoadKey, u32, Option<Instant>)>> = const { RefCell::new(vec![]) };
}

fn attempt(base: &LoadKey, n: u32) -> LoadKey {
    match base {
        LoadKey::Discover(f, _) => LoadKey::Discover(f.clone(), n),
        LoadKey::Mood(m, _) => LoadKey::Mood(m, n),
        k => k.clone(),
    }
}

/// The key to read now. It is asked for once; a failed one is asked again as a new attempt after `RETRY`.
fn want(cx: &mut AppCx, base: LoadKey) -> LoadKey {
    let st = cx.state;
    let key = ASKED.with(|a| {
        let mut a = a.borrow_mut();
        let i = a.iter().position(|(k, ..)| *k == base).unwrap_or_else(|| {
            a.push((base.clone(), 0, None));
            a.len() - 1
        });
        let (_, n, failed) = &mut a[i];
        let failing = matches!(st.loaded.get(&attempt(&base, *n)), Load::Failed(_));
        if failing && failed.get_or_insert_with(Instant::now).elapsed() >= RETRY {
            *n += 1;
            *failed = None;
        }
        attempt(&base, *n)
    });
    if matches!(st.loaded.get(&key), Load::Missing) {
        cx.msg(AppMsg::Fetch(key.clone()));
    }
    key
}

enum Fetched<T> {
    Pending,
    /// Failed, or came back empty: the shelf stays away.
    Nothing,
    Ready(T),
}

fn fetch<'s, T>(cx: &mut AppCx<'s, '_>, base: LoadKey, pick: impl FnOnce(&'s LoadValue) -> Option<T>) -> Fetched<T> {
    let st: &'s AppState = cx.state;
    let key = want(cx, base);
    match st.loaded.get(&key) {
        Load::Ready(v) => pick(v).map_or(Fetched::Nothing, Fetched::Ready),
        Load::Failed(_) => Fetched::Nothing,
        _ => Fetched::Pending,
    }
}

fn charts<'s>(cx: &mut AppCx<'s, '_>, code: &'static str) -> Fetched<&'s Charts> {
    fetch(cx, LoadKey::Discover(Feed::Charts(code), 0), |v| match v {
        LoadValue::Charts(c) => Some(c),
        _ => None,
    })
}

/// A chart playlist of a country, with its songs.
fn chart_songs<'s>(
    cx: &mut AppCx<'s, '_>,
    code: &'static str,
    which: fn(&Charts) -> Option<&PageLink>,
) -> Fetched<(&'s PageLink, Vec<Song>)> {
    let link = match charts(cx, code) {
        Fetched::Ready(c) => match which(c) {
            Some(l) => l,
            None => return Fetched::Nothing,
        },
        Fetched::Pending => return Fetched::Pending,
        Fetched::Nothing => return Fetched::Nothing,
    };
    fetch(cx, LoadKey::Discover(Feed::Songs(link.clone()), 0), |v| match v {
        LoadValue::Page(p) if !p.songs.is_empty() => Some((link, p.songs.iter().map(|t| t.song.clone()).collect())),
        _ => None,
    })
}

fn fresh<'s>(cx: &mut AppCx<'s, '_>) -> Fetched<&'s sources::Fresh> {
    fetch(cx, LoadKey::Discover(Feed::Fresh, 0), |v| match v {
        LoadValue::Fresh(f) => Some(f),
        _ => None,
    })
}

fn home_mixes<'s>(cx: &mut AppCx<'s, '_>) -> Fetched<&'s sources::HomeMixes> {
    fetch(cx, LoadKey::Discover(Feed::Mixes, 0), |v| match v {
        LoadValue::HomeMixes(h) => Some(h),
        _ => None,
    })
}

pub(crate) fn run_load(s: &Services, key: LoadKey) {
    let LoadKey::Discover(feed, _) = key.clone() else {
        return;
    };
    let (post, catalog, real) = (s.post.clone(), s.catalog.clone(), s.real.clone());
    s.rt.spawn(async move {
        let got = match (feed, real) {
            (Feed::Songs(link), _) => catalog.page(&link).await.map(LoadValue::Page),
            (Feed::Releases(picked), _) => {
                let picked: Vec<_> = picked
                    .into_iter()
                    .map(|a| sources::PickedArtist {
                        name: a.name,
                        url: a.url,
                        thumbnail_url: a.thumbnail_url,
                    })
                    .collect();
                sources::new_from(&*catalog, &picked).await.map(LoadValue::Pages)
            }
            (_, None) => Err(SourceError::Network("offline".into())),
            (Feed::Charts(code), Some(src)) => src.youtube.charts(code).await.map(LoadValue::Charts),
            (Feed::Fresh, Some(src)) => src.youtube.fresh().await.map(LoadValue::Fresh),
            (Feed::Mixes, Some(src)) => src.youtube.home_mixes().await.map(LoadValue::HomeMixes),
        };
        post.send(AppMsg::Loaded(key, got.map_err(|e| e.to_string())));
    });
}

// ---- pieces ----

fn frame<'a>(ui: &mut Ui, title: &str, link: Option<(Id, &'static str)>, body: El<'a>) -> El<'a> {
    col().w_full().child(heading(ui, title, link)).child(body)
}

fn block<'a>(ui: &Ui, w: f32, h: f32, radius: f32) -> El<'a> {
    div().w(w).h(h).no_shrink().radius(radius).bg(ui.theme().ink(0.06))
}

/// Grey tiles where covers will be.
fn sk_tiles<'a>(ui: &Ui, page_w: f32, n: usize, ratio: f32) -> El<'a> {
    let w = tile_w(page_w, n, SHELF_GAP);
    row().w_full().gap(SHELF_GAP).children((0..n).map(|_| {
        col()
            .child(block(ui, w, w * ratio, 6.0))
            .child(block(ui, w * 0.7, 12.0, 4.0).margin(14.0, 0.0, 0.0, 0.0))
            .child(block(ui, w * 0.45, 10.0, 4.0).margin(8.0, 0.0, 0.0, 0.0))
    }))
}

/// Grey song rows in `cols` columns of `rows`.
fn sk_rows<'a>(ui: &Ui, cols: usize, rows: usize, size: f32) -> El<'a> {
    row()
        .w_full()
        .grid(&vec![Track::MinZeroFr(1.0); cols])
        .gap_xy(0.0, 56.0)
        .children((0..cols).map(|_| {
            col().min_w(0.0).children((0..rows).map(|_| {
                row()
                    .align_center()
                    .gap(14.0)
                    .pad(8.0, 0.0, 8.0, 0.0)
                    .child(block(ui, size, size, 4.0))
                    .child(
                        col()
                            .child(block(ui, 140.0, 12.0, 4.0))
                            .child(block(ui, 80.0, 10.0, 4.0).margin(6.0, 0.0, 0.0, 0.0)),
                    )
            }))
        }))
}

fn wide_page(page_w: f32) -> bool {
    page_w >= 1400.0
}

/// Songs down `per` rows, then on to the next column, `cols` wide.
fn song_grid<'a>(
    ui: &mut Ui,
    cx: &mut AppCx,
    gid: Id,
    songs: &[Song],
    (cols, per): (usize, usize),
    (numbered, size): (bool, f32),
    from: &str,
) -> El<'a> {
    let mut cells = vec![];
    for (c, chunk) in songs.chunks(per).take(cols).enumerate() {
        let mut cell = col().min_w(0.0);
        for (j, s) in chunk.iter().enumerate() {
            let i = c * per + j;
            let rid = sub(gid, i as u64 + 1);
            if ui.clicked(rid) {
                send(cx, Msg::Play(songs.to_vec(), i, from.to_string()));
            }
            let length = if s.duration_sec > 0 {
                clock(u64::from(s.duration_sec) * 1000)
            } else {
                String::new()
            };
            cell = cell.child(list_row(ui, rid, numbered.then_some(i + 1), s, length, size));
        }
        cells.push(cell);
    }
    row()
        .w_full()
        .grid(&vec![Track::MinZeroFr(1.0); cols])
        .gap_xy(0.0, 56.0)
        .children(cells)
}

/// Album or playlist tiles that open their page.
fn link_shelf<'a>(
    ui: &mut Ui,
    cx: &mut AppCx,
    gid: Id,
    links: &[PageLink],
    page_w: f32,
    line: impl Fn(&PageLink) -> String,
) -> El<'a> {
    let w = tile_w(page_w, columns(page_w), SHELF_GAP);
    let mut items = vec![];
    for (i, l) in links.iter().take(12).enumerate() {
        let cid = sub(gid, i as u64 + 1);
        if ui.clicked(cid) {
            send(cx, Msg::OpenLink(l.clone()));
        }
        items.push(card_of(
            ui,
            cid,
            w,
            1.0,
            &[l.thumbnail_url.as_deref()],
            l.name.clone(),
            line(l),
        ));
    }
    shelf(ui, sub(gid, 0xffff), items)
}

/// A song tile of a shelf that plays the shelf from there.
fn song_shelf<'a>(ui: &mut Ui, cx: &mut AppCx, gid: Id, songs: &[Song], page_w: f32, from: &str) -> El<'a> {
    let w = tile_w(page_w, columns(page_w), SHELF_GAP);
    let mut items = vec![];
    for (i, s) in songs.iter().take(12).enumerate() {
        let cid = sub(gid, i as u64 + 1);
        if ui.clicked(cid) {
            send(cx, Msg::Play(songs.to_vec(), i, from.to_string()));
        }
        items.push(card_of(
            ui,
            cid,
            w,
            1.0,
            &[s.thumbnail_url.as_deref()],
            s.title.clone(),
            s.artist.clone(),
        ));
    }
    shelf(ui, sub(gid, 0xffff), items)
}

/// A cover with its rank in big digits over a fade at the foot.
fn rank_tile<'a>(ui: &mut Ui, cid: Id, w: f32, rank: usize, s: &Song) -> El<'a> {
    let th = *ui.theme();
    let art = div()
        .size(w, w)
        .no_shrink()
        .radius(6.0)
        .clip()
        .child(cover(ui, s.thumbnail_url.as_deref(), w, 6.0, true))
        .child(
            div()
                .absolute()
                .inset(0.0)
                .gradient(180.0, &[(0.25, th.bg.with_alpha(0.0)), (1.0, th.bg.with_alpha(0.92))]),
        )
        .child(
            text(rank.to_string(), TextStyle::manrope(54.0, 800).color(th.ink).lines(1))
                .absolute()
                .left(12.0)
                .bottom(6.0),
        );
    col()
        .id(cid)
        .w(w)
        .min_w(0.0)
        .no_shrink()
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(s.title.clone())
        .child(art)
        .child(text(s.title.clone(), TextStyle::albert(14.0, 600).color(th.ink).lines(1)).margin(12.0, 0.0, 0.0, 0.0))
        .child(text(
            s.artist.clone(),
            TextStyle::albert(12.0, 400).color(th.ink(0.5)).lines(1),
        ))
}

/// A coloured tile with a big word, for a mood, a genre or a decade.
fn gradient_tile<'a>(ui: &Ui, cid: Id, (w, h): (f32, f32), color: u32, title: &str, small: &str, big: bool) -> El<'a> {
    let white = |a: f32| Color::rgba(1.0, 1.0, 1.0, a);
    let size = if big { 44.0 } else { 19.0 };
    div()
        .id(cid)
        .w(w)
        .h(h)
        .radius(10.0)
        .bg(Color::hex(color))
        .clip()
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(title.to_string())
        .translate(0.0, if ui.hovered(cid) { -2.0 } else { 0.0 })
        .child(
            div()
                .absolute()
                .inset(0.0)
                .gradient(160.0, &[(0.0, white(0.08)), (1.0, Color::rgba(0.0, 0.0, 0.0, 0.35))]),
        )
        .child(
            col()
                .absolute()
                .left(16.0)
                .bottom(14.0)
                .child(text(
                    title.to_string(),
                    TextStyle::manrope(size, if big { 800 } else { 700 })
                        .color(white(1.0))
                        .lines(1),
                ))
                .child(
                    text(
                        small.to_string(),
                        TextStyle::albert(12.0, 400).color(white(0.62)).lines(1),
                    )
                    .margin(2.0, 0.0, 0.0, 0.0),
                ),
        )
}

// ---- the shelves ----

fn mine<'a>(ui: &mut Ui, cx: &mut AppCx, page_w: f32) -> Option<El<'a>> {
    let picked = cx.settings.picked_artists();
    if picked.is_empty() {
        return None;
    }
    let title = Section::Mine.name();
    let got = fetch(cx, LoadKey::Discover(Feed::Releases(picked), 0), |v| match v {
        LoadValue::Pages(l) if !l.is_empty() => Some(l),
        _ => None,
    });
    let body = match got {
        Fetched::Nothing => return None,
        Fetched::Pending => sk_tiles(ui, page_w, columns(page_w), 1.0),
        Fetched::Ready(l) => link_shelf(ui, cx, id("home.mine"), l, page_w, |l| match l.year {
            Some(y) => format!("{} · {y}", l.by),
            None => l.by.clone(),
        }),
    };
    Some(frame(ui, &title, None, body))
}

fn trend<'a>(ui: &mut Ui, cx: &mut AppCx, page_w: f32) -> Option<El<'a>> {
    let title = Section::Trend.name();
    let cols = if wide_page(page_w) { 3 } else { 2 };
    match chart_songs(cx, country().0, |c| c.trending.as_ref()) {
        Fetched::Nothing => None,
        Fetched::Pending => Some(frame(ui, &title, None, sk_rows(ui, cols, 4, 40.0))),
        Fetched::Ready((link, songs)) => {
            let all = id("home.trend_all");
            if ui.clicked(all) {
                send(cx, Msg::OpenLink(link.clone()));
            }
            let body = song_grid(ui, cx, id("home.trend"), &songs, (cols, 4), (true, 40.0), &title);
            Some(frame(ui, &title, Some((all, "See all")), body))
        }
    }
}

fn videos<'a>(ui: &mut Ui, cx: &mut AppCx, page_w: f32) -> Option<El<'a>> {
    let title = Section::Videos.name();
    let n = if wide_page(page_w) { 5 } else { 4 };
    let body = match fresh(cx) {
        Fetched::Nothing => return None,
        Fetched::Pending => sk_tiles(ui, page_w, n, 9.0 / 16.0),
        Fetched::Ready(f) if f.videos.is_empty() => return None,
        Fetched::Ready(f) => {
            let songs: Vec<Song> = f.videos.iter().map(|v| v.song.clone()).collect();
            let (gid, w) = (id("home.videos"), tile_w(page_w, n, SHELF_GAP));
            let mut items = vec![];
            for (i, v) in f.videos.iter().take(12).enumerate() {
                let cid = sub(gid, i as u64 + 1);
                if ui.clicked(cid) {
                    send(cx, Msg::Play(songs.clone(), i, title.clone()));
                }
                let line = match &v.views {
                    Some(views) => format!("{} · {views}", v.song.artist),
                    None => v.song.artist.clone(),
                };
                items.push(card_of(
                    ui,
                    cid,
                    w,
                    9.0 / 16.0,
                    &[v.song.thumbnail_url.as_deref()],
                    v.song.title.clone(),
                    line,
                ));
            }
            shelf(ui, sub(gid, 0xffff), items)
        }
    };
    Some(frame(ui, &title, None, body))
}

fn new_releases<'a>(ui: &mut Ui, cx: &mut AppCx, page_w: f32) -> Option<El<'a>> {
    let title = Section::New.name();
    let body = match fresh(cx) {
        Fetched::Nothing => return None,
        Fetched::Pending => sk_tiles(ui, page_w, columns(page_w), 1.0),
        Fetched::Ready(f) if f.albums.is_empty() => return None,
        Fetched::Ready(f) => link_shelf(ui, cx, id("home.new"), &f.albums, page_w, |l| l.by.clone()),
    };
    Some(frame(ui, &title, None, body))
}

fn daily<'a>(ui: &mut Ui, cx: &mut AppCx, page_w: f32) -> Option<El<'a>> {
    let title = Section::Daily.name();
    let n = columns(page_w);
    let body = match chart_songs(cx, country().0, |c| c.daily.as_ref()) {
        Fetched::Nothing => return None,
        Fetched::Pending => sk_tiles(ui, page_w, n, 1.0),
        Fetched::Ready((_, songs)) => {
            let (gid, w) = (id("home.daily"), tile_w(page_w, n, SHELF_GAP));
            let mut items = vec![];
            for (i, s) in songs.iter().take(12).enumerate() {
                let cid = sub(gid, i as u64 + 1);
                if ui.clicked(cid) {
                    send(cx, Msg::Play(songs.clone(), i, title.clone()));
                }
                items.push(rank_tile(ui, cid, w, i + 1, s));
            }
            shelf(ui, sub(gid, 0xffff), items)
        }
    };
    Some(frame(ui, &title, None, body))
}

fn for_this<'a>(ui: &mut Ui, cx: &mut AppCx, page_w: f32) -> Option<El<'a>> {
    let th = *ui.theme();
    let (title, name) = (Section::ForThis.name(), time_mood());
    let (cols, rows) = if wide_page(page_w) { (4, 2) } else { (3, 2) };
    let got = fetch(cx, LoadKey::Mood(name, 0), |v| match v {
        LoadValue::Pages(l) if !l.is_empty() => Some(l),
        _ => None,
    });
    let body = match got {
        Fetched::Nothing => return None,
        Fetched::Pending => row()
            .w_full()
            .grid(&vec![Track::MinZeroFr(1.0); cols])
            .gap_xy(10.0, 16.0)
            .children((0..cols * rows).map(|_| div().w_full().h(80.0).radius(10.0).bg(th.ink(0.06)))),
        Fetched::Ready(l) => {
            let gid = id("home.for_this");
            let mut cells = vec![];
            for (i, p) in l.iter().take(cols * rows).enumerate() {
                let cid = sub(gid, i as u64 + 1);
                if ui.clicked(cid) {
                    send(cx, Msg::OpenLink(p.clone()));
                }
                let hot = ui.hovered(cid);
                cells.push(
                    row()
                        .id(cid)
                        .min_w(0.0)
                        .align_center()
                        .gap(14.0)
                        .pad(8.0, 8.0, 8.0, 8.0)
                        .radius(10.0)
                        .bg(th.ink(if hot { 0.08 } else { 0.045 }))
                        .cursor(Cursor::Pointer)
                        .role(Role::Button)
                        .label(p.name.clone())
                        .child(cover(ui, p.thumbnail_url.as_deref(), 64.0, 6.0, false))
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .child(text(
                                    p.name.clone(),
                                    TextStyle::albert(14.0, 600).color(th.ink).lines(1),
                                ))
                                .child(text(
                                    format!("{name} · playlist"),
                                    TextStyle::albert(12.0, 400).color(th.ink(0.5)).lines(1),
                                )),
                        ),
                );
            }
            row()
                .w_full()
                .grid(&vec![Track::MinZeroFr(1.0); cols])
                .gap_xy(10.0, 16.0)
                .children(cells)
        }
    };
    Some(frame(ui, &title, None, body))
}

fn top_artists<'a>(ui: &mut Ui, cx: &mut AppCx, page_w: f32) -> Option<El<'a>> {
    let title = Section::TopArtists.name();
    let n = if wide_page(page_w) { 9 } else { 7 };
    let w = tile_w(page_w, n, GAP);
    let body = match charts(cx, country().0) {
        Fetched::Nothing => return None,
        Fetched::Ready(c) if c.artists.is_empty() => return None,
        Fetched::Pending => row()
            .w_full()
            .gap(GAP)
            .children((0..n).map(|_| block(ui, w, w, w / 2.0))),
        Fetched::Ready(c) => {
            let gid = id("home.top_artists");
            let mut cells = vec![];
            for (i, a) in c.artists.iter().take(n).enumerate() {
                let cid = sub(gid, i as u64 + 1);
                if ui.clicked(cid) {
                    send(cx, Msg::OpenLink(a.clone()));
                }
                cells.push(person(
                    ui,
                    cid,
                    w,
                    a.thumbnail_url.as_deref(),
                    a.name.clone(),
                    Some(i + 1),
                ));
            }
            row()
                .w_full()
                .grid(&vec![Track::MinZeroFr(1.0); n])
                .gap(GAP)
                .children(cells)
        }
    };
    Some(frame(ui, &title, None, body))
}

fn mixes<'a>(ui: &mut Ui, cx: &mut AppCx, page_w: f32) -> Option<El<'a>> {
    let th = *ui.theme();
    let title = Section::Mixes.name();
    let shape = if wide_page(page_w) { (4, 3) } else { (3, 3) };
    let panel = |inner: El<'a>| {
        div()
            .w_full()
            .pad(8.0, 18.0, 8.0, 18.0)
            .radius(14.0)
            .bg(th.ink(0.035))
            .ring(1.0, 0.0, th.ink(0.05))
            .ring_inside()
            .child(inner)
    };
    let body = match home_mixes(cx) {
        Fetched::Nothing => return None,
        Fetched::Ready(h) if h.songs.is_empty() => return None,
        Fetched::Pending => panel(sk_rows(ui, shape.0, shape.1, 48.0)),
        Fetched::Ready(h) => {
            let grid = song_grid(ui, cx, id("home.mixes"), &h.songs, shape, (false, 48.0), &title);
            panel(grid)
        }
    };
    Some(frame(ui, &title, None, body))
}

fn charts_shelf<'a>(ui: &mut Ui, cx: &mut AppCx, page_w: f32) -> Option<El<'a>> {
    let th = *ui.theme();
    let title = Section::Charts.name();
    let cols = if wide_page(page_w) { 4 } else { 3 };
    let (own, own_name) = country();
    let mut places = vec![(own, own_name)];
    places.extend(OTHER_CHARTS.into_iter().filter(|(c, _)| *c != own));
    let mut ready = vec![];
    let mut pending = false;
    for (code, name) in places.into_iter().take(cols) {
        match charts(cx, code) {
            Fetched::Ready(c) => ready.extend(c.top100.clone().map(|l| (l, name))),
            Fetched::Pending => pending = true,
            Fetched::Nothing => {}
        }
    }
    if ready.is_empty() && !pending {
        return None;
    }
    let gid = id("home.charts");
    let mut cells = vec![];
    for (i, (l, name)) in ready.iter().enumerate() {
        let cid = sub(gid, i as u64 + 1);
        if ui.clicked(cid) {
            send(cx, Msg::OpenLink(l.clone()));
        }
        let hot = ui.hovered(cid);
        cells.push(
            row()
                .id(cid)
                .h(150.0)
                .min_w(0.0)
                .align_center()
                .gap(20.0)
                .pad(0.0, 20.0, 0.0, 20.0)
                .radius(14.0)
                .bg(th.ink(if hot { 0.075 } else { 0.045 }))
                .ring(1.0, 0.0, th.ink(0.06))
                .ring_inside()
                .clip()
                .cursor(Cursor::Pointer)
                .role(Role::Button)
                .label(format!("Top 100 {name}"))
                .child(art_box(ui, l.thumbnail_url.as_deref(), 110.0, 110.0, 8.0))
                .child(
                    col()
                        .min_w(0.0)
                        .child(text("Top 100", TextStyle::manrope(26.0, 800).color(th.ink).lines(1)))
                        .child(
                            text(*name, TextStyle::albert(15.0, 600).color(th.ink).lines(1)).margin(6.0, 0.0, 0.0, 0.0),
                        )
                        .child(text(
                            "100 songs",
                            TextStyle::albert(12.0, 400).color(th.ink(0.5)).lines(1),
                        )),
                ),
        );
    }
    if pending {
        let missing = cols - cells.len().min(cols);
        cells.extend((0..missing).map(|_| div().w_full().h(150.0).radius(14.0).bg(th.ink(0.06))));
    }
    let body = row()
        .w_full()
        .grid(&vec![Track::MinZeroFr(1.0); cols])
        .gap(16.0)
        .children(cells);
    Some(frame(ui, &title, None, body))
}

fn world<'a>(ui: &mut Ui, cx: &mut AppCx, page_w: f32) -> Option<El<'a>> {
    let title = Section::World.name();
    let body = match chart_songs(cx, "ZZ", |c| c.daily.as_ref()) {
        Fetched::Nothing => return None,
        Fetched::Pending => sk_tiles(ui, page_w, columns(page_w), 1.0),
        Fetched::Ready((_, songs)) => song_shelf(ui, cx, id("home.world"), &songs, page_w, "Global top songs"),
    };
    Some(frame(ui, &title, None, body))
}

fn throwback<'a>(ui: &mut Ui, cx: &mut AppCx, page_w: f32) -> El<'a> {
    let w = tile_w(page_w, 5, 20.0);
    let gid = id("home.throwback");
    let mut cells = vec![];
    for (i, m) in mood::DECADES.iter().enumerate() {
        let cid = sub(gid, i as u64 + 1);
        if ui.clicked(cid) {
            cx.msg(AppMsg::Mood(mood::Msg::Open(m.name)));
        }
        cells.push(gradient_tile(ui, cid, (w, w / 2.2), m.color, m.name, "Playlists", true));
    }
    frame(
        ui,
        &Section::Throwback.name(),
        None,
        row()
            .w_full()
            .grid(&[Track::MinZeroFr(1.0); 5])
            .gap(20.0)
            .children(cells),
    )
}

fn themed<'a>(ui: &mut Ui, cx: &mut AppCx, page_w: f32) -> Option<El<'a>> {
    match home_mixes(cx) {
        Fetched::Nothing => None,
        Fetched::Ready(h) => {
            let (title, lists) = h.themed.as_ref()?;
            let body = link_shelf(ui, cx, id("home.themed"), lists, page_w, |_| "Playlist".into());
            Some(frame(ui, title, None, body))
        }
        Fetched::Pending => Some(frame(
            ui,
            &Section::Themed.name(),
            None,
            sk_tiles(ui, page_w, columns(page_w), 1.0),
        )),
    }
}

fn moods<'a>(ui: &mut Ui, cx: &mut AppCx, page_w: f32) -> El<'a> {
    let n = columns(page_w);
    let w = tile_w(page_w, n, GAP);
    let gid = id("home.moods");
    let mut cells = vec![];
    for (i, (name, kind)) in MOOD_TILES.into_iter().take(n).enumerate() {
        let (Some(m), cid) = (mood::find(name), sub(gid, i as u64 + 1)) else {
            continue;
        };
        if ui.clicked(cid) {
            cx.msg(AppMsg::Mood(mood::Msg::Open(m.name)));
        }
        cells.push(gradient_tile(ui, cid, (w, w / 1.75), m.color, name, kind, false));
    }
    frame(
        ui,
        &Section::Moods.name(),
        None,
        row()
            .w_full()
            .grid(&vec![Track::MinZeroFr(1.0); n])
            .gap(GAP)
            .children(cells),
    )
}

/// A discovery section of Home, or `None` while it has nothing to show.
pub fn section<'a>(ui: &mut Ui, cx: &mut AppCx, s: Section, page_w: f32) -> Option<El<'a>> {
    match s {
        Section::Mine => mine(ui, cx, page_w),
        Section::Trend => trend(ui, cx, page_w),
        Section::Videos => videos(ui, cx, page_w),
        Section::New => new_releases(ui, cx, page_w),
        Section::Daily => daily(ui, cx, page_w),
        Section::ForThis => for_this(ui, cx, page_w),
        Section::TopArtists => top_artists(ui, cx, page_w),
        Section::Mixes => mixes(ui, cx, page_w),
        Section::Charts => charts_shelf(ui, cx, page_w),
        Section::World => world(ui, cx, page_w),
        Section::Throwback => Some(throwback(ui, cx, page_w)),
        Section::Themed => themed(ui, cx, page_w),
        Section::Moods => Some(moods(ui, cx, page_w)),
        _ => None,
    }
}

// ---- the top of a fresh Home ----

/// The greeting and Trending 20 as the top block, for Home before anything was played. Trending hidden in Edit Home
/// leaves the greeting alone; Trending failing says what will come back.
pub fn fresh_top<'a>(ui: &mut Ui, cx: &mut AppCx, page_w: f32, trending: bool) -> El<'a> {
    let th = *ui.theme();
    let (code, name) = country();
    let state = trending.then(|| chart_songs(cx, code, |c| c.trending.as_ref()));
    let words = match &state {
        None => "Welcome to Spotifry.".to_string(),
        Some(Fetched::Nothing) => "Welcome to Spotifry. Trending and new music come back when you are online.".into(),
        Some(_) => format!("Welcome to Spotifry. Here is what {name} is playing today."),
    };
    let greet = row()
        .w_full()
        .align_center()
        .justify_between()
        .child(text(words, TextStyle::albert(14.0, 400).color(th.ink(0.6)).lines(1)))
        .child(super::home::edit_link(ui, id("home.edit")).margin(-6.0, 0.0, -6.0, 0.0));
    let top = match state {
        Some(Fetched::Ready((link, songs))) => trending_block(ui, cx, page_w, name, link, &songs),
        Some(Fetched::Pending) => row()
            .w_full()
            .gap(40.0)
            .align_end()
            .margin(26.0, 0.0, 0.0, 0.0)
            .child(block(ui, 232.0, 232.0, 8.0))
            .child(
                col()
                    .grow(1.0)
                    .child(block(ui, 180.0, 12.0, 4.0))
                    .child(block(ui, 320.0, 56.0, 6.0).margin(16.0, 0.0, 16.0, 0.0))
                    .child(block(ui, 140.0, 14.0, 4.0)),
            ),
        _ => div().h(8.0),
    };
    col().w_full().child(greet).child(top)
}

fn trending_block<'a>(ui: &mut Ui, cx: &mut AppCx, page_w: f32, name: &str, link: &PageLink, songs: &[Song]) -> El<'a> {
    let th = *ui.theme();
    let from = format!("Trending 20 {name}");
    let (play, shuffle, all) = (id("home.trend_play"), id("home.trend_shuffle"), id("home.trend_all"));
    if ui.clicked(play) {
        send(cx, Msg::Play(songs.to_vec(), 0, from.clone()));
    }
    if ui.clicked(shuffle) {
        send(cx, Msg::Shuffle(songs.to_vec(), from.clone()));
    }
    if ui.clicked(all) {
        send(cx, Msg::OpenLink(link.clone()));
    }
    let art = div()
        .no_shrink()
        .shadow(Shadow::css(0.0, 30.0, 70.0, Color::rgba(0.0, 0.0, 0.0, 0.45)))
        .child(cover(ui, link.thumbnail_url.as_deref(), 232.0, 8.0, true));
    let info = col()
        .grow(1.0)
        .min_w(0.0)
        .h(232.0)
        .justify_end()
        .child(text(
            format!("Start here · {name}, today"),
            TextStyle::albert(13.0, 400).color(th.ink(0.65)).lines(1),
        ))
        .child(
            text(
                "Trending 20",
                TextStyle::manrope(if page_w >= 1200.0 { 60.0 } else { 48.0 }, 800)
                    .color(th.ink)
                    .line_height(0.98)
                    .lines(1),
            )
            .margin(12.0, 0.0, 12.0, 0.0),
        )
        .child(text(
            format!("{} songs · updated today", songs.len()),
            TextStyle::albert(16.0, 400).color(th.ink(0.75)).lines(1),
        ))
        .child(
            row()
                .gap(26.0)
                .align_center()
                .margin(30.0, 0.0, 0.0, 0.0)
                .child(round_button(ui, play, "play", 48.0, Tone::Accent, "Play"))
                .child(text_action(ui, shuffle, Some("shuffle"), "Shuffle", false)),
        );
    let gid = id("home.trend_top");
    let mut rows = col().min_w(0.0);
    for (i, s) in songs.iter().take(4).enumerate() {
        let rid = sub(gid, i as u64 + 1);
        if ui.clicked(rid) {
            send(cx, Msg::Play(songs.to_vec(), i, from.clone()));
        }
        let length = clock(u64::from(s.duration_sec) * 1000);
        rows = rows.child(list_row(ui, rid, Some(i + 1), s, length, 40.0));
    }
    let see = text(
        format!("See all {} ›", songs.len()),
        TextStyle::albert(13.0, 400)
            .color(if ui.hovered(all) { th.ink } else { th.ink(0.55) })
            .lines(1),
    )
    .id(all)
    .cursor(Cursor::Pointer)
    .role(Role::Button)
    .margin(6.0, 0.0, 0.0, 0.0);
    let panel = row()
        .w((page_w * 0.4).min(520.0))
        .no_shrink()
        .gap(32.0)
        .child(div().w(1.0).no_shrink().bg(th.ink(0.09)))
        .child(col().grow(1.0).min_w(0.0).child(rows).child(see));
    row()
        .w_full()
        .gap(40.0)
        .align_end()
        .margin(26.0, 0.0, 0.0, 0.0)
        .child(art)
        .child(info)
        .child(panel)
}

// ---- Edit Home's cover for a shelf: only what is already loaded, so a hidden shelf is never fetched ----

fn peek(st: &AppState, base: LoadKey) -> Option<&LoadValue> {
    let n = ASKED.with(|a| a.borrow().iter().find(|(k, ..)| *k == base).map_or(0, |e| e.1));
    match st.loaded.get(&attempt(&base, n)) {
        Load::Ready(v) => Some(v),
        _ => None,
    }
}

pub fn preview(cx: &AppCx, s: Section) -> Option<String> {
    let st = cx.state;
    let charts = |code| match peek(st, LoadKey::Discover(Feed::Charts(code), 0)) {
        Some(LoadValue::Charts(c)) => Some(c),
        _ => None,
    };
    let thumb = |l: Option<&PageLink>| l.and_then(|l| l.thumbnail_url.clone());
    let (own, _) = country();
    match s {
        Section::Mine => match peek(st, LoadKey::Discover(Feed::Releases(cx.settings.picked_artists()), 0)) {
            Some(LoadValue::Pages(l)) => thumb(l.first()),
            _ => None,
        },
        Section::Trend => thumb(charts(own)?.trending.as_ref()),
        Section::Daily => thumb(charts(own)?.daily.as_ref()),
        Section::TopArtists => thumb(charts(own)?.artists.first()),
        Section::Charts => thumb(charts(own)?.top100.as_ref()),
        Section::World => thumb(charts("ZZ")?.daily.as_ref()),
        Section::Videos | Section::New => match peek(st, LoadKey::Discover(Feed::Fresh, 0)) {
            Some(LoadValue::Fresh(f)) if s == Section::New => thumb(f.albums.first()),
            Some(LoadValue::Fresh(f)) => f.videos.first()?.song.thumbnail_url.clone(),
            _ => None,
        },
        Section::Mixes | Section::Themed => match peek(st, LoadKey::Discover(Feed::Mixes, 0)) {
            Some(LoadValue::HomeMixes(h)) if s == Section::Mixes => h.songs.first()?.thumbnail_url.clone(),
            Some(LoadValue::HomeMixes(h)) => thumb(h.themed.as_ref()?.1.first()),
            _ => None,
        },
        _ => None,
    }
}
