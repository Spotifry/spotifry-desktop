//! Library (mockup `library.html`): the heading, the four views as words, and the Songs view.

use super::saved_filter::{SavedFilter, filter_saved, queue_name, restore_card, with_tilde};
use crate::widgets::{SongRowArgs, cover, select_bar, select_line, song_row, text_action};
use crate::window::host::scroll_id;
use crate::{
    AppCx, AppState, Dialog, Effect, HomeArtists, LibraryView, Load, LoadKey, LoadValue, Msg as AppMsg, NavMsg,
    Overlay, Page, PicksMsg, RestoreOp, Route, Services,
};
use audio::Command;
use engine::widgets::{Tone, menu_item, menu_panel, round_button};
use engine::{
    Anchor, Cursor, El, Role, Side, TextStyle, Track, Ui, VirtualList, col, div, icon, id, row, spacer, sub, text,
};
use model::{PlaylistId, QueueSong, Song, SongId};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

const ROW_H: f32 = 60.0;

#[derive(Debug, Default)]
pub struct LibraryState {
    pub filter: SavedFilter,
    /// Whether each saved song has a copy in the Music folder (looked at by `CheckCopies`).
    pub copied: HashMap<SongId, bool>,
    /// A look is under way: Not copied waits for it.
    pub checking: bool,
    /// What the last look was about.
    pub key: Option<u64>,
    /// The artists the Artists view last asked songs for.
    pub picked: Vec<store::PickedArtist>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    View(LibraryView),
    Filter(SavedFilter),
    PlayAll,
    Shuffle,
    /// An index into the filtered list.
    Play(usize),
    Menu(usize, (f32, f32)),
    PickFolder,
    Restore(RestoreOp),
    Copied(HashMap<SongId, bool>),
    /// The saved songs or the folder changed: look for copies again.
    Check(u64),
    NewPlaylist,
    Import,
    OpenPlaylist(PlaylistId),
    PlayPlaylist(PlaylistId),
    /// An index into the picked artists.
    OpenArtist(usize),
    PickArtists,
    /// The picked artists changed (or are new): fetch their songs.
    Ask(Vec<store::PickedArtist>),
    /// Plays the "From your artists" list from the clicked song.
    ArtistPlay(Song),
    ArtistMenu(Song, (f32, f32)),
    FolderPlayAll,
    FolderShuffle,
    /// An index into the Music folder's songs.
    FolderPlay(usize),
    FolderMenu(usize, (f32, f32)),
}

const ARTISTS: &str = "From your artists";
const FOLDER: &str = "On this computer";

/// "24 songs · 20 saved", "1 song · 1 saved" or "No songs yet".
pub fn playlist_card_line(row: &store::PlaylistRow) -> String {
    match row.song_count {
        0 => "No songs yet".into(),
        1 => format!("1 song · {} saved", row.saved_count),
        n => format!("{n} songs · {} saved", row.saved_count),
    }
}

/// `~/Music` for a path under the home folder.
pub fn tilde(path: &Path, home: &Path) -> String {
    with_tilde(path, Some(home))
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// The playlists, the one with the newest listen of any of its songs first, then the newest made.
pub fn playlist_order(state: &AppState) -> Vec<&store::PlaylistRow> {
    let d = &state.data;
    let mut newest: HashMap<PlaylistId, usize> = HashMap::new();
    for (pid, s) in &d.cover_rows {
        if let Some(at) = d.recent.iter().position(|r| r.id == s.id) {
            let e = newest.entry(*pid).or_insert(at);
            *e = (*e).min(at);
        }
    }
    let mut list: Vec<_> = d.playlists.iter().collect();
    // `recent` is newest first, so a smaller place is a newer listen
    list.sort_by_key(|p| {
        (
            newest.get(&p.playlist.id).copied().unwrap_or(usize::MAX),
            std::cmp::Reverse(p.playlist.created_at),
        )
    });
    list
}

fn playlist_songs(state: &AppState, id: PlaylistId) -> Vec<Song> {
    state
        .data
        .cover_rows
        .iter()
        .filter(|(p, _)| *p == id)
        .map(|(_, s)| s.clone())
        .collect()
}

pub(crate) fn play_from(songs: Vec<Song>, start: usize, shuffle: bool, from: &str) -> Vec<Effect> {
    if songs.is_empty() {
        return vec![];
    }
    let songs = songs.into_iter().map(QueueSong::from).collect();
    let from = Some(from.to_string());
    vec![Effect::Player(if shuffle {
        Command::ShuffleList { songs, from }
    } else {
        Command::PlayList { songs, start, from }
    })]
}

fn to_sources(picked: &[store::PickedArtist]) -> Vec<sources::PickedArtist> {
    picked
        .iter()
        .map(|a| sources::PickedArtist {
            name: a.name.clone(),
            url: a.url.clone(),
            thumbnail_url: a.thumbnail_url.clone(),
        })
        .collect()
}

fn artists_key(picked: &[store::PickedArtist]) -> LoadKey {
    LoadKey::HomeArtists(picked.to_vec())
}

/// The songs under "From your artists": the answer once it is in, else what is known already.
fn artist_songs(state: &AppState, s: &sources::Sources, picked: &[store::PickedArtist]) -> Vec<Song> {
    match state.loaded.get(&artists_key(picked)) {
        Load::Ready(LoadValue::HomeArtists(h)) => h.songs.clone(),
        _ => s.artist_songs.known(&to_sources(picked)),
    }
}

/// The saved songs with a file, and the folder to look in.
#[derive(Clone, Debug, PartialEq)]
pub struct CopyCheck {
    pub music: PathBuf,
    pub songs: Vec<(SongId, PathBuf, String, String)>,
}

/// What the Songs view lists now; `None` while Not copied is being worked out.
pub fn shown(state: &AppState) -> Option<Vec<Song>> {
    let (st, d) = (&state.pages.library, &state.data);
    let copied = (!st.checking).then_some(&st.copied);
    filter_saved(st.filter, &d.saved, &d.folder_songs, &d.recent, copied)
}

fn play(state: &AppState, start: usize, shuffle: bool) -> Vec<Effect> {
    let songs: Vec<QueueSong> = shown(state)
        .unwrap_or_default()
        .into_iter()
        .map(QueueSong::from)
        .collect();
    if songs.is_empty() {
        return vec![];
    }
    let from = Some(queue_name(state.pages.library.filter).to_string());
    vec![Effect::Player(if shuffle {
        Command::ShuffleList { songs, from }
    } else {
        Command::PlayList { songs, start, from }
    })]
}

/// Changes when the saved songs or the folder do.
fn data_key(state: &AppState) -> u64 {
    let d = &state.data;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for s in &d.saved {
        (&s.id, &s.file_path).hash(&mut h);
    }
    d.folder.hash(&mut h);
    d.folder_songs.iter().for_each(|s| s.id.hash(&mut h));
    h.finish()
}

pub(crate) fn update(state: &mut AppState, m: Msg) -> Vec<Effect> {
    match m {
        Msg::View(v) => return crate::update(state, AppMsg::Nav(NavMsg::Replace(Route::Library(v)))),
        Msg::Filter(f) => {
            state.pages.library.filter = f;
            state.ui.picks.leave();
        }
        Msg::PlayAll => return play(state, 0, false),
        Msg::Shuffle => return play(state, 0, true),
        Msg::Play(i) => return play(state, i, false),
        Msg::Menu(i, at) => {
            return shown(state)
                .and_then(|l| l.into_iter().nth(i))
                .map(|song| {
                    Effect::Dialog(Dialog::SongMenu {
                        song,
                        extra: vec![],
                        at,
                    })
                })
                .into_iter()
                .collect();
        }
        Msg::PickFolder => return vec![Effect::PickMusicFolder],
        Msg::NewPlaylist => {
            return vec![Effect::Dialog(Dialog::NewPlaylist {
                open_after: true,
                then_add: None,
            })];
        }
        Msg::Import => return vec![Effect::Dialog(Dialog::Import)],
        Msg::OpenPlaylist(id) => return crate::update(state, AppMsg::Nav(NavMsg::Go(Route::Playlist(id)))),
        Msg::PlayPlaylist(id) => {
            let name = state.data.playlists.iter().find(|p| p.playlist.id == id);
            let name = name.map_or("", |p| p.playlist.name.as_str());
            return play_from(playlist_songs(state, id), 0, false, name);
        }
        Msg::OpenArtist(i) => {
            let Some(a) = state.pages.library.picked.get(i) else {
                return vec![];
            };
            let link = sources::PageLink {
                kind: sources::SearchType::Artists,
                url: a.url.clone(),
                name: a.name.clone(),
                by: String::new(),
                thumbnail_url: a.thumbnail_url.clone(),
                songs: None,
                year: None,
            };
            return crate::update(state, AppMsg::Nav(NavMsg::Go(Route::Found(link))));
        }
        Msg::PickArtists => return crate::update(state, AppMsg::Nav(NavMsg::Go(Route::Artists))),
        Msg::Ask(picked) => {
            let key = artists_key(&picked);
            state.pages.library.picked = picked;
            return if state.loaded.start(&key) {
                vec![Effect::Load(key)]
            } else {
                vec![]
            };
        }
        Msg::ArtistPlay(song) => {
            let all = match state.loaded.get(&artists_key(&state.pages.library.picked)) {
                Load::Ready(LoadValue::HomeArtists(h)) => h.songs.clone(),
                _ => vec![],
            };
            let at = all.iter().position(|s| s.id == song.id);
            return match at {
                Some(i) => play_from(all, i, false, ARTISTS),
                None => play_from(vec![song], 0, false, ARTISTS),
            };
        }
        Msg::ArtistMenu(song, at) => {
            return vec![Effect::Dialog(Dialog::SongMenu {
                song,
                extra: vec![],
                at,
            })];
        }
        Msg::FolderPlayAll => return play_from(state.data.folder_songs.clone(), 0, false, FOLDER),
        Msg::FolderShuffle => return play_from(state.data.folder_songs.clone(), 0, true, FOLDER),
        Msg::FolderPlay(i) => return play_from(state.data.folder_songs.clone(), i, false, FOLDER),
        Msg::FolderMenu(i, at) => {
            return state
                .data
                .folder_songs
                .get(i)
                .cloned()
                .map(|song| {
                    Effect::Dialog(Dialog::SongMenu {
                        song,
                        extra: vec![],
                        at,
                    })
                })
                .into_iter()
                .collect();
        }
        Msg::Restore(op) => return vec![Effect::Restore(op)],
        Msg::Copied(map) => {
            let st = &mut state.pages.library;
            st.copied = map;
            st.checking = false;
        }
        Msg::Check(key) => {
            let songs: Vec<_> = state
                .data
                .saved
                .iter()
                .filter_map(|s| Some((s.id.clone(), s.file_path.clone()?, s.title.clone(), s.artist.clone())))
                .collect();
            let music = state.data.folder.clone();
            let st = &mut state.pages.library;
            st.key = Some(key);
            st.checking = music.is_some();
            return music
                .map(|music| Effect::CheckCopies(CopyCheck { music, songs }))
                .into_iter()
                .collect();
        }
    }
    vec![]
}

/// Looks on the blocking pool, so thousands of saved songs never hold the window.
pub(crate) fn run_check(s: &Services, c: CopyCheck) {
    let post = s.post.clone();
    s.rt.spawn(async move {
        let map = tokio::task::spawn_blocking(move || {
            c.songs
                .into_iter()
                .map(|(id, file, title, artist)| (id, store::copied_file(&c.music, &file, &title, &artist).is_some()))
                .collect()
        })
        .await
        .unwrap_or_default();
        post.send(AppMsg::Library(Msg::Copied(map)));
    });
}

/// The songs of the picked artists (`LoadKey::HomeArtists`).
pub(crate) fn run_load(s: &Services, key: LoadKey) {
    let LoadKey::HomeArtists(picked) = key.clone() else {
        return;
    };
    let (songs, post) = (s.sources.artist_songs.clone(), s.post.clone());
    s.rt.spawn(async move {
        let picked = to_sources(&picked);
        let (_, found) = songs.load(&picked).await;
        let missing = songs.missing(&picked);
        let value = HomeArtists { songs: found, missing };
        post.send(AppMsg::Loaded(key, Ok(LoadValue::HomeArtists(value))));
    });
}

/// Asks for a folder and keeps it (`Effect::PickMusicFolder`).
pub(crate) fn run_pick_folder(s: &Services) {
    let (folder, settings) = (s.folder.clone(), s.store.settings.clone());
    s.rt.spawn(async move {
        if let Some(dir) = platform::files::pick_folder("Pick your music folder", &folder.folder()).await {
            folder.choose(dir.clone());
            settings.set_music_folder(&dir);
            folder.refresh().await;
        }
    });
}

pub struct LibraryPage {
    view: LibraryView,
    rows: Vec<Song>,
    all_count: usize,
    sig: Option<u64>,
    /// The artists of the frame being drawn; the elements borrow their names.
    picked: Vec<store::PickedArtist>,
}

impl LibraryPage {
    pub fn new(view: LibraryView) -> Self {
        Self {
            view,
            rows: vec![],
            all_count: 0,
            sig: None,
            picked: vec![],
        }
    }

    /// Reads the rows again only when what they come from changed; a 5 000-song library is not walked every frame.
    fn refresh(&mut self, cx: &AppCx, picked: &[store::PickedArtist]) {
        let state = cx.state;
        let (st, d) = (&state.pages.library, &state.data);
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (
            self.view as u8,
            data_key(state),
            st.filter,
            st.copied.len(),
            st.checking,
        )
            .hash(&mut h);
        d.recent.len().hash(&mut h);
        d.recent.first().map(|s| &s.id).hash(&mut h);
        let artists = (self.view == LibraryView::Artists).then(|| artist_songs(state, &cx.sources, picked));
        if let Some(a) = &artists {
            a.iter().for_each(|s| s.id.hash(&mut h));
        }
        let sig = h.finish();
        if self.sig == Some(sig) {
            return;
        }
        self.sig = Some(sig);
        self.rows = match self.view {
            LibraryView::Songs => shown(state).unwrap_or_default(),
            LibraryView::Folder => d.folder_songs.clone(),
            _ => artists.unwrap_or_default(),
        };
        self.all_count =
            filter_saved(SavedFilter::All, &d.saved, &d.folder_songs, &d.recent, None).map_or(0, |v| v.len());
    }
}

fn views<'a>(ui: &mut Ui, cx: &mut AppCx, now: LibraryView, all_count: usize) -> El<'a> {
    let th = *ui.theme();
    let st = cx.state;
    let tabs = [
        (LibraryView::Songs, "Songs", all_count),
        (LibraryView::Playlists, "Playlists", st.data.playlists.len()),
        (LibraryView::Artists, "Artists", cx.settings.picked_artists().len()),
        (LibraryView::Folder, "Music folder", st.data.folder_songs.len()),
    ];
    let mut bar = row()
        .gap(28.0)
        .margin(26.0, 0.0, 0.0, 0.0)
        .hairline(Side::Bottom, th.ink(0.08));
    for (n, (v, label, count)) in tabs.into_iter().enumerate() {
        let tid = sub(id("library.view"), n as u64);
        if ui.clicked(tid) {
            cx.msg(AppMsg::Library(Msg::View(v)));
        }
        let on = v == now;
        let color = if on || ui.hovered(tid) { th.ink } else { th.ink(0.5) };
        bar = bar.child(
            col()
                .id(tid)
                .cursor(Cursor::Pointer)
                .role(Role::Tab)
                .label(label)
                .child(
                    row()
                        .align_center()
                        .gap(6.0)
                        .child(text(label, TextStyle::albert(15.0, 600).color(color).lines(1)))
                        .child(text(
                            count.to_string(),
                            TextStyle::albert(12.0, 500).color(th.ink(0.35)).lines(1),
                        )),
                )
                .child(div().h(2.0).radius(1.0).margin(12.0, 0.0, 0.0, 0.0).bg(if on {
                    th.ink
                } else {
                    engine::Color::TRANSPARENT
                })),
        );
    }
    bar
}

fn header<'a>(ui: &mut Ui, cx: &mut AppCx, now: LibraryView, all_count: usize) -> El<'a> {
    let th = *ui.theme();
    col()
        .w_full()
        .child(text("Library", TextStyle::manrope(46.0, 800).color(th.ink).lines(1)))
        .child(views(ui, cx, now, all_count))
}

fn word<'a>(ui: &mut Ui, cx: &mut AppCx, f: SavedFilter, on: bool) -> El<'a> {
    let th = *ui.theme();
    let fid = sub(id("library.filter"), f as u64);
    if ui.clicked(fid) {
        cx.msg(AppMsg::Library(Msg::Filter(f)));
    }
    let color = if on || ui.hovered(fid) { th.ink } else { th.ink(0.5) };
    row()
        .id(fid)
        .pad(6.0, 12.0, 6.0, 12.0)
        .radius(14.0)
        .bg(if on { th.ink(0.08) } else { engine::Color::TRANSPARENT })
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(f.label())
        .child(text(f.label(), TextStyle::albert(13.0, 600).color(color).lines(1)))
}

fn songs_bar<'a>(ui: &mut Ui, cx: &mut AppCx, any: bool) -> El<'a> {
    let (go, mix) = (id("library.play"), id("library.shuffle"));
    if any && ui.clicked(go) {
        cx.msg(AppMsg::Library(Msg::PlayAll));
    }
    if any && ui.clicked(mix) {
        cx.msg(AppMsg::Library(Msg::Shuffle));
    }
    let now = cx.state.pages.library.filter;
    let mut bar = row().w_full().align_center().gap(22.0).margin(22.0, 0.0, 18.0, 0.0);
    if any {
        bar = bar
            .child(text_action(ui, go, Some("play"), "Play all", true))
            .child(text_action(ui, mix, Some("shuffle"), "Shuffle", false));
    }
    bar = bar.child(spacer());
    let mut words = row().gap(4.0).align_center();
    for f in SavedFilter::EVERY {
        words = words.child(word(ui, cx, f, f == now));
    }
    bar.child(words)
}

fn restore<'a>(ui: &mut Ui, cx: &mut AppCx) -> Option<El<'a>> {
    let th = *ui.theme();
    let (title, line, buttons) = restore_card(&cx.state.data.restore)?;
    let mut actions = row().gap(10.0).align_center().no_shrink();
    for (n, b) in buttons.into_iter().enumerate() {
        let bid = sub(id("library.restore"), n as u64);
        if ui.clicked(bid) {
            cx.msg(AppMsg::Library(Msg::Restore(b.op)));
        }
        let lit = ui.hovered(bid);
        let (bg, fg) = if b.primary {
            (th.accent, th.on_accent)
        } else {
            (th.ink(if lit { 0.12 } else { 0.07 }), th.ink)
        };
        actions = actions.child(
            row()
                .id(bid)
                .pad(8.0, 16.0, 8.0, 16.0)
                .radius(18.0)
                .bg(bg)
                .cursor(Cursor::Pointer)
                .role(Role::Button)
                .label(b.label.clone())
                .child(text(b.label, TextStyle::albert(14.0, 600).color(fg).lines(1))),
        );
    }
    Some(
        row()
            .w_full()
            .align_center()
            .gap(16.0)
            .pad(18.0, 20.0, 18.0, 20.0)
            .radius(14.0)
            .bg(th.ink(0.05))
            .margin(0.0, 0.0, 18.0, 0.0)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(text(title, TextStyle::albert(16.0, 700).color(th.ink)))
                    .child(text(line, TextStyle::albert(14.0, 400).color(th.ink(0.6)))),
            )
            .child(actions),
    )
}

fn empty_text(state: &AppState) -> (&'static str, String) {
    match state.pages.library.filter {
        SavedFilter::NotCopied => (
            "Everything is copied",
            "Every saved song has a copy in your Music folder.".into(),
        ),
        SavedFilter::OnComputer => {
            let home = std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(PathBuf::from);
            let dir = state
                .data
                .folder
                .as_deref()
                .map(|d| with_tilde(d, home.as_deref()))
                .unwrap_or_default();
            (
                "No music files here",
                format!("Spotifry looks for songs in {dir} and every folder inside it."),
            )
        }
        SavedFilter::Lately => (
            "Nothing played lately",
            "Songs you play from Saved show up here.".into(),
        ),
        _ => (
            "Nothing saved yet",
            "Save a song from its menu, or with Save in Now playing. Saved songs play without the internet.".into(),
        ),
    }
}

fn note<'a>(ui: &Ui, title: &str, line: String) -> El<'a> {
    let th = *ui.theme();
    col()
        .pad(60.0, 0.0, 0.0, 46.0)
        .gap(6.0)
        .child(text(title.to_string(), TextStyle::albert(18.0, 700).color(th.ink)))
        .child(text(line, TextStyle::albert(15.0, 400).color(th.ink(0.6))))
}

type At = (f32, f32);

const COL_GAP: f32 = 28.0;
const CIRCLE: f32 = 150.0;

/// The right-click menu of a playlist card: Rename and Delete, which open 07's dialogs.
struct PlaylistMenu {
    id: PlaylistId,
    name: String,
    at: (f32, f32),
}

impl Overlay for PlaylistMenu {
    fn view(&mut self, ui: &mut Ui, cx: &mut AppCx) -> Option<engine::Overlay> {
        let oid = id("library.pmenu");
        let (rename, delete) = (sub(oid, 1), sub(oid, 2));
        let (pid, name) = (self.id, self.name.clone());
        let pick = |cx: &mut AppCx, d: Dialog| cx.msg(AppMsg::Run(Box::new(Effect::Dialog(d))));
        if ui.clicked(rename) {
            pick(cx, Dialog::RenamePlaylist(pid, name));
            return None;
        }
        if ui.clicked(delete) {
            pick(cx, Dialog::DeletePlaylist(pid));
            return None;
        }
        if ui.dismissed(oid) {
            return None;
        }
        let items = vec![
            menu_item(ui, rename, Some("edit"), "Rename", None, Tone::Plain),
            menu_item(ui, delete, None, "Delete", None, Tone::Danger),
        ];
        Some(engine::Overlay {
            id: oid,
            anchor: Anchor::Point(self.at.0, self.at.1),
            modal: true,
            veil: false,
            el: menu_panel(ui, sub(oid, 0), 200.0, items),
        })
    }
}

pub(crate) fn mosaic<'a>(ui: &mut Ui, cx: &AppCx, p: &store::PlaylistRow, size: f32) -> El<'a> {
    let th = *ui.theme();
    let custom = cx
        .store
        .covers
        .file(p.playlist.cover.as_deref())
        .map(|f| f.to_string_lossy().into_owned());
    if let Some(url) = custom {
        return cover(ui, Some(&url), size, 8.0, true);
    }
    let urls: Vec<Option<String>> = cx
        .state
        .data
        .cover_rows
        .iter()
        .filter(|(id, _)| *id == p.playlist.id)
        .take(4)
        .map(|(_, s)| s.thumbnail_url.clone())
        .collect();
    match urls.len() {
        0 => div()
            .size(size, size)
            .no_shrink()
            .radius(8.0)
            .bg(th.ink(0.06))
            .justify_center()
            .align_center()
            .child(icon("note", 34.0, th.ink(0.34))),
        // a playlist with fewer than four songs shows its first cover whole, as the mockup does
        n if n < 4 => cover(ui, urls[0].as_deref(), size, 8.0, true),
        _ => {
            let half = size / 2.0;
            let tile = |ui: &mut Ui, i: usize| cover(ui, urls[i].as_deref(), half, 0.0, true);
            let (a, b, c, d) = (tile(ui, 0), tile(ui, 1), tile(ui, 2), tile(ui, 3));
            col()
                .size(size, size)
                .no_shrink()
                .radius(8.0)
                .clip()
                .child(row().child(a).child(b))
                .child(row().child(c).child(d))
        }
    }
}

/// The dashed tile that opens the New playlist dialog.
pub(crate) fn new_tile<'a>(ui: &mut Ui, cx: &mut AppCx, tid: engine::Id, size: f32, words: &'static str) -> El<'a> {
    let th = *ui.theme();
    if ui.clicked(tid) {
        cx.msg(AppMsg::Library(Msg::NewPlaylist));
    }
    let lit = ui.hovered(tid);
    col()
        .id(tid)
        .min_w(0.0)
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(words)
        .child(
            div()
                .size(size, size)
                .no_shrink()
                .radius(8.0)
                .border_dashed(1.5, th.ink(if lit { 0.45 } else { 0.2 }), (6.0, 5.0))
                .justify_center()
                .align_center()
                .child(icon("plus", 30.0, if lit { th.ink } else { th.ink(0.5) })),
        )
        .child(text(words, TextStyle::albert(14.0, 600).color(th.ink).lines(1)).margin(12.0, 0.0, 0.0, 0.0))
        .child(text(
            "Name it, then add songs",
            TextStyle::albert(12.0, 400).color(th.ink(0.5)).lines(1),
        ))
}

pub(crate) fn playlist_card<'a>(
    ui: &mut Ui,
    cx: &mut AppCx,
    cid: engine::Id,
    p: &store::PlaylistRow,
    size: f32,
    line: String,
) -> El<'a> {
    let th = *ui.theme();
    let pid = p.playlist.id;
    let play = sub(cid, 1);
    if ui.clicked(play) {
        cx.msg(AppMsg::Library(Msg::PlayPlaylist(pid)));
    } else if ui.clicked(cid) {
        cx.msg(AppMsg::Library(Msg::OpenPlaylist(pid)));
    }
    if ui.context_clicked(cid) {
        let at = ui.pointer().unwrap_or_default();
        let name = p.playlist.name.clone();
        cx.overlays.open(Box::new(PlaylistMenu { id: pid, name, at }));
    }
    let mut art = div().size(size, size).no_shrink().child(mosaic(ui, cx, p, size));
    // the button sits on the card, so pointing at it must keep it shown or it blinks on and off
    if (ui.hovered(cid) || ui.hovered(play)) && p.song_count > 0 {
        art = art.child(div().absolute().right(10.0).bottom(10.0).child(round_button(
            ui,
            play,
            "play",
            40.0,
            Tone::Accent,
            "Play",
        )));
    }
    col()
        .id(cid)
        .min_w(0.0)
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(p.playlist.name.clone())
        .child(art)
        .child(
            text(
                p.playlist.name.clone(),
                TextStyle::albert(14.0, 600).color(th.ink).lines(1),
            )
            .margin(12.0, 0.0, 0.0, 0.0),
        )
        .child(text(line, TextStyle::albert(12.0, 400).color(th.ink(0.5)).lines(1)))
}

fn playlists_view<'a>(ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
    let th = *ui.theme();
    let imp = id("library.import");
    if ui.clicked(imp) {
        cx.msg(AppMsg::Library(Msg::Import));
    }
    let bar = row()
        .w_full()
        .align_center()
        .margin(22.0, 0.0, 18.0, 0.0)
        .child(text_action(ui, imp, Some("download"), "Import a playlist", true))
        .child(spacer())
        .child(text(
            "Recently played first",
            TextStyle::albert(13.0, 400).color(th.ink(0.45)).lines(1),
        ));
    let gid = id("library.playlists");
    let width = ui.rect(gid).map(|r| r.w);
    if width.is_none() {
        ui.keep_moving();
    }
    let size = ((width.unwrap_or(1000.0) - COL_GAP * 4.0) / 5.0).max(80.0);
    let state = cx.state;
    let list = playlist_order(state);
    let mut items = vec![new_tile(ui, cx, id("library.new_playlist"), size, "New playlist")];
    for (n, p) in list.iter().enumerate() {
        let cid = sub(id("library.playlist"), n as u64);
        items.push(playlist_card(ui, cx, cid, p, size, playlist_card_line(p)));
    }
    let mut page = col().w_full().child(bar).child(
        row()
            .passive(gid)
            .w_full()
            .grid(&[Track::MinZeroFr(1.0); 5])
            .gap_xy(30.0, COL_GAP)
            .children(items),
    );
    if list.is_empty() {
        page = page.child(note(
            ui,
            "No playlists yet",
            "Press New playlist, then add songs from the menu next to any song.".into(),
        ));
    }
    page
}

fn circle_cell<'a>(ui: &mut Ui, cid: engine::Id, art: El<'a>, name: &'a str, line: Option<&'a str>) -> El<'a> {
    let th = *ui.theme();
    col()
        .id(cid)
        .min_w(0.0)
        .align_center()
        .gap(4.0)
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(name)
        .child(art)
        .child(text(name, TextStyle::albert(14.0, 600).color(th.ink).lines(1)).margin(8.0, 0.0, 0.0, 0.0))
        .child_opt(line.map(|l| text(l, TextStyle::albert(12.0, 400).color(th.ink(0.5)).lines(1))))
}

fn artists_view<'a>(ui: &mut Ui, cx: &mut AppCx, rows: &'a [Song], picked: &'a [store::PickedArtist]) -> El<'a> {
    let th = *ui.theme();
    if cx.state.pages.library.picked != picked {
        cx.msg(AppMsg::Library(Msg::Ask(picked.to_vec())));
    }
    let mut cells = vec![];
    for (i, a) in picked.iter().enumerate() {
        let cid = sub(id("library.artist"), i as u64);
        if ui.clicked(cid) {
            cx.msg(AppMsg::Library(Msg::OpenArtist(i)));
        }
        let art = cover(ui, a.thumbnail_url.as_deref(), CIRCLE, CIRCLE / 2.0, true);
        cells.push(circle_cell(ui, cid, art, &a.name, None));
    }
    let add = id("library.pick_artists");
    if ui.clicked(add) {
        cx.msg(AppMsg::Library(Msg::PickArtists));
    }
    let lit = ui.hovered(add);
    let plus = div()
        .size(CIRCLE, CIRCLE)
        .no_shrink()
        .radius(CIRCLE / 2.0)
        .bg(th.ink(if lit { 0.1 } else { 0.06 }))
        .justify_center()
        .align_center()
        .child(icon("plus", 28.0, th.ink(0.7)));
    cells.push(circle_cell(
        ui,
        add,
        plus,
        "Pick artists",
        Some("more like these on Home"),
    ));
    let mut page = col().w_full().child(
        row()
            .w_full()
            .margin(28.0, 0.0, 0.0, 0.0)
            .grid(&[Track::MinZeroFr(1.0); 6])
            .gap_xy(22.0, 26.0)
            .children(cells),
    );
    if picked.is_empty() {
        return page;
    }
    page = page.child(
        row()
            .align_center()
            .gap(14.0)
            .margin(40.0, 0.0, 10.0, 0.0)
            .child(text(ARTISTS, TextStyle::manrope(20.0, 700).color(th.ink).lines(1)))
            .child(text(
                "new and popular songs",
                TextStyle::albert(13.0, 400).color(th.ink(0.45)).lines(1),
            )),
    );
    page.child(song_list(
        ui,
        cx,
        rows,
        false,
        &|s, _| AppMsg::Library(Msg::ArtistPlay(s.clone())),
        &|s, _, at| AppMsg::Library(Msg::ArtistMenu(s.clone(), at)),
    ))
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn folder_view<'a>(ui: &mut Ui, cx: &mut AppCx, rows: &'a [Song]) -> El<'a> {
    let th = *ui.theme();
    let pick = id("library.pick_folder");
    let (go, mix) = (id("library.folder_play"), id("library.folder_shuffle"));
    if ui.clicked(pick) {
        cx.msg(AppMsg::Library(Msg::PickFolder));
    }
    if !rows.is_empty() && ui.clicked(go) {
        cx.msg(AppMsg::Library(Msg::FolderPlayAll));
    }
    if !rows.is_empty() && ui.clicked(mix) {
        cx.msg(AppMsg::Library(Msg::FolderShuffle));
    }
    let path = cx
        .state
        .data
        .folder
        .as_deref()
        .map(|f| tilde(f, &home_dir()))
        .unwrap_or_default();
    let lit = ui.hovered(pick);
    let mut card = row()
        .w_full()
        .align_center()
        .gap(16.0)
        .margin(24.0, 0.0, 22.0, 0.0)
        .child(
            div()
                .size(46.0, 46.0)
                .no_shrink()
                .radius(10.0)
                .bg(th.ink(0.07))
                .justify_center()
                .align_center()
                .child(icon("folder", 22.0, th.ink(0.7))),
        )
        .child(
            col()
                .min_w(0.0)
                .child(text(path, TextStyle::albert(17.0, 600).color(th.ink).lines(1)))
                .child(text(
                    format!("{} on this computer", plural(rows.len(), "song", "songs")),
                    TextStyle::albert(13.0, 400).color(th.ink(0.5)).lines(1),
                )),
        )
        .child(
            text(
                "Pick another folder",
                TextStyle::albert(14.0, 600)
                    .color(if lit { th.accent.with_alpha(0.85) } else { th.accent })
                    .lines(1),
            )
            .id(pick)
            .margin(0.0, 0.0, 0.0, 8.0)
            .no_shrink()
            .cursor(Cursor::Pointer)
            .role(Role::Button)
            .label("Pick another folder"),
        )
        .child(spacer());
    if !rows.is_empty() {
        card = card.child(
            row()
                .gap(22.0)
                .align_center()
                .child(text_action(ui, go, Some("play"), "Play all", true))
                .child(text_action(ui, mix, Some("shuffle"), "Shuffle", false)),
        );
    }
    col().w_full().child(card).child(song_list(
        ui,
        cx,
        rows,
        false,
        &|_, i| AppMsg::Library(Msg::FolderPlay(i)),
        &|_, i, at| AppMsg::Library(Msg::FolderMenu(i, at)),
    ))
}

/// The virtual list of 06.12 rows; `play` and `menu` say which message a row's click and More send.
fn song_list<'a>(
    ui: &mut Ui,
    cx: &mut AppCx,
    rows: &'a [Song],
    songs_view: bool,
    play: &dyn Fn(&Song, usize) -> AppMsg,
    menu: &dyn Fn(&Song, usize, At) -> AppMsg,
) -> El<'a> {
    let st = cx.state;
    let (now, playing) = (st.player.current().map(|s| s.id.clone()), st.player.playing);
    let marks = songs_view && matches!(st.pages.library.filter, SavedFilter::All | SavedFilter::Saved);
    let list = VirtualList {
        id: scroll_id(st.nav.key()),
        count: rows.len(),
        columns: 1,
        row_height: ROW_H,
        gap: 0.0,
        overscan: 4,
    };
    ui.virtual_list(&list, |ui, i| {
        let s = &rows[i];
        let picks = &st.ui.picks;
        let args = SongRowArgs {
            id: sub(id("library.row"), i as u64),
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
            uncopied: (marks && !s.id.is_local()).then(|| st.pages.library.copied.get(&s.id) == Some(&false)),
            select: (songs_view && picks.active).then(|| picks.ids.contains(&i)),
            handle: false,
            with_cover: true,
            save_button: false,
            compact: false,
        };
        let (el, r) = song_row(ui, cx, &args);
        if r.play {
            cx.msg(play(s, i));
        }
        if songs_view {
            match r.pick {
                Some(false) => cx.msg(AppMsg::Picks(PicksMsg::Toggle(i))),
                Some(true) => cx.msg(AppMsg::Picks(PicksMsg::Range(i))),
                None => {}
            }
        }
        if let Some(at) = r.menu {
            cx.msg(menu(s, i, at));
        }
        el
    })
}

impl Page for LibraryPage {
    fn view<'a>(&'a mut self, ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
        let picked = cx.settings.picked_artists();
        self.refresh(cx, &picked);
        let head = header(ui, cx, self.view, self.all_count);
        match self.view {
            LibraryView::Songs => {}
            LibraryView::Playlists => return col().w_full().child(head).child(playlists_view(ui, cx)),
            LibraryView::Artists => {
                // the artists are read this frame, so the view owns them for the frame
                self.picked = picked;
                return col()
                    .w_full()
                    .child(head)
                    .child(artists_view(ui, cx, &self.rows, &self.picked));
            }
            LibraryView::Folder => return col().w_full().child(head).child(folder_view(ui, cx, &self.rows)),
        }
        let st = cx.state;
        let key = data_key(st);
        if st.pages.library.key != Some(key) {
            cx.msg(AppMsg::Library(Msg::Check(key)));
        }
        let rows: &'a [Song] = &self.rows;
        let looking = st.pages.library.checking && st.pages.library.filter == SavedFilter::NotCopied;
        let mut page = col().w_full().child(head).child(songs_bar(ui, cx, !rows.is_empty()));
        if !looking {
            page = page.child(select_line::view(ui, cx, rows, queue_name(st.pages.library.filter)));
        }
        page = page.child_opt(restore(ui, cx));
        if looking {
            return page.child(note(ui, "Checking…", String::new()));
        }
        if rows.is_empty() {
            let (t, l) = empty_text(st);
            return page.child(note(ui, t, l));
        }
        let body = song_list(
            ui,
            cx,
            rows,
            true,
            &|_, i| AppMsg::Library(Msg::Play(i)),
            &|_, i, at| AppMsg::Library(Msg::Menu(i, at)),
        );
        page.child(body).child(select_bar::view(ui, cx, rows))
    }
}
