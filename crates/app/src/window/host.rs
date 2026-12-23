//! The page host: window colour, cover wash, the page for the current visit with its swap, the shell around it and every open overlay.

use crate::pages::{FirstLaunch, MenuExtra, make_page, show_batch_ends};
use crate::{AppCx, Effect, Msg, Page, PlaylistOp, Route, SongMenuExtra, art_at};
use engine::{Color, Curve, El, Id, Tween, Ui, col, div, icon, id, row, sub};
use model::Song;
use std::collections::HashMap;
use std::time::Instant;

/// Where pages sit: x from the rail to the right edge, content under the frosted bar and above the corner player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageFrame {
    pub left: f32,
    pub pad_l: f32,
    pub pad_r: f32,
    pub pad_top: f32,
    pub pad_bottom: f32,
}

pub fn page_frame(_win_w: f32) -> PageFrame {
    PageFrame {
        left: 64.0,
        pad_l: 56.0,
        pad_r: 72.0,
        pad_top: 96.0,
        pad_bottom: 110.0,
    }
}

/// A page change, one page at a time so two are never drawn over each other: the old fades out, then the new one fades in as it rises.
/// Gives (out, in).
fn page_fade(reduce: bool) -> (Tween, Tween) {
    let ms = if reduce { (0, 120) } else { (70, 220) };
    (Tween::new(ms.0, Curve::Accelerate), Tween::new(ms.1, Curve::Decelerate))
}

// moved, never scaled: a scaled page measures narrower and its grids reflow
const PAGE_RISE: f32 = 14.0;

const BASE_CLEAR: Color = Color::rgba8(8, 9, 11, 0.0);
const WASH_H: f32 = 560.0;
const SOFT_WASH_H: f32 = 420.0;

/// The cover wash's three stops: `tint@.55`, `tint@.18` at 55%, base at 0. No tint: the accent.
pub fn wash_colors(tint: Option<Color>, accent: Color) -> [Color; 3] {
    let c = tint.unwrap_or(accent);
    [c.with_alpha(0.55), c.with_alpha(0.18), BASE_CLEAR]
}

fn max_width(r: &Route) -> f32 {
    if matches!(r, Route::Home | Route::NowPlaying) {
        1400.0
    } else {
        1180.0
    }
}

/// Search, Library and the song lists draw a soft ink wash instead of the cover's.
fn soft_wash(r: &Route) -> bool {
    matches!(
        r,
        Route::Search | Route::Library(_) | Route::Playlist(_) | Route::Found(_) | Route::MoodList(_)
    )
}

pub(crate) fn scroll_id(key: u64) -> Id {
    sub(id("host.page"), key)
}

struct Leaving {
    key: u64,
    route: Route,
    page: Option<Box<dyn Page>>,
    since: f32,
    /// Its visit is gone from Back: the page is dropped once it has faded.
    gone: bool,
}

struct Shown {
    key: u64,
    route: Route,
    since: f32,
    gone: bool,
}

/// What the host keeps between frames: 07's and 08's pages and the scroll place of each visit, by nav key.
#[derive(Default)]
pub struct PageHost {
    pages: HashMap<u64, Box<dyn Page>>,
    scroll: HashMap<u64, f32>,
    shown: Option<Shown>,
    leaving: Option<Leaving>,
    welcome: Option<FirstLaunch>,
}

impl PageHost {
    pub fn keep(&mut self, key: u64, page: Box<dyn Page>) {
        self.pages.insert(key, page);
    }

    pub fn set_scroll(&mut self, key: u64, y: f32) {
        self.scroll.insert(key, y);
    }

    /// Whether anything is still kept for this visit.
    pub fn holds(&self, key: u64) -> bool {
        self.pages.contains_key(&key) || self.scroll.contains_key(&key)
    }

    /// Drops what was kept for visits gone from Back; the page on screen stays until it has faded out.
    pub fn forget(&mut self, keys: &[u64]) {
        for k in keys {
            self.scroll.remove(k);
            match (&mut self.shown, &mut self.leaving) {
                (Some(s), _) if s.key == *k => s.gone = true,
                (_, Some(l)) if l.key == *k => l.gone = true,
                _ => {
                    self.pages.remove(k);
                }
            }
        }
    }

    fn settle_leaving(&mut self) {
        if let Some(l) = self.leaving.take()
            && !l.gone
            && let Some(p) = l.page
        {
            self.pages.insert(l.key, p);
        }
    }

    /// A new visit is on screen: the old one starts leaving.
    fn enter(&mut self, key: u64, route: Route, now: f32, ui: &mut Ui) {
        self.settle_leaving();
        let first = self.shown.is_none();
        if let Some(old) = self.shown.take() {
            self.leaving = Some(Leaving {
                page: self.pages.remove(&old.key),
                key: old.key,
                route: old.route,
                since: now,
                gone: old.gone,
            });
        }
        if let Some(y) = self.scroll.get(&key) {
            ui.scroll_to(scroll_id(key), *y, false);
        }
        self.shown = Some(Shown {
            key,
            route,
            // the first page shows at once
            since: if first { f32::NEG_INFINITY } else { now },
            gone: false,
        });
    }
}

/// 0..1 along `t` since `since`; asks for another frame until done.
fn progress(ui: &mut Ui, since: f32, t: Tween) -> f32 {
    let x = if t.ms == 0 {
        1.0
    } else {
        ((ui.time() - since) * 1000.0 / t.ms as f32).clamp(0.0, 1.0)
    };
    if x < 1.0 {
        ui.keep_moving();
    }
    t.curve.at(x)
}

/// One page in the page area, scrolled under its visit's own id.
/// `room` is what the side panel takes on the right; with it gone the cap grows by what it would have taken.
/// A song list scrolled down keeps its Back where it was, on a small frosted pill the songs pass under,
/// so going back never needs a scroll to the top.
/// How far the pinned Back pill has faded in, 0 to 1, for the page's own Back link.
pub const PINNED_SHOWN: &str = "list.pinned_shown";

fn pinned_back<'a>(ui: &mut Ui, cx: &mut AppCx, route: &Route, key: u64) -> Option<El<'a>> {
    let list = matches!(route, Route::Playlist(_) | Route::Found(_) | Route::MoodList(_));
    let shown = ui.flag(
        id("list.pinned_back"),
        list && ui.scroll_offset(scroll_id(key)).1 > 16.0,
        Tween::new(if cx.reduce_motion() { 0 } else { 160 }, Curve::Ease),
    );
    // the page's own Back link fades out as this fades in, so the two never show at once
    *ui.memory::<f32>(id(PINNED_SHOWN)) = if list { shown } else { 0.0 };
    if !list || shown <= 0.0 {
        return None;
    }
    let bid = id("list.back_pinned");
    if ui.clicked(bid) {
        cx.msg(crate::Msg::Nav(crate::NavMsg::Back));
    }
    let c = ui.theme().ink(if ui.hovered(bid) { 1.0 } else { 0.7 });
    let f = page_frame(0.0);
    Some(
        engine::row()
            .id(bid)
            .absolute()
            .left(f.left + f.pad_l - 12.0)
            .top(f.pad_top - 7.0)
            .z(6)
            .pad(7.0, 14.0, 7.0, 10.0)
            .radius(16.0)
            .bg(Color::rgba8(20, 22, 26, 0.86))
            .align_center()
            .gap(4.0)
            .role(engine::Role::Button)
            .label("Back")
            .cursor(engine::Cursor::Pointer)
            .group_opacity(shown)
            .child(engine::icon("back", 16.0, c))
            .child(engine::text("Back", engine::TextStyle::albert(13.0, 500).color(c))),
    )
}

fn frame_page<'a>(content: El<'a>, route: &Route, key: u64, win_w: f32, room: f32, panel_w: f32) -> El<'a> {
    let f = page_frame(win_w);
    div()
        .absolute()
        .left(f.left)
        .top(0.0)
        .right(room)
        .bottom(0.0)
        .z(3)
        .scroll_y(scroll_id(key))
        .pad(f.pad_top, f.pad_r, f.pad_bottom, f.pad_l)
        .child(
            col()
                .w_pct(1.0)
                .max_w(max_width(route) + (panel_w - room))
                .child(content),
        )
}

fn wash<'a>(ui: &mut Ui, cx: &AppCx, route: &Route) -> El<'a> {
    let th = *ui.theme();
    // a mood's page washes in its own colour, across the whole window like the cover wash
    if let Route::MoodList(name) = route
        && let Some(m) = crate::pages::mood::find(name)
    {
        let tint = engine::Color::hex(m.color);
        return div()
            .absolute()
            .top(0.0)
            .left(0.0)
            .right(0.0)
            .h(SOFT_WASH_H)
            .gradient(180.0, &[(0.0, tint.with_alpha(0.45)), (1.0, tint.with_alpha(0.0))]);
    }
    if soft_wash(route) {
        // shortcut: the mockup's radial 900×420 at 30% 0 drawn as a straight fade, until the engine has radial gradients
        return div()
            .absolute()
            .top(0.0)
            .left(0.0)
            .right(0.0)
            .h(SOFT_WASH_H)
            .gradient(180.0, &[(0.0, th.ink(0.06)), (0.7, BASE_CLEAR)]);
    }
    // the last played song's cover too, so a paused start isn't painted the accent
    let tint = cx
        .state
        .shown_song()
        .and_then(|(s, _)| s.thumbnail_url)
        .map(|u| art_at(&u, false));
    let tint = crate::covers::held_tint(ui, id("host.tint"), tint.as_deref());
    let ms = if cx.reduce_motion() { 0 } else { 600 };
    let c = ui.anim_color(id("host.wash"), tint.unwrap_or(th.accent), Tween::new(ms, Curve::Ease));
    let [a, b, z] = wash_colors(Some(c), th.accent);
    div()
        .absolute()
        .top(0.0)
        .left(0.0)
        .right(0.0)
        .h(WASH_H)
        .gradient(180.0, &[(0.0, a), (0.55, b), (1.0, z)])
}

/// The whole window, back to front.
pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx<'a, '_>) -> El<'a> {
    cx.bottom_inset = 110.0;
    show_batch_ends(cx);
    toasts(ui, cx);
    if cx.state.ui.mini {
        cx.overlays.page_left();
        return super::mini::view(ui, cx);
    }
    let root = div().w_pct(1.0).h_pct(1.0).bg(ui.theme().bg);
    let Some(host) = cx.host.take() else { return root };
    let win_w = cx.win.as_ref().map_or(1280.0, |w| w.size().0);

    if FirstLaunch::is_fresh(cx) {
        let welcome = host.welcome.get_or_insert_with(FirstLaunch::new).view(ui, cx);
        let bar = super::title_bar::view(ui, cx);
        crate::host::draw_overlays(ui, cx);
        return root.child(welcome).child(bar);
    }

    let (key, route, now) = (cx.state.nav.key(), cx.state.nav.current().clone(), ui.time());
    if host.shown.as_ref().map(|s| s.key) != Some(key) {
        host.enter(key, route.clone(), now, ui);
        cx.overlays.page_left();
    }
    let reduce = cx.reduce_motion();
    let (out, fade_in) = page_fade(reduce);
    let exit = host.leaving.as_ref().map(|l| progress(ui, l.since, out));
    if exit.is_some_and(|x| x >= 1.0) {
        host.settle_leaving();
    }
    let since = host.shown.as_ref().map_or(now, |s| s.since);
    let enter = progress(ui, since + out.ms as f32 / 1000.0, fade_in);
    host.scroll.insert(key, ui.scroll_offset(scroll_id(key)).1);

    let room = crate::pages::side_panel::room(ui, cx);
    let panel_w = crate::pages::side_panel::panel_width(win_w);
    let wash = wash(ui, cx, &route);
    if !host.pages.contains_key(&key)
        && let Some(p) = make_page(&route, cx)
    {
        host.pages.insert(key, p);
    }
    let PageHost { pages, leaving, .. } = host;
    let old = leaving.as_mut().map(|l| {
        // 06's own pages draw with their tasks; 07's come from make_page
        let content = l.page.as_mut().map_or_else(div, |p| p.view(ui, cx));
        frame_page(content, &l.route, l.key, win_w, room, panel_w).group_opacity(1.0 - exit.unwrap_or(1.0))
    });
    // before the page, so its Back link reads this frame's fade
    let list_back = pinned_back(ui, cx, &route, key);
    let content = pages.get_mut(&key).map_or_else(div, |p| p.view(ui, cx));
    let page = frame_page(content, &route, key, win_w, room, panel_w)
        // never quite 0: a transparent page isn't measured, and its grids would jump on the first frame seen
        .group_opacity(enter.max(0.002))
        .translate(0.0, if reduce { 0.0 } else { (1.0 - enter) * PAGE_RISE });

    // side panel, corner player, select bar and the shortcut list join this stack with their tasks
    let on_np = route == Route::NowPlaying;
    let np = on_np.then(|| crate::pages::now_playing::view(ui, cx));
    let np_back = on_np.then(|| crate::pages::now_playing::back(ui, cx));
    let side = crate::pages::side_panel::view(ui, cx);
    let bar = super::title_bar::view(ui, cx);
    let rail = super::rail::view(ui, cx);
    let corner = super::corner::view(ui, cx);
    crate::pages::now_playing::close_menus_on_song_change(ui, cx);
    crate::host::draw_overlays(ui, cx);
    if cx.state.ui.keys_shown && !cx.overlays.asks_removal() {
        crate::keys::draw_keys(ui, cx);
    }
    if cx.state.ui.space_tip {
        crate::keys::draw_tip(ui, cx);
    }
    crate::keys::handle(ui, cx);
    let swipe = swipe_bubble(ui, cx);
    root.child(wash)
        .child_opt(old)
        .child(page)
        .child_opt(np)
        .child(side)
        .child(bar)
        .child_opt(np_back)
        .child_opt(list_back)
        .child(rail)
        .child(corner)
        .child_opt(swipe)
}

/// The arrow that follows a back or forward swipe in from its edge, filled once lifting the fingers will turn the page.
fn swipe_bubble<'a>(ui: &mut Ui, cx: &AppCx) -> Option<El<'a>> {
    let (forward, p) = ui.pan_progress()?;
    let nav = &cx.state.nav;
    let possible = if forward {
        nav.can_forward()
    } else {
        nav.previous().is_some()
    };
    if !possible || cx.overlays.is_open() {
        return None;
    }
    let th = *ui.theme();
    let armed = p >= 1.0;
    let (glyph, side) = if forward { ("chevron", -1.0) } else { ("back", 1.0) };
    let bubble = row()
        .size(48.0, 48.0)
        .justify_center()
        .align_center()
        .circle()
        .bg(if armed { th.accent } else { th.ink(0.18) })
        .child(icon(glyph, 22.0, if armed { th.bg } else { th.ink }))
        .group_opacity(0.35 + 0.65 * p)
        .translate(side * 40.0 * (p - 1.0), 0.0);
    let slot = col().absolute().top(0.0).bottom(0.0).justify_center().z(10);
    let slot = if forward { slot.right(16.0) } else { slot.left(16.0) };
    Some(slot.child(bubble))
}

/// Once a frame: ends toasts whose time is up and hands the current one (or the player's notice) to the engine.
fn toasts(ui: &mut Ui, cx: &mut AppCx) {
    let mut t = std::mem::take(&mut *cx.toasts);
    t.tick(Instant::now(), cx);
    let notice = cx.state.detail.notice.as_deref();
    let _ = t.view(ui, cx, notice);
    // a toast shown while these ran (an Undo that shows another) wins over the old one
    if cx.toasts.current().is_none() {
        *cx.toasts = t;
    }
}

/// A song menu row the page asked for.
pub fn menu_extra(e: SongMenuExtra, song: &Song) -> MenuExtra {
    let sid = song.id.clone();
    match e {
        SongMenuExtra::RemoveFromPlaylist(pid) => MenuExtra {
            label: "Remove from this playlist".into(),
            danger: false,
            run: Box::new(move |cx: &mut AppCx| {
                cx.msg(Msg::Run(Box::new(Effect::Playlist(PlaylistOp::RemoveSong(pid, sid)))))
            }),
        },
        SongMenuExtra::NotThisSong => MenuExtra {
            label: "Not this song".into(),
            danger: false,
            run: Box::new(move |cx: &mut AppCx| cx.msg(Msg::Run(Box::new(Effect::NotSuggested(sid))))),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Blank;

    impl Page for Blank {
        fn view<'a>(&'a mut self, _ui: &mut Ui, _cx: &mut AppCx) -> El<'a> {
            div()
        }
    }

    #[test]
    fn leaving_page_comes_back_or_goes() {
        let mut ui = engine::testing::ui_only();
        let mut h = PageHost::default();
        h.enter(1, Route::Settings, 0.0, &mut ui);
        h.keep(1, Box::new(Blank));
        // deeper: 1 fades out, then is kept again for Back
        h.enter(2, Route::Radio, 1.0, &mut ui);
        h.keep(2, Box::new(Blank));
        assert!(h.leaving.as_ref().is_some_and(|l| l.key == 1 && l.page.is_some()));
        // Back before the fade ends: 1 is back, 2 leaves and is dropped once faded
        h.forget(&[2]);
        h.enter(1, Route::Settings, 1.1, &mut ui);
        assert!(h.pages.contains_key(&1));
        assert!(h.leaving.as_ref().is_some_and(|l| l.key == 2 && l.gone));
        h.settle_leaving();
        assert!(!h.holds(2));
        assert!(h.holds(1));
    }
}
