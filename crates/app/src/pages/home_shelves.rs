//! Home's own sections under the cards (mockup `home-e1.html`): Keep listening, Recently played, For you, Your playlists,
//! Your artists and Most played, and the dispatch to the discovery shelves. Each is `None` while it has nothing to show.

use super::home::{Msg, cards_now};
use super::home_layout::Section;
use super::library::{new_tile, playlist_card, playlist_order};
use crate::widgets::{cover, shelf, text_action};
use crate::{AppCx, LibraryView, Msg as AppMsg, Route};
use engine::{Cursor, El, Fit, Id, Role, TextStyle, Track, Ui, col, div, icon, id, image, row, sub, text};
use model::Song;
use std::cell::RefCell;
use std::time::{Duration, Instant};

/// Between covers on a grid, and on a sideways row (the shelf's own gap).
pub(super) const GAP: f32 = 24.0;
pub(super) const SHELF_GAP: f32 = 18.0;
const RECENT_SHOWN: usize = 12;
const MOST_SHOWN: u32 = 10;

/// How many covers stand across the page: 5 on a 1280 window, 7 on a wide one.
pub fn columns(page_w: f32) -> usize {
    match page_w {
        w if w >= 1400.0 => 7,
        w if w >= 900.0 => 5,
        _ => 4,
    }
}

pub(super) fn tile_w(page_w: f32, n: usize, gap: f32) -> f32 {
    ((page_w - gap * (n - 1) as f32) / n as f32).max(80.0)
}

pub(super) fn send(cx: &mut AppCx, m: Msg) {
    cx.msg(AppMsg::Home(m));
}

/// A section's name, with its one link at the far end.
pub(super) fn heading<'a>(ui: &mut Ui, title: &str, link: Option<(Id, &'static str)>) -> El<'a> {
    let th = *ui.theme();
    let link = link.map(|(lid, words)| {
        text(
            words,
            TextStyle::albert(13.0, 500)
                .color(if ui.hovered(lid) { th.ink } else { th.ink(0.55) })
                .lines(1),
        )
        .id(lid)
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(format!("{title}: {words}"))
    });
    row()
        .w_full()
        .align_baseline()
        .justify_between()
        .margin(64.0, 0.0, 18.0, 0.0)
        .child(text(
            title.to_string(),
            TextStyle::manrope(20.0, 700).color(th.ink).lines(1),
        ))
        .child_opt(link)
}

/// The round play mark a cover shows under the pointer.
fn play_mark<'a>(ui: &Ui) -> El<'a> {
    let th = ui.theme();
    div()
        .absolute()
        .left(10.0)
        .bottom(10.0)
        .size(40.0, 40.0)
        .circle()
        .bg(th.ink)
        .align_center()
        .justify_center()
        .child(icon("play", 15.0, th.bg))
}

/// A cover at `w` by `h`; square ones are the shared cover.
pub(super) fn art_box<'a>(ui: &mut Ui, url: Option<&str>, w: f32, h: f32, radius: f32) -> El<'a> {
    if w == h {
        return cover(ui, url, w, radius, true);
    }
    let grey = ui.theme().ink(0.06);
    let img = url.and_then(|u| ui.images.get(&crate::art_at(u, true), w, h, 2.0));
    image(img, Fit::Cover)
        .size(w, h)
        .no_shrink()
        .radius(radius)
        .bg(grey)
        .clip()
}

/// A square cover with the second one peeking from the corner, and two lines under it.
fn card<'a>(ui: &mut Ui, cid: Id, size: f32, songs: &[Song], title: String, line: String) -> El<'a> {
    let urls: Vec<Option<&str>> = songs.iter().take(2).map(|s| s.thumbnail_url.as_deref()).collect();
    card_of(ui, cid, size, 1.0, &urls, title, line)
}

/// `card` for any covers: `ratio` is the cover's height over its width, the second url the peeking one.
pub(super) fn card_of<'a>(
    ui: &mut Ui,
    cid: Id,
    size: f32,
    ratio: f32,
    urls: &[Option<&str>],
    title: String,
    line: String,
) -> El<'a> {
    let th = *ui.theme();
    let url = |i: usize| urls.get(i).copied().flatten();
    let mut art = div()
        .size(size, size * ratio)
        .no_shrink()
        .child(art_box(ui, url(0), size, size * ratio, 6.0));
    if urls.len() > 1 {
        art = art.child(
            div()
                .absolute()
                .right(-6.0)
                .bottom(-6.0)
                .radius(6.0)
                .ring(3.0, 0.0, th.bg)
                .child(cover(ui, url(1), size * 0.52, 6.0, true)),
        );
    }
    if ui.hovered(cid) {
        art = art.child(play_mark(ui));
    }
    col()
        .id(cid)
        .w(size)
        .min_w(0.0)
        .no_shrink()
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(title.clone())
        .child(art)
        .child(text(title, TextStyle::albert(14.0, 600).color(th.ink).lines(1)).margin(12.0, 0.0, 0.0, 0.0))
        .child(text(line, TextStyle::albert(12.0, 400).color(th.ink(0.5)).lines(1)))
}

/// A song row: its number when given, the cover, title over artist, and `right` at the far end.
pub(super) fn list_row<'a>(ui: &mut Ui, rid: Id, num: Option<usize>, s: &Song, right: String, size: f32) -> El<'a> {
    let th = *ui.theme();
    let hot = ui.hovered(rid);
    row()
        .id(rid)
        .min_w(0.0)
        .align_center()
        .gap(14.0)
        .pad(8.0, 8.0, 8.0, 8.0)
        .margin(0.0, -8.0, 0.0, -8.0)
        .radius(8.0)
        .bg(th.ink(if hot { 0.05 } else { 0.0 }))
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(s.title.clone())
        .child_opt(num.map(|n| {
            row()
                .w(22.0)
                .no_shrink()
                .justify_end()
                .child(text(n.to_string(), TextStyle::albert(13.0, 400).color(th.ink(0.55))))
        }))
        .child(cover(ui, s.thumbnail_url.as_deref(), size, 4.0, false))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(text(
                    s.title.clone(),
                    TextStyle::albert(14.0, 600).color(th.ink).lines(1),
                ))
                .child(text(
                    s.artist.clone(),
                    TextStyle::albert(12.0, 400).color(th.ink(0.5)).lines(1),
                )),
        )
        .child_if(!right.is_empty(), || {
            text(right, TextStyle::albert(12.0, 400).color(th.ink(0.55)).lines(1))
        })
}

/// A round photo with the name under it, and a rank chip on the photo when given.
pub(super) fn person<'a>(ui: &mut Ui, cid: Id, w: f32, url: Option<&str>, name: String, rank: Option<usize>) -> El<'a> {
    let th = *ui.theme();
    let photo = div()
        .size(w, w)
        .child(cover(ui, url, w, w / 2.0, true))
        .child_opt(rank.map(|n| {
            div()
                .absolute()
                .left(w * 0.02)
                .bottom(w * 0.02)
                .size(28.0, 28.0)
                .circle()
                .bg(th.ink)
                .ring(3.0, 0.0, th.bg)
                .align_center()
                .justify_center()
                .child(text(n.to_string(), TextStyle::manrope(13.0, 800).color(th.bg)))
        }));
    col()
        .id(cid)
        .min_w(0.0)
        .align_center()
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(name.clone())
        .child(photo)
        .child(text(name, TextStyle::albert(14.0, 600).color(th.ink).lines(1)).margin(12.0, 0.0, 0.0, 0.0))
}

/// The mix for this part of the day, two columns wide: its first cover behind the words, three more stacked at the right.
fn wide_mix<'a>(ui: &mut Ui, cid: Id, w: f32, c: &super::home::MixCard) -> El<'a> {
    let th = *ui.theme();
    let h = w / 2.12;
    let urls: Vec<String> = c.songs.iter().filter_map(|s| s.thumbnail_url.clone()).collect();
    // drawn as a w-wide square, centred and cut to the card, so a video still's side bars stay out as on every cover
    let back = cover(ui, urls.first().map(String::as_str), w, 0.0, true)
        .absolute()
        .left(0.0)
        .top((h - w) / 2.0);
    let side = h * 0.62;
    let stacked: Vec<&String> = urls.iter().skip(1).take(3).collect();
    let mut stack = div().absolute().right(22.0).top((h - side) / 2.0).size(side, side);
    // furthest back first: shifted left and down, a little faded
    let shifts = [(-0.14, 0.08, 0.8), (-0.06, 0.03, 1.0), (0.0, 0.0, 1.0)];
    for (u, (dx, dy, alpha)) in stacked.iter().zip(&shifts[3 - stacked.len().min(3)..]) {
        stack = stack.child(
            div()
                .absolute()
                .inset(0.0)
                .translate(dx * side, dy * side)
                .opacity(*alpha)
                .child(cover(ui, Some(u.as_str()), side, 6.0, true)),
        );
    }
    let words = col()
        .absolute()
        .left(0.0)
        .bottom(0.0)
        .pad(20.0, 20.0, 20.0, 20.0)
        .child(text(
            "Right now",
            TextStyle::albert(12.0, 400).color(th.ink(0.7)).lines(1),
        ))
        .child(
            text(
                c.title.clone(),
                TextStyle::manrope(34.0, 800).color(th.ink).line_height(1.0).lines(1),
            )
            .margin(4.0, 0.0, 0.0, 0.0),
        )
        .child(
            text(
                format!("{} · {} songs", c.hours, c.songs.len()),
                TextStyle::albert(13.0, 400).color(th.ink(0.7)).lines(1),
            )
            .margin(6.0, 0.0, 0.0, 0.0),
        );
    div()
        .id(cid)
        .col_span(2)
        .w(w)
        .h(h)
        .radius(8.0)
        .clip()
        .bg(th.ink(0.06))
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(c.title.clone())
        .child(back)
        .child(
            div()
                .absolute()
                .inset(0.0)
                .gradient(180.0, &[(0.35, th.bg.with_alpha(0.0)), (1.0, th.bg.with_alpha(0.85))]),
        )
        .child(stack)
        .child(words)
}

fn keep<'a>(ui: &mut Ui, cx: &mut AppCx, page_w: f32) -> Option<El<'a>> {
    let cards = cards_now(cx.state);
    if cards.is_empty() {
        return None;
    }
    let gid = id("home.mixes");
    let n = 6;
    let w = tile_w(page_w, n, GAP);
    let mut used = 0;
    let mut items = vec![];
    for (i, c) in cards.iter().enumerate() {
        let span = if c.now { 2 } else { 1 };
        if used + span > n {
            break;
        }
        used += span;
        let cid = sub(gid, i as u64 + 1);
        if ui.clicked(cid) {
            send(cx, Msg::PlayMix(i));
        }
        items.push(if c.now {
            wide_mix(ui, cid, w * 2.0 + GAP, c)
        } else {
            card(ui, cid, w, &c.songs, c.title.clone(), c.hours.clone())
        });
    }
    Some(
        col().w_full().child(heading(ui, "Keep listening", None)).child(
            row()
                .w_full()
                .grid(&[Track::MinZeroFr(1.0); 6])
                .gap(GAP)
                .align_start()
                .children(items),
        ),
    )
}

fn recent<'a>(ui: &mut Ui, cx: &mut AppCx, page_w: f32, hero: &Song) -> Option<El<'a>> {
    let st = cx.state;
    let others: Vec<(usize, &Song)> = st
        .data
        .recent
        .iter()
        .enumerate()
        .filter(|(_, s)| s.id != hero.id)
        .take(RECENT_SHOWN)
        .collect();
    if others.is_empty() {
        return None;
    }
    let all = id("home.see_all");
    if ui.clicked(all) {
        send(cx, Msg::SeeAll);
    }
    let gid = id("home.recent");
    let w = tile_w(page_w, columns(page_w), SHELF_GAP);
    let mut items = vec![];
    for (i, s) in others {
        let cid = sub(gid, i as u64);
        if ui.clicked(cid) {
            send(cx, Msg::PlayRecent(i));
        }
        if ui.context_clicked(cid) {
            let at = ui.pointer().unwrap_or_default();
            cx.msg(AppMsg::Run(Box::new(crate::Effect::Dialog(crate::Dialog::SongMenu {
                song: s.clone(),
                extra: vec![],
                at,
            }))));
        }
        items.push(card(
            ui,
            cid,
            w,
            std::slice::from_ref(s),
            s.title.clone(),
            s.artist.clone(),
        ));
    }
    Some(
        col()
            .w_full()
            .child(heading(ui, "Recently played", Some((all, "See all"))))
            .child(shelf(ui, sub(gid, 0xffff), items)),
    )
}

fn for_you<'a>(ui: &mut Ui, cx: &mut AppCx, page_w: f32) -> Option<El<'a>> {
    let list = cx.state.data.for_you.clone().unwrap_or_default();
    if list.is_empty() {
        return None;
    }
    let gid = id("home.for_you");
    let w = tile_w(page_w, columns(page_w), SHELF_GAP);
    let mut items = vec![];
    for (i, s) in list.iter().enumerate() {
        let cid = sub(gid, i as u64 + 1);
        if ui.hovered(cid) {
            cx.for_you_touched();
        }
        if ui.clicked(cid) {
            send(cx, Msg::PlayForYou(i));
        }
        if ui.context_clicked(cid) {
            let at = ui.pointer().unwrap_or_default();
            send(cx, Msg::ForYouMenu(i, at));
        }
        items.push(card(
            ui,
            cid,
            w,
            std::slice::from_ref(s),
            s.title.clone(),
            s.artist.clone(),
        ));
    }
    Some(
        col()
            .w_full()
            .child(heading(ui, "For you", None))
            .child(shelf(ui, sub(gid, 0xffff), items)),
    )
}

/// "24 songs", "1 song" or "No songs yet".
pub fn songs_line(n: u32) -> String {
    match n {
        0 => "No songs yet".into(),
        1 => "1 song".into(),
        n => format!("{n} songs"),
    }
}

fn playlists<'a>(ui: &mut Ui, cx: &mut AppCx, page_w: f32) -> El<'a> {
    let all = id("home.playlists_all");
    if ui.clicked(all) {
        cx.nav.go(Route::Library(LibraryView::Playlists));
    }
    let n = columns(page_w);
    let w = tile_w(page_w, n, GAP);
    let gid = id("home.playlists");
    let state = cx.state;
    let mut items = vec![];
    for (i, p) in playlist_order(state).into_iter().take(n - 1).enumerate() {
        items.push(playlist_card(
            ui,
            cx,
            sub(gid, i as u64 + 1),
            p,
            w,
            songs_line(p.song_count),
        ));
    }
    items.push(new_tile(ui, cx, sub(gid, 0xffff), w, "Create playlist"));
    col()
        .w_full()
        .child(heading(ui, "Your playlists", Some((all, "See all"))))
        .child(
            row()
                .w_full()
                .grid(&vec![Track::MinZeroFr(1.0); n])
                .gap(GAP)
                .children(items),
        )
}

fn artists<'a>(ui: &mut Ui, cx: &mut AppCx, page_w: f32) -> El<'a> {
    let edit = id("home.artists_edit");
    if ui.clicked(edit) {
        cx.nav.go(Route::Artists);
    }
    let picked = cx.settings.picked_artists();
    let head = heading(ui, "Your artists", Some((edit, "Edit")));
    if picked.is_empty() {
        let pick = id("home.pick_artists");
        if ui.clicked(pick) {
            cx.nav.go(Route::Artists);
        }
        return col()
            .w_full()
            .child(head)
            .child(text_action(ui, pick, Some("plus"), "Pick artists for Home", false));
    }
    let n = if page_w >= 1400.0 { 9 } else { 7 };
    let w = tile_w(page_w, n, GAP);
    let gid = id("home.artists");
    let mut cells = vec![];
    for (i, a) in picked.into_iter().take(n).enumerate() {
        let cid = sub(gid, i as u64 + 1);
        if ui.clicked(cid) {
            send(cx, Msg::OpenArtist(a.clone()));
        }
        cells.push(person(ui, cid, w, a.thumbnail_url.as_deref(), a.name, None));
    }
    col().w_full().child(head).child(
        row()
            .w_full()
            .grid(&vec![Track::MinZeroFr(1.0); n])
            .gap(GAP)
            .children(cells),
    )
}

type Most = (Instant, Vec<(Song, u32)>);

thread_local! {
    // read from the database at most every half minute, and only while the section is shown
    static MOST: RefCell<Option<Most>> = const { RefCell::new(None) };
}

fn most_played_now(cx: &AppCx) -> Vec<(Song, u32)> {
    let fresh = MOST.with(|m| {
        m.borrow()
            .as_ref()
            .filter(|(at, _)| at.elapsed() < Duration::from_secs(30))
            .map(|(_, l)| l.clone())
    });
    fresh.unwrap_or_else(|| {
        let list = cx.db.most_played(MOST_SHOWN).unwrap_or_default();
        MOST.with(|m| *m.borrow_mut() = Some((Instant::now(), list.clone())));
        list
    })
}

fn most<'a>(ui: &mut Ui, cx: &mut AppCx, page_w: f32) -> Option<El<'a>> {
    let list = most_played_now(cx);
    if list.is_empty() {
        return None;
    }
    let songs: Vec<Song> = list.iter().map(|(s, _)| s.clone()).collect();
    let gid = id("home.most");
    let mut rows = vec![];
    for (i, (s, plays)) in list.iter().enumerate() {
        let rid = sub(gid, i as u64 + 1);
        if ui.clicked(rid) {
            send(cx, Msg::PlayMost(songs.clone(), i));
        }
        let plays = format!("{plays} {}", if *plays == 1 { "play" } else { "plays" });
        rows.push(list_row(ui, rid, Some(i + 1), s, plays, 40.0));
    }
    let n = if page_w >= 1400.0 { 3 } else { 2 };
    Some(
        col().w_full().child(heading(ui, "Most played", None)).child(
            row()
                .w_full()
                .grid(&vec![Track::MinZeroFr(1.0); n])
                .gap_xy(0.0, 56.0)
                .children(rows),
        ),
    )
}

/// One section of Home; the cards row is drawn by `home_cards`.
/// `hero` is the song Home leads with; without one, the shelves that need it stay away.
pub fn section<'a>(ui: &mut Ui, cx: &mut AppCx, s: Section, page_w: f32, hero: Option<&Song>) -> Option<El<'a>> {
    match s {
        Section::Cards => Some(super::home_cards::cards_row(ui, cx)),
        Section::Keep => keep(ui, cx, page_w),
        Section::Recent => recent(ui, cx, page_w, hero?),
        Section::ForYou => for_you(ui, cx, page_w),
        // with nothing played, a shelf of your own that is empty stays away
        Section::Playlists if hero.is_none() && playlist_order(cx.state).is_empty() => None,
        Section::Playlists => Some(playlists(ui, cx, page_w)),
        // before anything was played the cards row shows the picked artists
        Section::Artists if hero.is_none() => None,
        Section::Artists => Some(artists(ui, cx, page_w)),
        Section::Most => most(ui, cx, page_w),
        _ => super::home_discover::section(ui, cx, s, page_w),
    }
}

/// The first cover a section shows, for its bar in Edit Home.
pub fn preview(cx: &AppCx, s: Section) -> Option<String> {
    let st = cx.state;
    match s {
        Section::Cards | Section::Most => None,
        Section::Mine
        | Section::Trend
        | Section::Videos
        | Section::New
        | Section::Daily
        | Section::ForThis
        | Section::TopArtists
        | Section::Mixes
        | Section::Charts
        | Section::World
        | Section::Throwback
        | Section::Themed
        | Section::Moods => super::home_discover::preview(cx, s),
        Section::Keep => cards_now(st)
            .first()
            .and_then(|c| c.songs.first()?.thumbnail_url.clone()),
        Section::Recent => st.data.recent.first().and_then(|s| s.thumbnail_url.clone()),
        Section::ForYou => st.data.for_you.as_ref().and_then(|l| l.first()?.thumbnail_url.clone()),
        Section::Playlists => playlist_order(st).first().and_then(|p| {
            let rows = st.data.cover_rows.iter();
            rows.filter(|(id, _)| *id == p.playlist.id)
                .find_map(|(_, s)| s.thumbnail_url.clone())
        }),
        Section::Artists => cx
            .settings
            .picked_artists()
            .first()
            .and_then(|a| a.thumbnail_url.clone()),
    }
}
