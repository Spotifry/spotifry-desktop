//! The playlist page (mockup `lists.html`: playlist, playlist menu, edit order, picking, empty) and the lines and sizes
//! the other song-list pages share.

use super::grid_zoom::{Geo, GridZoom};
use super::library::{mosaic, play_from};
use crate::widgets::cover;
use crate::widgets::{SongRowArgs, lift_row, select_bar, select_line, song_row, text_action, tile_text};
use crate::window::host::scroll_id;
use crate::{
    AppCx, AppState, Dialog, Effect, Load, LoadKey, LoadValue, Msg as AppMsg, NavMsg, Overlay, Page, PicksMsg,
    PlaylistOp, Pref, Route, Services, SongMenuExtra, back_title, save_many_plan,
};
use engine::widgets::{FieldOpts, Tone, menu_divider, menu_item, menu_panel, text_field};
use engine::{
    Anchor, Cursor, El, Id, Role, Side, TextStyle, Ui, VirtualList, col, div, icon, id, row, spacer, sub, text,
};
use model::{PlaylistId, Song, SongId};
use rand::seq::SliceRandom;
use sources::{ArtistPage, PageContent, PageLink, SearchType};
use store::PlaylistOrder;

const ROW_H: f32 = 60.0;
const ART: f32 = 232.0;
const TILE_MIN: f32 = 60.0;
const TILE_MAX: f32 = 320.0;
/// Tile width change for one wheel notch (48 px of wheel).
const TILE_STEP: f32 = 20.0;
const TILE_GAP: f32 = 18.0;
/// How long the old cover file is kept for Undo.
const UNDO_WAIT: std::time::Duration = std::time::Duration::from_secs(8);

#[derive(Clone, Debug, PartialEq)]
pub struct ListState {
    pub edit: bool,
    pub order: PlaylistOrder,
    /// The ids as they were before "Mix up your order"; gone when the page is left.
    pub undo_mix: Option<Vec<SongId>>,
    /// The artist and album pages' "Show all".
    pub show_all: bool,
}

impl Default for ListState {
    fn default() -> Self {
        Self {
            edit: false,
            order: PlaylistOrder::Custom,
            undo_mix: None,
            show_all: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    PlayAll,
    Shuffle,
    SaveAll,
    Rename,
    ChangeCover,
    EditOrder(bool),
    MixUp,
    UndoMix,
    SaveCopyAll,
    Share,
    Delete,
    Order(PlaylistOrder),
    Dropped {
        from: usize,
        to: usize,
    },
    Play(usize),
    /// The List / Grid switch.
    SetGrid(bool),
    /// Shift + wheel on the grid: tile width change in px.
    Zoom(f32),
    Menu(usize, (f32, f32)),
    Retry,
    ShowAll,
    /// The album, single and found playlist pages.
    SaveAsPlaylist,
    OpenArtist,
    GoArtist,
    /// The artist page: a card opens its page.
    Open(PageLink),
    /// The artist page: a video card plays that video.
    PlayOne(Song),
    /// The page opened: the order kept for this playlist. Ruling: not in the plan's list, `update` can't read the store.
    Enter(PlaylistOrder),
}

/// The grid's tile width after a zoom of `by` px, kept between the smallest and largest tile.
pub fn zoom_tile(w: f32, by: f32) -> f32 {
    (w + by).clamp(TILE_MIN, TILE_MAX)
}

/// Custom keeps the stored order, Recent is it reversed (newest added last), the others sort ignoring case.
pub fn sort_playlist(songs: &[Song], order: PlaylistOrder) -> Vec<Song> {
    let mut v = songs.to_vec();
    if order == PlaylistOrder::Recent {
        v.reverse();
        return v;
    }
    order.arrange(v)
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// "1 hr 0 min" from an hour up, else "41 min".
pub fn total_time(ms: u64) -> String {
    let min = ms / 60_000;
    if min >= 60 {
        format!("{} hr {} min", min / 60, min % 60)
    } else {
        format!("{min} min")
    }
}

/// "Frank Ocean · 17 songs · 1 hr 0 min"; without the maker, "17 songs · 1 hr 0 min".
pub fn by_line(kind_by: Option<&str>, count: usize, total_ms: u64) -> String {
    let mut parts: Vec<String> = kind_by.map(str::to_string).into_iter().collect();
    parts.push(plural(count, "song", "songs"));
    parts.push(total_time(total_ms));
    parts.join(" · ")
}

/// "17 songs · 6 saved · 2 on this computer"; the parts that are zero are left out.
pub fn count_line(n: usize, saved: usize, local: usize) -> String {
    let mut s = plural(n, "song", "songs");
    if saved > 0 {
        s += &format!(" · {saved} saved");
    }
    if local > 0 {
        s += &format!(" · {local} on this computer");
    }
    s
}

pub fn hero_title_size(name: &str) -> f32 {
    if name.chars().count() > 24 { 40.0 } else { 54.0 }
}

fn current(state: &AppState) -> Option<(PlaylistId, String)> {
    let Route::Playlist(id) = state.nav.current() else {
        return None;
    };
    let p = state.data.playlists.iter().find(|p| p.playlist.id == *id)?;
    Some((*id, p.playlist.name.clone()))
}

/// The playlist's songs in its stored order.
fn stored(state: &AppState, id: PlaylistId) -> Vec<Song> {
    let rows = state.data.cover_rows.iter();
    rows.filter(|(p, _)| *p == id).map(|(_, s)| s.clone()).collect()
}

fn ids(songs: &[Song]) -> Vec<SongId> {
    songs.iter().map(|s| s.id.clone()).collect()
}

pub(crate) fn update(state: &mut AppState, m: Msg) -> Vec<Effect> {
    if let Route::Found(link) = state.nav.current() {
        let link = link.clone();
        return found_update(state, &link, m);
    }
    let Some((pid, name)) = current(state) else {
        return vec![];
    };
    let order = state.pages.list.order;
    let shown = |state: &AppState| sort_playlist(&stored(state, pid), state.pages.list.order);
    let dialog = |d| vec![Effect::Dialog(d)];
    match m {
        Msg::PlayAll => return play_from(shown(state), 0, false, &name),
        Msg::Shuffle => return play_from(shown(state), 0, true, &name),
        Msg::Play(i) => return play_from(shown(state), i, false, &name),
        Msg::SaveAll | Msg::SaveCopyAll => {
            let songs = shown(state);
            let export = m == Msg::SaveCopyAll;
            return if songs.is_empty() {
                vec![]
            } else {
                vec![Effect::SaveMany {
                    songs,
                    export,
                    then: None,
                }]
            };
        }
        Msg::Rename => return dialog(Dialog::RenamePlaylist(pid, name)),
        Msg::ChangeCover => return dialog(Dialog::ChangeCover(pid)),
        Msg::Share => {
            return dialog(Dialog::Share(crate::pages::ShareTarget::playlist(&name, shown(state))));
        }
        Msg::Delete => return dialog(Dialog::DeletePlaylist(pid)),
        Msg::EditOrder(on) => {
            state.pages.list.edit = on && order == PlaylistOrder::Custom && !state.ui.picks.active;
        }
        Msg::MixUp => {
            let old = ids(&stored(state, pid));
            if old.len() < 2 {
                return vec![];
            }
            let mut mixed = old.clone();
            mixed.shuffle(&mut rand::rng());
            let st = &mut state.pages.list;
            (st.undo_mix, st.order, st.edit) = (Some(old), PlaylistOrder::Custom, false);
            state.ui.picks.leave();
            return vec![
                Effect::Playlist(PlaylistOp::SetOrder(pid, mixed)),
                Effect::Pref(Pref::PlaylistOrder(pid, PlaylistOrder::Custom)),
            ];
        }
        Msg::UndoMix => {
            let old = state.pages.list.undo_mix.take();
            return old
                .map(|old| Effect::Playlist(PlaylistOp::SetOrder(pid, old)))
                .into_iter()
                .collect();
        }
        Msg::Order(o) => {
            let st = &mut state.pages.list;
            (st.order, st.edit) = (o, false);
            // the ticks are places in the list, which just moved
            state.ui.picks.leave();
            return vec![Effect::Pref(Pref::PlaylistOrder(pid, o))];
        }
        Msg::Dropped { from, to } => {
            let mut all = ids(&stored(state, pid));
            let st = &state.pages.list;
            if !st.edit || order != PlaylistOrder::Custom || state.ui.picks.active {
                return vec![];
            }
            if from == to || from >= all.len() || to >= all.len() {
                return vec![];
            }
            let moved = all.remove(from);
            all.insert(to, moved);
            return vec![Effect::Playlist(PlaylistOp::SetOrder(pid, all))];
        }
        Msg::Menu(i, at) => {
            return shown(state)
                .into_iter()
                .nth(i)
                .map(|song| {
                    Effect::Dialog(Dialog::SongMenu {
                        song,
                        extra: vec![SongMenuExtra::RemoveFromPlaylist(pid)],
                        at,
                    })
                })
                .into_iter()
                .collect();
        }
        Msg::SetGrid(on) => {
            state.ui.playlist_grid = on;
            return vec![Effect::Pref(Pref::PlaylistGrid(on))];
        }
        Msg::Zoom(by) => {
            let w = zoom_tile(state.ui.grid_tile, by);
            if w == state.ui.grid_tile {
                return vec![];
            }
            state.ui.grid_tile = w;
            return vec![Effect::Pref(Pref::GridTile(w.round() as i32))];
        }
        Msg::ShowAll => state.pages.list.show_all = true,
        Msg::SaveAsPlaylist | Msg::OpenArtist | Msg::GoArtist | Msg::Open(_) | Msg::PlayOne(_) => {}
        Msg::Retry => {}
        Msg::Enter(o) => {
            state.pages.list = ListState {
                order: o,
                ..Default::default()
            }
        }
    }
    vec![]
}

/// Database work for `Effect::Playlist` and the order pref; the answers come back through the watchers.
pub(crate) fn run_playlist(s: &Services, op: PlaylistOp) {
    if let PlaylistOp::SetCover { id, file, undo_of } = op {
        return run_cover(s, id, file, undo_of);
    }
    let (store, post) = (s.store.clone(), s.post.clone());
    s.rt.spawn_blocking(move || {
        let (db, now) = (&store.db, jiff::Timestamp::now().as_millisecond());
        let done = match op {
            PlaylistOp::Create { name, open } => db.create_playlist(&name, now).map(|id| {
                if open {
                    post.send(AppMsg::Nav(NavMsg::Go(Route::Playlist(id))));
                }
            }),
            PlaylistOp::Rename(id, name) => db.rename_playlist(id, &name),
            PlaylistOp::Delete(id) => {
                let cover = db.cover_of(id).ok().flatten();
                let r = db.delete_playlist(id);
                store.covers.delete(cover.as_deref());
                r
            }
            PlaylistOp::SetOrder(id, order) => db.set_playlist_order(id, &order),
            PlaylistOp::MixUp(id) => db.playlist_songs(id).and_then(|songs| {
                let mut order = ids(&songs);
                order.shuffle(&mut rand::rng());
                db.set_playlist_order(id, &order)
            }),
            PlaylistOp::RemoveSong(id, song) => db.remove_from_playlist(id, &song.0),
            PlaylistOp::SaveAs { name, songs } => db.create_playlist(&name, now).and_then(|id| {
                songs.iter().try_for_each(|s| {
                    db.upsert_song(s)?;
                    db.add_to_playlist(id, &s.id.0, now)
                })?;
                post.send(AppMsg::Nav(NavMsg::Go(Route::Playlist(id))));
                Ok(())
            }),
            PlaylistOp::SetCover { .. } => Ok(()),
        };
        if let Err(e) = done {
            log::warn!("playlist change failed: {e}");
        }
    });
}

/// A new cover (`file`), or the default one (`None`). The old file stays 8 s for Undo; Undo itself (`undo_of`) drops the
/// file it replaces at once.
fn run_cover(s: &Services, id: PlaylistId, file: Option<String>, undo_of: Option<String>) {
    let (store, post, rt) = (s.store.clone(), s.post.clone(), s.rt.clone());
    s.rt.spawn_blocking(move || {
        let old = store.db.cover_of(id).ok().flatten();
        if store.db.set_cover(id, file.as_deref()).is_err() {
            return post.send(toast("Couldn't save that cover", None));
        }
        if let Some(gone) = undo_of {
            return store.covers.delete(Some(&gone));
        }
        let text = if file.is_some() {
            "Cover changed"
        } else {
            "Back to the default cover"
        };
        let undo = PlaylistOp::SetCover {
            id,
            file: old.clone(),
            undo_of: file.clone(),
        };
        post.send(toast(text, Some(undo)));
        if old != file {
            rt.spawn(async move {
                tokio::time::sleep(UNDO_WAIT).await;
                // gone only when Undo did not bring it back
                let (db, covers) = (store.db.clone(), store.covers.clone());
                let _ = tokio::task::spawn_blocking(move || {
                    if db.cover_of(id).ok().flatten() != old {
                        covers.delete(old.as_deref());
                    }
                })
                .await;
            });
        }
    });
}

fn toast(text: &str, undo: Option<PlaylistOp>) -> AppMsg {
    let action = undo.map(|op| {
        (
            "Undo".to_string(),
            Box::new(AppMsg::Run(Box::new(Effect::Playlist(op)))),
        )
    });
    AppMsg::Run(Box::new(Effect::Toast {
        text: text.into(),
        action,
    }))
}

struct Item {
    icon: Option<&'static str>,
    label: &'static str,
    tone: Tone,
    msg: AppMsg,
    rule_before: bool,
}

fn item(icon: &'static str, label: &'static str, msg: Msg) -> Item {
    Item {
        icon: Some(icon),
        label,
        tone: Tone::Plain,
        msg: AppMsg::List(msg),
        rule_before: false,
    }
}

/// A small menu opened at a point (the playlist's More and the order picker).
struct Pop {
    key: &'static str,
    at: (f32, f32),
    width: f32,
    items: Vec<Item>,
}

impl Overlay for Pop {
    fn view(&mut self, ui: &mut Ui, cx: &mut AppCx) -> Option<engine::Overlay> {
        let oid = id(self.key);
        for (n, it) in self.items.iter().enumerate() {
            if ui.clicked(sub(oid, n as u64 + 1)) {
                cx.msg(it.msg.clone());
                return None;
            }
        }
        if ui.dismissed(oid) {
            return None;
        }
        let mut els = vec![];
        for (n, it) in self.items.iter().enumerate() {
            if it.rule_before {
                els.push(menu_divider());
            }
            els.push(menu_item(ui, sub(oid, n as u64 + 1), it.icon, it.label, None, it.tone));
        }
        Some(engine::Overlay {
            id: oid,
            anchor: Anchor::Point(self.at.0, self.at.1),
            modal: true,
            veil: false,
            el: menu_panel(ui, sub(oid, 0), self.width, els),
        })
    }
}

fn more_menu(at: (f32, f32), many: bool) -> Pop {
    let mut items = vec![
        item("edit", "Rename", Msg::Rename),
        item("picture", "Change cover", Msg::ChangeCover),
        item("list", "Edit order", Msg::EditOrder(true)),
    ];
    if many {
        items.push(item("shuffle", "Mix up your order", Msg::MixUp));
    }
    let mut copy = item("folder", "Save and copy all to Music folder", Msg::SaveCopyAll);
    copy.rule_before = true;
    items.extend([copy, item("share", "Share", Msg::Share)]);
    items.push(Item {
        icon: None,
        label: "Delete playlist",
        tone: Tone::Danger,
        msg: AppMsg::List(Msg::Delete),
        rule_before: true,
    });
    Pop {
        key: "playlist.more_menu",
        at,
        width: 270.0,
        items,
    }
}

fn order_menu(at: (f32, f32), now: PlaylistOrder) -> Pop {
    let items = [
        PlaylistOrder::Custom,
        PlaylistOrder::Recent,
        PlaylistOrder::Title,
        PlaylistOrder::Artist,
    ]
    .map(|o| Item {
        icon: None,
        label: o.label(),
        tone: if o == now { Tone::Accent } else { Tone::Plain },
        msg: AppMsg::List(Msg::Order(o)),
        rule_before: false,
    });
    Pop {
        key: "playlist.order_menu",
        at,
        width: 200.0,
        items: items.into(),
    }
}

pub struct PlaylistPage {
    id: PlaylistId,
    /// The order kept for this playlist, handed to the state on the first frame.
    kept: PlaylistOrder,
    entered: bool,
    rows: Vec<Song>,
    sig: Option<u64>,
    /// The title of the page Back returns to.
    back_tip: String,
    /// What the search box holds, and the places in `rows` that match it.
    query: String,
    matches: Vec<usize>,
}

/// The places of the songs whose title or artist holds `query`, whatever the case.
pub fn matching(songs: &[Song], query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    let holds = |s: &Song| s.title.to_lowercase().contains(&q) || s.artist.to_lowercase().contains(&q);
    (0..songs.len()).filter(|&i| holds(&songs[i])).collect()
}

/// The pill that narrows the list; Esc empties it.
fn search_box<'a>(ui: &mut Ui, query: &mut String, hint: &str) -> El<'a> {
    let th = *ui.theme();
    let fid = id("playlist.search");
    let opts = FieldOpts {
        placeholder: hint,
        style: TextStyle::albert(13.0, 500).color(th.ink),
        ..Default::default()
    };
    let (field, out) = text_field(ui, fid, query, opts);
    if out.cancelled {
        query.clear();
    }
    row()
        .w(260.0)
        .h(34.0)
        .no_shrink()
        .gap(10.0)
        .align_center()
        .pad(0.0, 14.0, 0.0, 14.0)
        .radius(17.0)
        .bg(th.ink(0.07))
        .child(icon("search", 14.0, th.ink(0.5)).no_shrink())
        .child(div().grow(1.0).min_w(0.0).child(field))
}

impl PlaylistPage {
    pub fn new(id: PlaylistId, cx: &AppCx) -> Self {
        Self {
            id,
            kept: cx.store.orders.get(id),
            entered: false,
            rows: vec![],
            sig: None,
            back_tip: String::new(),
            query: String::new(),
            matches: Vec::new(),
        }
    }

    /// Sorts again only when the songs or the order changed.
    fn refresh(&mut self, state: &AppState) {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let order = state.pages.list.order;
        (order as u8).hash(&mut h);
        let mine = state.data.cover_rows.iter().filter(|(p, _)| *p == self.id);
        mine.for_each(|(_, s)| s.id.hash(&mut h));
        let sig = h.finish();
        if self.sig != Some(sig) {
            self.sig = Some(sig);
            self.rows = sort_playlist(&stored(state, self.id), order);
        }
    }
}

fn kicker<'a>(ui: &Ui, word: &str) -> El<'a> {
    text(
        word.to_uppercase(),
        TextStyle::albert(12.0, 700).color(ui.theme().ink(0.55)).tracking(0.1),
    )
}

pub(crate) fn back_link<'a>(ui: &mut Ui, cx: &mut AppCx, tip: &'a str) -> El<'a> {
    let bid = id("playlist.back");
    if ui.clicked(bid) {
        cx.msg(AppMsg::Nav(NavMsg::Back));
    }
    let c = ui.theme().ink(if ui.hovered(bid) { 1.0 } else { 0.55 });
    let pinned = *ui.memory::<f32>(id(crate::window::host::PINNED_SHOWN));
    row()
        .id(bid)
        .self_start()
        .group_opacity(1.0 - pinned)
        .align_center()
        .gap(4.0)
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label("Back")
        .tooltip(tip, None, Side::Bottom)
        .child(icon("back", 16.0, c))
        .child(text("Back", TextStyle::albert(13.0, 500).color(c)))
}

fn play_pill<'a>(ui: &mut Ui, cx: &mut AppCx, any: bool) -> El<'a> {
    let th = *ui.theme();
    let pid = id("playlist.play");
    if any && ui.clicked(pid) {
        cx.msg(AppMsg::List(Msg::PlayAll));
    }
    let lit = ui.hovered(pid);
    row()
        .id(pid)
        .h(40.0)
        .pad(0.0, 22.0, 0.0, 18.0)
        .gap(8.0)
        .align_center()
        .no_shrink()
        .radius(20.0)
        .bg(th.accent.with_alpha(if lit { 0.9 } else { 1.0 }))
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label("Play all")
        .child(icon("play", 17.0, th.on_accent))
        .child(text(
            "Play all",
            TextStyle::albert(14.0, 700).color(th.on_accent).lines(1),
        ))
}

fn actions<'a>(ui: &mut Ui, cx: &mut AppCx, rows: &[Song]) -> El<'a> {
    let th = *ui.theme();
    let st = cx.state;
    let mut bar = row().align_center().gap(22.0).margin(24.0, 0.0, 0.0, 0.0);
    if !rows.is_empty() {
        let (shuffle, save) = (id("playlist.shuffle"), id("playlist.save"));
        let (fresh, _) = save_many_plan(rows, &st.data.saved_ids);
        if ui.clicked(shuffle) {
            cx.msg(AppMsg::List(Msg::Shuffle));
        }
        if !fresh.is_empty() && ui.clicked(save) {
            cx.msg(AppMsg::List(Msg::SaveAll));
        }
        bar = bar.child(play_pill(ui, cx, true));
        bar = bar.child(text_action(ui, shuffle, Some("shuffle"), "Shuffle", false));
        if fresh.is_empty() {
            bar = bar.child(text(
                "All saved",
                TextStyle::albert(14.0, 600).color(th.ink(0.4)).lines(1),
            ));
        } else {
            let label = format!("Save {}", plural(fresh.len(), "song", "songs"));
            bar = bar.child(
                row()
                    .id(save)
                    .gap(8.0)
                    .align_center()
                    .no_shrink()
                    .cursor(Cursor::Pointer)
                    .role(Role::Button)
                    .label(label.clone())
                    .child(icon("download", 17.0, th.ink(if ui.hovered(save) { 1.0 } else { 0.7 })))
                    .child(text(
                        label,
                        TextStyle::albert(14.0, 600)
                            .color(th.ink(if ui.hovered(save) { 1.0 } else { 0.7 }))
                            .lines(1),
                    )),
            );
        }
    }
    let more = id("playlist.more");
    if ui.clicked(more) {
        let pointer = ui.pointer().unwrap_or_default();
        let at = ui.rect(more).map_or(pointer, |b| (b.x, b.y + b.h));
        cx.overlays.open(Box::new(more_menu(at, rows.len() > 1)));
    }
    let undo = id("playlist.undo_mix");
    if st.pages.list.undo_mix.is_some() && ui.clicked(undo) {
        cx.msg(AppMsg::List(Msg::UndoMix));
    }
    bar = bar.child(
        row()
            .id(more)
            .size(32.0, 32.0)
            .no_shrink()
            .radius(16.0)
            .border(1.0, th.ink(if ui.hovered(more) { 0.35 } else { 0.18 }))
            .justify_center()
            .align_center()
            .cursor(Cursor::Pointer)
            .role(Role::Button)
            .label("More")
            .child(icon("more", 18.0, th.ink)),
    );
    if st.pages.list.undo_mix.is_some() {
        bar = bar.child(
            text("Undo", TextStyle::albert(14.0, 600).color(th.accent).lines(1))
                .id(undo)
                .cursor(Cursor::Pointer)
                .role(Role::Button)
                .label("Undo"),
        );
    }
    bar
}

/// The line above the songs: the count and the order menu, or the edit-order hint, or the picking controls.
fn song_line<'a>(ui: &mut Ui, cx: &mut AppCx, rows: &[Song], search: Option<El<'a>>, found: Option<usize>) -> El<'a> {
    let th = *ui.theme();
    let st = cx.state;
    if st.ui.picks.active {
        return select_line::view(ui, cx, rows, "");
    }
    let hint = TextStyle::albert(13.0, 400).color(th.ink(0.45));
    let shell = row().w_full().align_center().gap(16.0).pad(0.0, 0.0, 10.0, 0.0);
    let line = if st.pages.list.edit {
        let done = id("playlist.done");
        if ui.clicked(done) {
            cx.msg(AppMsg::List(Msg::EditOrder(false)));
        }
        shell
            .child(text("Drag a song by its handle to move it.", hint))
            .child(spacer())
            .child(
                text("Done", TextStyle::albert(13.0, 600).color(th.accent).lines(1))
                    .id(done)
                    .cursor(Cursor::Pointer)
                    .role(Role::Button)
                    .label("Done"),
            )
    } else {
        let saved = rows.iter().filter(|s| st.data.saved_ids.contains(&s.id)).count();
        let local = rows.iter().filter(|s| s.id.is_local()).count();
        let (menu, start) = (id("playlist.order"), id("select.start"));
        if ui.clicked(menu) {
            let pointer = ui.pointer().unwrap_or_default();
            let at = ui.rect(menu).map_or(pointer, |b| (b.x, b.y + b.h));
            cx.overlays.open(Box::new(order_menu(at, st.pages.list.order)));
        }
        if ui.clicked(start) {
            cx.msg(AppMsg::Picks(PicksMsg::Start));
        }
        let word = |ui: &Ui, i: Id, s: String| {
            let lit = ui.hovered(i);
            text(
                s.clone(),
                TextStyle::albert(13.0, 600)
                    .color(th.ink(if lit { 1.0 } else { 0.6 }))
                    .lines(1),
            )
            .id(i)
            .cursor(Cursor::Pointer)
            .role(Role::Button)
            .label(s)
        };
        let order = word(ui, menu, format!("{} ▾", st.pages.list.order.label()));
        let select = word(ui, start, "Select songs".into());
        let count = match found {
            Some(n) => format!("{n} of {} songs", rows.len()),
            None => count_line(rows.len(), saved, local),
        };
        shell
            .child(text(count, hint))
            .child(spacer())
            .child_opt(search)
            .child(order)
            .child(select)
            .child(view_switch(ui, cx))
    };
    col().w_full().child(line).child(div().w_full().h(1.0).bg(th.ink(0.08)))
}

/// The List and Grid buttons.
fn view_switch<'a>(ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
    let th = *ui.theme();
    let grid = cx.state.ui.playlist_grid;
    let mut bar = row().gap(2.0).align_center();
    for (on, name, label) in [(false, "rows", "List"), (true, "grid", "Grid")] {
        let b = id(if on { "playlist.view.grid" } else { "playlist.view.list" });
        if ui.clicked(b) && grid != on {
            cx.msg(AppMsg::List(Msg::SetGrid(on)));
        }
        let lit = grid == on;
        bar = bar.child(
            row()
                .id(b)
                .size(28.0, 28.0)
                .no_shrink()
                .radius(7.0)
                .justify_center()
                .align_center()
                .bg(if lit { th.ink(0.1) } else { engine::Color::TRANSPARENT })
                .cursor(Cursor::Pointer)
                .role(Role::Button)
                .label(label)
                .child(icon(name, 16.0, th.ink(if lit || ui.hovered(b) { 1.0 } else { 0.55 }))),
        );
    }
    bar
}

/// What a click on a row or tile asks for.
fn answer(cx: &mut AppCx, i: usize, r: crate::widgets::RowResponse) {
    if r.play {
        cx.msg(AppMsg::List(Msg::Play(i)));
    }
    match r.pick {
        Some(false) => cx.msg(AppMsg::Picks(PicksMsg::Toggle(i))),
        Some(true) => cx.msg(AppMsg::Picks(PicksMsg::Range(i))),
        None => {}
    }
    if let Some(at) = r.menu {
        cx.msg(AppMsg::List(Msg::Menu(i, at)));
    }
}

fn song_rows<'a>(
    ui: &mut Ui,
    cx: &mut AppCx,
    rows: &'a [Song],
    shown: Option<&'a [usize]>,
    with_cover: bool,
) -> El<'a> {
    let count = shown.map_or(rows.len(), <[usize]>::len);
    let st = cx.state;
    let (now, playing) = (st.player.current().map(|s| s.id.clone()), st.player.playing);
    let list_id = scroll_id(st.nav.key());
    let picking = st.ui.picks.active;
    let editing = st.pages.list.edit && !picking;
    // the handle of row k is the row's sub-id 3 (song_row's HANDLE)
    let grip = |k: usize| sub(sub(id("playlist.row"), k as u64), 3);
    let drag = editing.then(|| ui.reorder(list_id, rows.len(), ROW_H, grip));
    if let Some((from, to)) = drag.as_ref().and_then(|d| d.dropped) {
        cx.msg(AppMsg::List(Msg::Dropped { from, to }));
    }
    let grid = st.ui.playlist_grid && !editing;
    let grid_id = id("playlist.grid");
    // the tiles fill the width as last drawn: as many as fit at the chosen width, stretched to use the rest
    let avail = ui.rect(grid_id).map_or(1000.0, |r| r.w);
    let columns = if grid {
        (((avail + TILE_GAP) / (st.ui.grid_tile + TILE_GAP)).floor() as usize).max(1)
    } else {
        1
    };
    let tile_w = (avail - TILE_GAP * (columns - 1) as f32) / columns as f32;
    if grid {
        let by = ui.zoom_wheel(grid_id);
        if by != 0.0 {
            // wheel down shrinks
            cx.msg(AppMsg::List(Msg::Zoom(-by / 48.0 * TILE_STEP)));
        }
    }
    let geo = Geo {
        cols: columns,
        w: tile_w,
        gap: TILE_GAP,
        text: tile_text(tile_w),
    };
    let zoom_id = id("playlist.grid.zoom");
    let mut zoom = grid.then(|| std::mem::take(ui.memory::<GridZoom>(zoom_id)));
    let moves = zoom
        .as_mut()
        .is_some_and(|z| z.step(ui, st.ui.grid_tile, geo, count, list_id, grid_id));
    let list = VirtualList {
        id: list_id,
        count,
        columns,
        row_height: if grid { tile_w + tile_text(tile_w) } else { ROW_H },
        gap: if grid { TILE_GAP } else { 0.0 },
        overscan: 4,
    };
    let body = ui.virtual_list(&list, |ui, i| {
        let k = shown.map_or(i, |m| m[i]);
        let s = &rows[k];
        let args = SongRowArgs {
            id: sub(id("playlist.row"), k as u64),
            song: s,
            index: k,
            now: now.as_ref() == Some(&s.id),
            playing,
            saved: st.data.saved_ids.contains(&s.id),
            download: st
                .data
                .downloads
                .get(&s.id.0)
                .cloned()
                .unwrap_or(audio::DownloadState::Idle),
            uncopied: None,
            select: picking.then(|| st.ui.picks.ids.contains(&k)),
            handle: editing,
            with_cover,
            save_button: false,
            compact: false,
        };
        if grid {
            let (el, r) = crate::widgets::song_tile(ui, &args, tile_w);
            answer(cx, k, r);
            return match &zoom {
                Some(z) if moves => z.tile(ui, i, geo, el),
                _ => el,
            };
        }
        let (mut el, r) = song_row(ui, cx, &args);
        answer(cx, k, r);
        if let Some(d) = &drag {
            let dy = ui.reorder_shift(d, i, ROW_H);
            if d.lifts(i) {
                el = lift_row(ui, el);
            }
            el = el.translate(0.0, dy);
        }
        el
    });
    if let Some(z) = zoom {
        *ui.memory::<GridZoom>(zoom_id) = z;
    }
    // the tiles don't touch the line above them
    body.passive(grid_id)
        .margin(if grid { 14.0 } else { 0.0 }, 0.0, 0.0, 0.0)
}

impl Page for PlaylistPage {
    fn view<'a>(&'a mut self, ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
        let th = *ui.theme();
        let st = cx.state;
        if !self.entered {
            self.entered = true;
            cx.msg(AppMsg::List(Msg::Enter(self.kept)));
        }
        let Some(info) = st.data.playlists.iter().find(|p| p.playlist.id == self.id) else {
            // deleted elsewhere: the data message already sent Back
            return col();
        };
        self.refresh(st);
        self.back_tip = st.nav.previous().map_or_else(String::new, |r| back_title(&r, &st.data));
        let name = info.playlist.name.clone();
        let total: u64 = self.rows.iter().map(|s| u64::from(s.duration_sec) * 1000).sum();
        let by = by_line(None, self.rows.len(), total);
        let glow = div()
            .absolute()
            .left(0.0)
            .top(0.0)
            .right(0.0)
            .h(520.0)
            .clip()
            .child(mosaic(ui, cx, info, 520.0).blur(70.0).opacity(0.38));
        let art = mosaic(ui, cx, info, ART);
        // picking and reordering work on the whole list
        let whole = st.ui.picks.active || st.pages.list.edit;
        let search =
            (!whole && !self.rows.is_empty()).then(|| search_box(ui, &mut self.query, &format!("Search in {name}")));
        let query = if whole { "" } else { self.query.trim() };
        self.matches = matching(&self.rows, query);
        let found = (!query.is_empty()).then_some(self.matches.len());
        let shown: &'a [usize] = &self.matches;
        let rows: &'a [Song] = &self.rows;
        let tip: &'a str = &self.back_tip;
        let hero = row()
            .w_full()
            .align_end()
            .gap(34.0)
            .margin(22.0, 0.0, 0.0, 0.0)
            .child(art)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(kicker(ui, "Playlist"))
                    .child(
                        text(
                            name.clone(),
                            TextStyle::manrope(hero_title_size(&name), 800).color(th.ink).lines(2),
                        )
                        .margin(6.0, 0.0, 10.0, 0.0),
                    )
                    .child(text(by, TextStyle::albert(14.0, 400).color(th.ink(0.6)).lines(1)))
                    .child(actions(ui, cx, rows)),
            );
        let mut page = col()
            .w_full()
            .child(glow)
            .child(back_link(ui, cx, tip))
            .child(hero)
            .child(div().h(34.0));
        if rows.is_empty() {
            return page.child(
                col()
                    .pad(40.0, 0.0, 0.0, 0.0)
                    .gap(6.0)
                    .child(text("No songs yet", TextStyle::albert(18.0, 700).color(th.ink)))
                    .child(text(
                        "Use the menu next to a song and choose Add to a playlist.",
                        TextStyle::albert(15.0, 400).color(th.ink(0.6)),
                    )),
            );
        }
        page = page.child(song_line(ui, cx, rows, search, found));
        if found == Some(0) {
            return page.child(
                col()
                    .pad(40.0, 0.0, 0.0, 0.0)
                    .gap(6.0)
                    .child(text("No songs match", TextStyle::albert(18.0, 700).color(th.ink)))
                    .child(text(
                        "Try part of a title or an artist.",
                        TextStyle::albert(15.0, 400).color(th.ink(0.6)),
                    )),
            );
        }
        page.child(song_rows(ui, cx, rows, found.map(|_| shown), true))
            .child(select_bar::view(ui, cx, rows))
    }
}

// ---- album, single and found playlist pages (mockup `lists.html`: Album, Loading, Error) ----

/// What the found pages keep outside the per-visit list state.
#[derive(Debug, Default)]
pub struct FoundState {
    /// The retry count of each page (by url): a new number is a new question.
    pub retry: std::collections::HashMap<String, u32>,
    /// The maker whose page was asked for by clicking the name.
    pub artist: Option<String>,
}

pub const NOTHING: &str = "Nothing to play here.";
const CHECK: &str = "Check your connection, then try again.";

/// "Album · 2016", "Single", "Playlist".
pub fn found_kicker(c: &PageContent) -> String {
    match c.year {
        Some(y) => format!("{} · {y}", c.kind),
        None => c.kind.clone(),
    }
}

/// The songs to save (local files and saved ones left out) and how many were saved already.
pub fn save_plan(songs: &[Song], saved_ids: &std::collections::HashSet<SongId>) -> (Vec<Song>, usize) {
    save_many_plan(songs, saved_ids)
}

/// What the error view says: the title and the line below it.
pub fn error_text(name: &str) -> String {
    format!("Couldn't open {name}. {CHECK}")
}

fn page_key(state: &AppState, link: &PageLink) -> LoadKey {
    let retry = state.pages.found.retry.get(&link.url).copied().unwrap_or(0);
    LoadKey::Page(link.clone(), retry)
}

fn artist_key(state: &AppState, link: &PageLink) -> LoadKey {
    LoadKey::Artist(
        link.clone(),
        state.pages.found.retry.get(&link.url).copied().unwrap_or(0),
    )
}

fn artist_of<'a>(state: &'a AppState, link: &PageLink) -> Option<&'a ArtistPage> {
    match state.loaded.get(&artist_key(state, link)) {
        Load::Ready(LoadValue::Artist(a)) => Some(a),
        _ => None,
    }
}

fn content<'a>(state: &'a AppState, link: &PageLink) -> Option<&'a PageContent> {
    match state.loaded.get(&page_key(state, link)) {
        Load::Ready(LoadValue::Page(c)) => Some(c),
        _ => None,
    }
}

fn found_songs(state: &AppState, link: &PageLink) -> Vec<Song> {
    if link.kind == SearchType::Artists {
        return artist_of(state, link).map_or_else(Vec::new, |a| a.top_songs.iter().map(|t| t.song.clone()).collect());
    }
    content(state, link).map_or_else(Vec::new, |c| c.songs.iter().map(|t| t.song.clone()).collect())
}

pub(crate) fn artist_link(state: &AppState, name: &str) -> Option<PageLink> {
    match state.loaded.get(&LoadKey::ArtistLookup(name.into())) {
        Load::Ready(LoadValue::Link(Some(l))) => Some(l.clone()),
        _ => None,
    }
}

/// Called after every navigation: a found page that is not loaded yet asks for itself.
pub(crate) fn on_open(state: &mut AppState) -> Vec<Effect> {
    let Route::Found(link) = state.nav.current() else {
        return vec![];
    };
    let link = link.clone();
    let key = if link.kind == SearchType::Artists {
        state.pages.list.show_all = false;
        artist_key(state, &link)
    } else {
        page_key(state, &link)
    };
    if state.loaded.start(&key) {
        vec![Effect::Load(key)]
    } else {
        vec![]
    }
}

fn go(state: &mut AppState, link: PageLink) -> Vec<Effect> {
    crate::update(state, AppMsg::Nav(NavMsg::Go(Route::Found(link))))
}

fn found_update(state: &mut AppState, link: &PageLink, m: Msg) -> Vec<Effect> {
    let songs = found_songs(state, link);
    let name = content(state, link).map_or_else(|| link.name.clone(), |c| c.name.clone());
    match m {
        Msg::PlayAll => play_from(songs, 0, false, &name),
        Msg::Shuffle => play_from(songs, 0, true, &name),
        Msg::Play(i) => play_from(songs, i, false, &name),
        Msg::SaveAll | Msg::SaveCopyAll if !songs.is_empty() => vec![Effect::SaveMany {
            export: m == Msg::SaveCopyAll,
            songs,
            then: None,
        }],
        Msg::Share => vec![Effect::Dialog(Dialog::Share(crate::pages::ShareTarget::playlist(
            &name, songs,
        )))],
        Msg::SaveAsPlaylist if !songs.is_empty() => {
            let taken: Vec<String> = state.data.playlists.iter().map(|p| p.playlist.name.clone()).collect();
            vec![Effect::Playlist(PlaylistOp::SaveAs {
                name: sources::share::free_name(&name, &taken),
                songs,
            })]
        }
        Msg::Menu(i, at) => songs
            .into_iter()
            .nth(i)
            .map(|song| {
                Effect::Dialog(Dialog::SongMenu {
                    song,
                    extra: vec![],
                    at,
                })
            })
            .into_iter()
            .collect(),
        Msg::Retry => {
            *state.pages.found.retry.entry(link.url.clone()).or_default() += 1;
            on_open(state)
        }
        Msg::ShowAll => match artist_of(state, link) {
            Some(a) if a.top_songs.len() > POPULAR => {
                state.pages.list.show_all = true;
                vec![]
            }
            Some(a) => a.all_songs.clone().map_or_else(Vec::new, |l| go(state, l)),
            None => vec![],
        },
        Msg::Open(l) => go(state, l),
        Msg::PlayOne(s) => play_from(vec![s], 0, false, &name),
        Msg::OpenArtist => {
            let by = link.by.clone();
            if let Some(l) = artist_link(state, &by) {
                return go(state, l);
            }
            state.pages.found.artist = Some(by.clone());
            let key = LoadKey::ArtistLookup(by);
            if state.loaded.start(&key) {
                vec![Effect::Load(key)]
            } else {
                vec![]
            }
        }
        Msg::GoArtist => match state.pages.found.artist.take().and_then(|n| artist_link(state, &n)) {
            Some(l) => go(state, l),
            None => vec![],
        },
        _ => vec![],
    }
}

/// Fetches a found page, or finds the page of an artist by name.
pub(crate) fn run_found_load(s: &Services, key: LoadKey) {
    let (catalog, post) = (s.catalog.clone(), s.post.clone());
    s.rt.spawn(async move {
        let got = match &key {
            LoadKey::Page(link, _) => catalog.page(link).await.map(LoadValue::Page).map_err(|e| e.to_string()),
            LoadKey::Artist(link, _) => catalog
                .artist(link)
                .await
                .map(LoadValue::Artist)
                .map_err(|e| e.to_string()),
            LoadKey::ArtistLookup(name) => sources::lookup_artist(&*catalog, name)
                .await
                .map(LoadValue::Link)
                .map_err(|e| e.to_string()),
            _ => return,
        };
        post.send(AppMsg::Loaded(key, got));
    });
}

fn found_menu(at: (f32, f32)) -> Pop {
    Pop {
        key: "found.more_menu",
        at,
        width: 270.0,
        items: vec![
            item("folder", "Save and copy all to Music folder", Msg::SaveCopyAll),
            item("list", "Save as playlist", Msg::SaveAsPlaylist),
            item("share", "Share", Msg::Share),
        ],
    }
}

fn found_actions<'a>(ui: &mut Ui, cx: &mut AppCx, rows: &[Song]) -> El<'a> {
    let th = *ui.theme();
    let (shuffle, save, more) = (id("playlist.shuffle"), id("playlist.save"), id("playlist.more"));
    let (fresh, _) = save_plan(rows, &cx.state.data.saved_ids);
    if ui.clicked(shuffle) {
        cx.msg(AppMsg::List(Msg::Shuffle));
    }
    if !fresh.is_empty() && ui.clicked(save) {
        cx.msg(AppMsg::List(Msg::SaveAll));
    }
    if ui.clicked(more) {
        let pointer = ui.pointer().unwrap_or_default();
        let at = ui.rect(more).map_or(pointer, |b| (b.x, b.y + b.h));
        cx.overlays.open(Box::new(found_menu(at)));
    }
    let lit = ui.hovered(save);
    let tail: El = if fresh.is_empty() {
        text("All saved", TextStyle::albert(14.0, 600).color(th.ink(0.4)).lines(1))
    } else {
        let label = format!("Save {}", plural(fresh.len(), "song", "songs"));
        row()
            .id(save)
            .gap(8.0)
            .align_center()
            .no_shrink()
            .cursor(Cursor::Pointer)
            .role(Role::Button)
            .label(label.clone())
            .child(icon("download", 17.0, th.ink(if lit { 1.0 } else { 0.7 })))
            .child(text(
                label,
                TextStyle::albert(14.0, 600)
                    .color(th.ink(if lit { 1.0 } else { 0.7 }))
                    .lines(1),
            ))
    };
    row()
        .align_center()
        .gap(22.0)
        .margin(24.0, 0.0, 0.0, 0.0)
        .child(play_pill(ui, cx, true))
        .child(text_action(ui, shuffle, Some("shuffle"), "Shuffle", false))
        .child(tail)
        .child(
            row()
                .id(more)
                .size(32.0, 32.0)
                .no_shrink()
                .radius(16.0)
                .border(1.0, th.ink(if ui.hovered(more) { 0.35 } else { 0.18 }))
                .justify_center()
                .align_center()
                .cursor(Cursor::Pointer)
                .role(Role::Button)
                .label("More")
                .child(icon("more", 18.0, th.ink)),
        )
}

/// The pulsing grey bars of the opening view; still under reduce motion.
fn skeleton<'a>(ui: &mut Ui, cx: &AppCx) -> El<'a> {
    let th = *ui.theme();
    let still = cx.reduce_motion();
    if !still {
        ui.keep_moving();
    }
    let t = ui.time();
    col()
        .w_full()
        .gap(14.0)
        .margin(40.0, 0.0, 0.0, 0.0)
        .children((0..6).map(|i| {
            let beat = if still {
                0.5
            } else {
                ((t * 0.7 - i as f32 * 0.1) * std::f32::consts::TAU).cos() * 0.5 + 0.5
            };
            div().w_full().h(44.0).radius(8.0).bg(th.ink(0.04 + 0.04 * beat))
        }))
}

fn message<'a>(th: engine::Theme, title: String, hint: &'static str, retry: Option<El<'a>>) -> El<'a> {
    col()
        .pad(40.0, 0.0, 0.0, 0.0)
        .gap(8.0)
        .max_w(460.0)
        .child(text(title, TextStyle::manrope(26.0, 700).color(th.ink)))
        .child(text(hint, TextStyle::albert(14.0, 400).color(th.ink(0.6))))
        .child_opt(retry)
}

pub struct FoundPage {
    link: PageLink,
    rows: Vec<Song>,
    built_for: Option<LoadKey>,
    back_tip: String,
}

impl FoundPage {
    pub fn new(link: PageLink) -> Self {
        Self {
            link,
            rows: vec![],
            built_for: None,
            back_tip: String::new(),
        }
    }
}

impl Page for FoundPage {
    fn view<'a>(&'a mut self, ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
        let th = *ui.theme();
        let st = cx.state;
        let key = page_key(st, &self.link);
        let loaded = st.loaded.get(&key);
        if let Load::Ready(LoadValue::Page(c)) = loaded
            && self.built_for.as_ref() != Some(&key)
        {
            self.rows = c.songs.iter().map(|t| t.song.clone()).collect();
            self.built_for = Some(key.clone());
        }
        let page = match loaded {
            Load::Ready(LoadValue::Page(c)) => Some(c),
            _ => None,
        };
        // the maker's page was asked for and has come
        if st.pages.found.artist.as_deref() == Some(self.link.by.as_str()) && artist_link(st, &self.link.by).is_some() {
            cx.msg(AppMsg::List(Msg::GoArtist));
        }
        self.back_tip = st.nav.previous().map_or_else(String::new, |r| back_title(&r, &st.data));
        let name = page.map_or(self.link.name.as_str(), |c| c.name.as_str());
        let by = page.map_or(self.link.by.as_str(), |c| c.by.as_str());
        let kind = page.map_or_else(
            || match self.link.kind {
                SearchType::Albums => "Album".to_string(),
                SearchType::Playlists => "Playlist".to_string(),
                _ => String::new(),
            },
            found_kicker,
        );
        // the kicker may carry a year ("Playlist · 2026"), so ask the page itself
        let with_cover = page.map_or(self.link.kind == SearchType::Playlists, |c| c.kind == "Playlist");
        let url = page
            .and_then(|c| c.thumbnail_url.as_deref())
            .or(self.link.thumbnail_url.as_deref());
        let rows: &'a [Song] = &self.rows;
        let total: u64 = rows.iter().map(|s| u64::from(s.duration_sec) * 1000).sum();
        let who = id("found.by");
        if !by.is_empty() && ui.clicked(who) {
            cx.msg(AppMsg::List(Msg::OpenArtist));
        }
        let tail = match loaded {
            Load::Ready(_) => by_line(None, rows.len(), total),
            Load::Failed(_) => String::new(),
            _ => "Opening…".to_string(),
        };
        let by_row = row()
            .child_opt((!by.is_empty()).then(|| {
                text(
                    by.to_string(),
                    TextStyle::albert(14.0, 700)
                        .color(th.ink(if ui.hovered(who) { 1.0 } else { 0.8 }))
                        .lines(1),
                )
                .id(who)
                .cursor(Cursor::Pointer)
                .role(Role::Button)
                .label(by.to_string())
            }))
            .child_opt((!tail.is_empty()).then(|| {
                text(
                    format!("{}{tail}", if by.is_empty() { "" } else { " · " }),
                    TextStyle::albert(14.0, 400).color(th.ink(0.6)).lines(1),
                )
            }));
        let glow = div()
            .absolute()
            .left(0.0)
            .top(0.0)
            .right(0.0)
            .h(520.0)
            .clip()
            .child(cover(ui, url, 520.0, 0.0, true).blur(70.0).opacity(0.38));
        let ready = page.is_some_and(|c| !c.songs.is_empty());
        let hero = row()
            .w_full()
            .align_end()
            .gap(34.0)
            .margin(22.0, 0.0, 0.0, 0.0)
            .child(cover(ui, url, ART, 12.0, true))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(kicker(ui, &kind))
                    .child(
                        text(
                            name.to_string(),
                            TextStyle::manrope(hero_title_size(name), 800).color(th.ink).lines(2),
                        )
                        .margin(6.0, 0.0, 10.0, 0.0),
                    )
                    .child(by_row)
                    .child_opt(ready.then(|| found_actions(ui, cx, rows))),
            );
        let tip: &'a str = &self.back_tip;
        let page_el = col()
            .w_full()
            .child(glow)
            .child(back_link(ui, cx, tip))
            .child(hero)
            .child(div().h(34.0));
        match loaded {
            Load::Ready(LoadValue::Page(c)) if !c.songs.is_empty() => {
                let picking = st.ui.picks.active;
                let line = if picking {
                    select_line::view(ui, cx, rows, "")
                } else {
                    let saved = rows.iter().filter(|s| st.data.saved_ids.contains(&s.id)).count();
                    let local = rows.iter().filter(|s| s.id.is_local()).count();
                    let start = id("select.start");
                    if ui.clicked(start) {
                        cx.msg(AppMsg::Picks(PicksMsg::Start));
                    }
                    let lit = ui.hovered(start);
                    col()
                        .w_full()
                        .child(
                            row()
                                .w_full()
                                .align_center()
                                .pad(0.0, 0.0, 10.0, 0.0)
                                .child(text(
                                    count_line(rows.len(), saved, local),
                                    TextStyle::albert(13.0, 400).color(th.ink(0.45)),
                                ))
                                .child(spacer())
                                .child(
                                    text(
                                        "Select songs",
                                        TextStyle::albert(13.0, 600)
                                            .color(th.ink(if lit { 1.0 } else { 0.6 }))
                                            .lines(1),
                                    )
                                    .id(start)
                                    .cursor(Cursor::Pointer)
                                    .role(Role::Button)
                                    .label("Select songs"),
                                ),
                        )
                        .child(div().w_full().h(1.0).bg(th.ink(0.08)))
                };
                page_el
                    .child(line)
                    .child(song_rows(ui, cx, rows, None, with_cover))
                    .child(select_bar::view(ui, cx, rows))
            }
            Load::Ready(_) => page_el
                .child(text(NOTHING, TextStyle::albert(15.0, 400).color(th.ink(0.6))).margin(40.0, 0.0, 0.0, 0.0)),
            Load::Failed(_) => {
                let again = id("found.retry");
                if ui.clicked(again) {
                    cx.msg(AppMsg::List(Msg::Retry));
                }
                let try_again = text("Try again", TextStyle::albert(14.0, 600).color(th.accent).lines(1))
                    .id(again)
                    .margin(8.0, 0.0, 0.0, 0.0)
                    .cursor(Cursor::Pointer)
                    .role(Role::Button)
                    .label("Try again");
                page_el.child(message(th, format!("Couldn't open {name}"), CHECK, Some(try_again)))
            }
            _ => page_el.child(skeleton(ui, cx)),
        }
    }
}

// ---- the artist page (mockup `lists.html`: Artist) ----

/// Songs shown under "Popular" before "Show all".
const POPULAR: usize = 10;
const BANNER_H: f32 = 450.0;

/// "48 songs · 3 albums · 5 singles"; a part with nothing in it is left out.
pub fn artist_counts(a: &ArtistPage) -> String {
    let songs = a.songs_total.map_or(a.top_songs.len(), |n| n as usize);
    let mut parts = vec![plural(songs, "song", "songs")];
    if !a.albums.is_empty() {
        parts.push(plural(a.albums.len(), "album", "albums"));
    }
    if !a.singles.is_empty() {
        parts.push(plural(a.singles.len(), "single", "singles"));
    }
    parts.join(" · ")
}

/// How many of the `n` popular songs are drawn.
pub fn popular_shown(n: usize, all: bool) -> usize {
    if all { n } else { n.min(POPULAR) }
}

/// "Show all 48", only while there is more than the first ten to show.
pub fn show_all_label(total: usize, all: bool) -> Option<String> {
    (!all && total > POPULAR).then(|| format!("Show all {total}"))
}

/// A picture of any size (a soft grey box while it loads).
fn pic<'a>(ui: &mut Ui, url: Option<&str>, w: f32, h: f32, radius: f32) -> El<'a> {
    let grey = ui.theme().ink(0.06);
    let img = url.and_then(|u| ui.images.get(&crate::art_at(u, true), w, h, 2.0));
    engine::image(img, engine::Fit::Cover)
        .size(w, h)
        .no_shrink()
        .radius(radius)
        .bg(grey)
        .clip()
}

/// A shelf card: picture, name, small line. `round` is the fans' circle; the bool is "clicked".
fn card<'a>(
    ui: &mut Ui,
    cid: Id,
    art: Option<&str>,
    (w, h): (f32, f32),
    round: bool,
    name: &str,
    line: &str,
) -> (El<'a>, bool) {
    let th = *ui.theme();
    let el = col()
        .id(cid)
        .w(w)
        .no_shrink()
        .gap(6.0)
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(name.to_string())
        .child(
            pic(ui, art, w, h, if round { w / 2.0 } else { 8.0 })
                .translate(0.0, if ui.hovered(cid) { -2.0 } else { 0.0 }),
        )
        .child(text(name.to_string(), TextStyle::albert(14.0, 600).color(th.ink).lines(1)).margin(5.0, 0.0, 0.0, 0.0))
        .child(text(
            line.to_string(),
            TextStyle::albert(12.0, 400).color(th.ink(0.5)).lines(1),
        ));
    (if round { el.align_center() } else { el }, ui.clicked(cid))
}

fn shelf_title<'a>(ui: &Ui, title: &str) -> El<'a> {
    text(title.to_string(), TextStyle::manrope(20.0, 700).color(ui.theme().ink)).margin(48.0, 0.0, 18.0, 0.0)
}

/// The shelves: each is drawn only when the source returned something.
fn shelves<'a>(ui: &mut Ui, cx: &mut AppCx, a: &ArtistPage) -> El<'a> {
    let mut page = col().w_full();
    let links = |ui: &mut Ui,
                 cx: &mut AppCx,
                 key: &'static str,
                 title: &str,
                 items: &[PageLink],
                 round: bool,
                 year: bool|
     -> Option<El<'a>> {
        if items.is_empty() {
            return None;
        }
        let cards = items.iter().enumerate().map(|(i, l)| {
            let line = match (year, l.year) {
                (true, Some(y)) => y.to_string(),
                (true, None) => String::new(),
                (false, _) => "Artist".to_string(),
            };
            let (el, hit) = card(
                ui,
                sub(id(key), i as u64),
                l.thumbnail_url.as_deref(),
                if round { (150.0, 150.0) } else { (164.0, 164.0) },
                round,
                &l.name,
                &line,
            );
            if hit {
                cx.msg(AppMsg::List(Msg::Open(l.clone())));
            }
            el
        });
        let cards: Vec<El<'a>> = cards.collect();
        Some(
            col()
                .w_full()
                .child(shelf_title(ui, title))
                .child(crate::widgets::shelf(ui, sub(id(key), 9_999), cards)),
        )
    };
    page = page.child_opt(links(ui, cx, "artist.albums", "Albums", &a.albums, false, true));
    page = page.child_opt(links(
        ui,
        cx,
        "artist.singles",
        "Singles and EPs",
        &a.singles,
        false,
        true,
    ));
    if !a.videos.is_empty() {
        let cards: Vec<El<'a>> = a
            .videos
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let line = v.views.clone().unwrap_or_default();
                let (el, hit) = card(
                    ui,
                    sub(id("artist.videos"), i as u64),
                    v.song.thumbnail_url.as_deref(),
                    (262.0, 148.0),
                    false,
                    &v.song.title,
                    &line,
                );
                if hit {
                    cx.msg(AppMsg::List(Msg::PlayOne(v.song.clone())));
                }
                el
            })
            .collect();
        page = page.child(shelf_title(ui, "Videos")).child(crate::widgets::shelf(
            ui,
            sub(id("artist.videos"), 9_999),
            cards,
        ));
    }
    page.child_opt(links(
        ui,
        cx,
        "artist.fans",
        "Fans also like",
        &a.fans_also_like,
        true,
        false,
    ))
}

pub struct ArtistView {
    link: PageLink,
    rows: Vec<Song>,
    built_for: Option<LoadKey>,
    back_tip: String,
}

impl ArtistView {
    pub fn new(link: PageLink) -> Self {
        Self {
            link,
            rows: vec![],
            built_for: None,
            back_tip: String::new(),
        }
    }
}

impl Page for ArtistView {
    fn view<'a>(&'a mut self, ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
        let th = *ui.theme();
        let st = cx.state;
        let key = artist_key(st, &self.link);
        let loaded = st.loaded.get(&key);
        let page = match loaded {
            Load::Ready(LoadValue::Artist(a)) => Some(a),
            _ => None,
        };
        if let Some(a) = page
            && self.built_for.as_ref() != Some(&key)
        {
            self.rows = a.top_songs.iter().map(|t| t.song.clone()).collect();
            self.built_for = Some(key.clone());
        }
        self.back_tip = st.nav.previous().map_or_else(String::new, |r| back_title(&r, &st.data));
        let tip: &'a str = &self.back_tip;
        let name = self.link.name.clone();
        let photo = page
            .and_then(|a| a.photo_url.as_deref())
            .or(self.link.thumbnail_url.as_deref());
        let banner_id = id("artist.banner");
        let w = ui.rect(banner_id).map_or(1000.0, |r| r.w);
        let (pw, shown_h) = (w * 0.66, BANNER_H);
        let mut banner = div()
            .passive(banner_id)
            .h(BANNER_H)
            .margin(-96.0, -72.0, 0.0, -56.0) // out of the page padding: photo reaches the window top and right edge
            .clip()
            .child(
                div().absolute().right(0.0).top(0.0).child(
                    pic(ui, photo, pw, shown_h, 0.0)
                        .mask(engine::Mask::linear((0.0, 0.0), (pw * 0.5, 0.0), 0.0, 1.0))
                        .mask(engine::Mask::linear((0.0, shown_h * 0.55), (0.0, shown_h), 1.0, 0.0)),
                ),
            )
            .child(div().absolute().left(56.0).top(96.0).child(back_link(ui, cx, tip)));
        let rows: &'a [Song] = &self.rows;
        let mut cap = col()
            .absolute()
            .left(56.0)
            .bottom(10.0)
            .child(kicker(ui, "Artist"))
            .child(
                text(name.clone(), TextStyle::manrope(76.0, 800).color(th.ink).lines(1)).margin(6.0, 0.0, 10.0, 0.0),
            );
        if let Some(a) = page {
            cap = cap.child(text(
                artist_counts(a),
                TextStyle::albert(14.0, 400).color(th.ink(0.6)).lines(1),
            ));
            if !rows.is_empty() {
                let (shuffle, share) = (id("playlist.shuffle"), id("playlist.share"));
                if ui.clicked(shuffle) {
                    cx.msg(AppMsg::List(Msg::Shuffle));
                }
                if ui.clicked(share) {
                    cx.msg(AppMsg::List(Msg::Share));
                }
                cap = cap.child(
                    row()
                        .align_center()
                        .gap(22.0)
                        .margin(24.0, 0.0, 0.0, 0.0)
                        .child(play_pill(ui, cx, true))
                        .child(text_action(ui, shuffle, Some("shuffle"), "Shuffle", false))
                        .child(text_action(ui, share, Some("share"), "Share", false)),
                );
            }
        } else if matches!(loaded, Load::Loading | Load::Missing) {
            cap = cap.child(text("Opening…", TextStyle::albert(14.0, 400).color(th.ink(0.6))));
        }
        banner = banner.child(cap);
        let page_el = col().w_full().child(banner);
        match loaded {
            Load::Ready(LoadValue::Artist(a)) => {
                let total = a.songs_total.map_or(rows.len(), |n| n as usize).max(rows.len());
                let all = st.pages.list.show_all;
                let n = popular_shown(rows.len(), all);
                let more = show_all_label(total, all).or_else(|| {
                    (a.all_songs.is_some() && rows.len() <= POPULAR && total > rows.len())
                        .then(|| format!("Show all {total}"))
                });
                let more_id = id("artist.show_all");
                if more.is_some() && ui.clicked(more_id) {
                    cx.msg(AppMsg::List(Msg::ShowAll));
                }
                let (now, playing) = (st.player.current().map(|s| s.id.clone()), st.player.playing);
                let mut cols = [
                    col().w_pct(0.5).pad(0.0, 20.0, 0.0, 0.0),
                    col().w_pct(0.5).pad(0.0, 0.0, 0.0, 20.0),
                ];
                for (i, s) in rows.iter().enumerate().take(n) {
                    let args = SongRowArgs {
                        id: sub(id("artist.row"), i as u64),
                        song: s,
                        index: i,
                        now: now.as_ref() == Some(&s.id),
                        playing,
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
                        save_button: false,
                        compact: true,
                    };
                    let (el, r) = song_row(ui, cx, &args);
                    if r.play {
                        cx.msg(AppMsg::List(Msg::Play(i)));
                    }
                    if let Some(at) = r.menu {
                        cx.msg(AppMsg::List(Msg::Menu(i, at)));
                    }
                    let side = &mut cols[i % 2];
                    *side = std::mem::replace(side, col()).child(el.h(ROW_H));
                }
                let [left, right] = cols;
                let lit = ui.hovered(more_id);
                let head = row()
                    .w_full()
                    .align_center()
                    .child(shelf_title(ui, "Popular"))
                    .child(spacer())
                    .child_opt(more.map(|label| {
                        text(
                            label.clone(),
                            TextStyle::albert(13.0, 600)
                                .color(th.ink(if lit { 1.0 } else { 0.6 }))
                                .lines(1),
                        )
                        .id(more_id)
                        .cursor(Cursor::Pointer)
                        .role(Role::Button)
                        .label(label)
                    }));
                page_el
                    .child_if(!rows.is_empty(), || head)
                    .child_if(!rows.is_empty(), || {
                        row().w_full().align_start().child(left).child(right)
                    })
                    .child(shelves(ui, cx, a))
                    .child(div().h(40.0))
            }
            Load::Failed(_) => {
                let again = id("found.retry");
                if ui.clicked(again) {
                    cx.msg(AppMsg::List(Msg::Retry));
                }
                let try_again = text("Try again", TextStyle::albert(14.0, 600).color(th.accent).lines(1))
                    .id(again)
                    .margin(8.0, 0.0, 0.0, 0.0)
                    .cursor(Cursor::Pointer)
                    .role(Role::Button)
                    .label("Try again");
                page_el.child(message(th, format!("Couldn't open {name}"), CHECK, Some(try_again)))
            }
            _ => page_el.child(skeleton(ui, cx)),
        }
    }
}
