//! The song menu and its sub-views: Add to a playlist and Sleep timer.

use super::dialogs::{NoteDialog, new_playlist_dialog};
use super::kit::Job;
use super::library::mosaic;
use super::share::{ShareDialog, ShareTarget};
use super::sleep_timer::{SLEEP_CHOICES, corner_sleep_tag, pick_sleep, running_choice, sleep_say, sleep_tag};
use super::speed_pitch::{SpeedPitchDialog, speed_pitch_label};
use super::trim::TrimDialog;
use crate::{AppCx, Overlay};
use audio::trim::TrimExt;
use audio::{Command, SleepCommand, SleepState};
use engine::widgets::{Tone, menu_back, menu_divider, menu_panel};
use engine::{Anchor, El, Id, Role, TextStyle, Ui, col, div, icon, id, row, sub, text};
use model::{QueueSong, Song, Trim};
use std::path::PathBuf;
use store::PlaylistRow;

const WIDTH: f32 = 290.0;
const NAME_CUT: usize = 30;

type Run = Box<dyn FnOnce(&mut AppCx) + Send>;

pub struct MenuExtra {
    pub label: String,
    pub danger: bool,
    pub run: Box<dyn FnOnce(&mut AppCx) + Send>,
}

/// One row of the main view.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuItem {
    PlayNext,
    AddToQueue,
    Divider,
    Save,
    RemoveFromSaved,
    SaveAndCopy,
    /// `None`: not copied yet; `Some(true)`: it is there; `Some(false)`: the copy failed.
    CopyToMusic(Option<bool>),
    AddToPlaylist,
    Share,
    Note,
    /// The caller's row, by place in `SongMenu::extras`.
    Extra(usize),
    SleepTimer,
    SpeedPitch,
    TrimSong,
    NotThisSong,
}

/// What decides which rows show and what they say.
#[derive(Debug, Clone)]
pub struct MenuFacts {
    pub playing_this: bool,
    /// The song waits later in the queue.
    pub waiting: bool,
    pub queue_empty: bool,
    pub local: bool,
    pub saved: bool,
    pub copied: Option<bool>,
    pub has_note: bool,
    pub extras: usize,
    pub suggested: bool,
    pub position_ms: u32,
    pub whole_ms: u32,
    pub trim: Option<Trim>,
    pub sleep_tag: Option<String>,
    pub speed_label: Option<String>,
}

pub fn menu_items(f: &MenuFacts) -> Vec<MenuItem> {
    use MenuItem::*;
    let mut v = vec![];
    if !f.playing_this {
        v.push(PlayNext);
        if !f.waiting {
            v.push(AddToQueue);
        }
    }
    if !v.is_empty() {
        v.push(Divider);
    }
    if !f.local {
        if !f.saved {
            v.extend([Save, SaveAndCopy]);
        } else {
            v.extend([RemoveFromSaved, CopyToMusic(f.copied)]);
        }
    }
    v.extend([AddToPlaylist, Share, Note]);
    v.extend((0..f.extras).map(Extra));
    if f.playing_this {
        v.extend([Divider, SleepTimer, SpeedPitch, TrimSong]);
    }
    if f.suggested {
        v.extend([Divider, NotThisSong]);
    }
    v
}

/// The words of a row and its value at the right. `Extra` rows are the caller's words.
pub fn item_label(item: &MenuItem, f: &MenuFacts) -> (String, Option<String>) {
    use MenuItem::*;
    let (label, value) = match item {
        PlayNext => ("Play next", None),
        AddToQueue => ("Add to queue", None),
        Save => ("Save", None),
        RemoveFromSaved => ("Remove from saved", None),
        SaveAndCopy => ("Save and copy to Music folder", None),
        CopyToMusic(None) => ("Copy to Music folder", None),
        CopyToMusic(Some(true)) => ("In your Music folder", None),
        CopyToMusic(Some(false)) => ("Couldn't copy it", None),
        AddToPlaylist => ("Add to a playlist", None),
        Share => ("Share…", None),
        Note => (if f.has_note { "Edit note" } else { "Add a note" }, None),
        SleepTimer => ("Sleep timer", f.sleep_tag.clone()),
        SpeedPitch => ("Speed and pitch", f.speed_label.clone()),
        TrimSong => ("Trim", f.trim.map(|t| t.note(f.whole_ms))),
        NotThisSong => ("Not this song", None),
        Divider | Extra(_) => ("", None),
    };
    (label.to_string(), value)
}

fn icon_of(item: &MenuItem) -> Option<&'static str> {
    use MenuItem::*;
    Some(match item {
        PlayNext => "queue",
        AddToQueue => "list",
        Save | SaveAndCopy => "download",
        RemoveFromSaved => "saved",
        CopyToMusic(_) => "folder",
        AddToPlaylist => "playlists",
        Share => "share",
        Note => "note",
        SleepTimer => "moon",
        SpeedPitch => "gauge",
        TrimSong => "cut",
        NotThisSong => "not-in",
        Divider | Extra(_) => return None,
    })
}

/// "Added to Gym"; a long name is cut to 30 characters and an ellipsis.
pub fn added_toast(name: &str) -> String {
    if name.chars().count() > NAME_CUT {
        format!("Added to {}…", name.chars().take(NAME_CUT).collect::<String>())
    } else {
        format!("Added to {name}")
    }
}

/// "29:12 left", "1.25× · +2": 06 draws them beside the corner player.
pub fn corner_tags(cx: &AppCx) -> Vec<String> {
    let s = cx.sound();
    corner_sleep_tag(&cx.state.detail)
        .into_iter()
        .chain(speed_pitch_label(s.speed, s.pitch))
        .collect()
}

// the queue place the menu's song has: the playing one, else the first copy waiting after it
fn queue_index(cx: &AppCx, song: &Song) -> Option<usize> {
    let p = &cx.state.player;
    if p.current().is_some_and(|c| c.id == song.id) {
        return Some(p.index);
    }
    (p.index + 1..p.queue.len()).find(|&i| p.queue[i].id == song.id)
}

fn play_next(cx: &mut AppCx, song: &Song) {
    let p = &cx.state.player;
    if p.queue.is_empty() {
        return play_alone(cx, song);
    }
    // a copy that waits moves up, it does not double
    let waiting: Vec<usize> = (p.index + 1..p.queue.len())
        .rev()
        .filter(|&i| p.queue[i].id == song.id)
        .collect();
    for index in waiting {
        cx.send(Command::Remove {
            index,
            id: song.id.clone(),
        });
    }
    cx.send(Command::PlayNext(vec![QueueSong::from(song.clone())]));
}

fn add_to_queue(cx: &mut AppCx, song: &Song) {
    if cx.state.player.queue.is_empty() {
        play_alone(cx, song);
    } else {
        cx.send(Command::AddToQueue(vec![QueueSong::from(song.clone())]));
    }
}

fn play_alone(cx: &AppCx, song: &Song) {
    cx.send(Command::PlayList {
        songs: vec![QueueSong::from(song.clone())],
        start: 0,
        from: None,
    });
}

fn not_this_song(cx: &mut AppCx, song: &Song) {
    cx.settings.set_not_suggested(&song.id.0, true);
    if let Some(index) = queue_index(cx, song) {
        cx.send(Command::Remove {
            index,
            id: song.id.clone(),
        });
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn add_to_playlist(cx: &mut AppCx, p: &PlaylistRow, song: &Song) {
    let pid = p.playlist.id;
    let already = cx.db.playlists_with(&song.id.0).is_ok_and(|l| l.contains(&pid));
    let added = cx
        .db
        .upsert_song(song)
        .and_then(|()| cx.db.add_to_playlist(pid, &song.id.0, now_ms()));
    if added.is_err() {
        return;
    }
    let (db, sid) = (cx.db.clone(), song.id.0.clone());
    let text = added_toast(&p.playlist.name);
    if already {
        cx.toasts.show(text, None);
    } else {
        cx.toasts.show_undo(
            text,
            move |_| {
                let _ = db.remove_from_playlist(pid, &sid);
            },
            |_, _| {},
        );
    }
}

/// Copies the saved file into the Music folder, off the UI thread.
fn export(db: store::Db, song: Song) -> Option<PathBuf> {
    let row = db.song(&song.id.0).ok().flatten()?;
    let music = platform::files::user_folder(platform::files::UserFolder::Music);
    store::export_to_music(
        &music,
        row.file_path.as_deref()?,
        &song.title,
        &song.artist,
        row.thumb_path.as_deref(),
    )
}

enum View {
    Main,
    Lists,
    Sleep,
}

enum Flow {
    Close,
    Stay,
    Go(View),
}

pub struct SongMenu {
    song: Song,
    extras: Vec<MenuExtra>,
    runs: Vec<Option<Run>>,
    at: (f32, f32),
    view: View,
    started: bool,
    copied: Option<bool>,
    has_note: bool,
    copy: Option<Job<Option<PathBuf>>>,
    lists: Vec<PlaylistRow>,
    // set while a view is redrawn in the same frame as the click that changed it, so that click counts once
    redraw: bool,
}

impl SongMenu {
    /// Opens at `at`.
    pub fn new(song: Song, extra: Vec<MenuExtra>, at: (f32, f32)) -> Self {
        let mut extras = extra;
        let runs = extras
            .iter_mut()
            .map(|e| Some(std::mem::replace(&mut e.run, Box::new(|_| {}))))
            .collect();
        Self {
            song,
            extras,
            runs,
            at,
            view: View::Main,
            started: false,
            copied: None,
            has_note: false,
            copy: None,
            lists: vec![],
            redraw: false,
        }
    }

    fn hit(&self, ui: &Ui, id: Id) -> bool {
        !self.redraw && ui.clicked(id)
    }

    // what the database and disk say, read once when the menu first draws
    fn start(&mut self, cx: &AppCx) {
        self.started = true;
        self.has_note = cx.db.note(&self.song.id.0).ok().flatten().is_some();
        let saved = cx.state.data.saved_ids.contains(&self.song.id);
        let row = cx.db.song(&self.song.id.0).ok().flatten();
        if let (true, Some(file)) = (saved, row.and_then(|r| r.file_path)) {
            let music = platform::files::user_folder(platform::files::UserFolder::Music);
            if store::copied_file(&music, &file, &self.song.title, &self.song.artist).is_some() {
                self.copied = Some(true);
            }
        }
    }

    fn facts(&self, cx: &AppCx) -> MenuFacts {
        let st = &cx.state;
        let index = queue_index(cx, &self.song);
        let playing_this = st.player.current().is_some_and(|c| c.id == self.song.id);
        MenuFacts {
            playing_this,
            waiting: index.is_some() && !playing_this,
            queue_empty: st.player.queue.is_empty(),
            local: self.song.id.is_local(),
            saved: st.data.saved_ids.contains(&self.song.id),
            copied: self.copied,
            has_note: self.has_note,
            extras: self.extras.len(),
            suggested: index.is_some_and(|i| st.detail.suggested.get(i).copied().unwrap_or(false)),
            position_ms: st.position_ms as u32,
            whole_ms: st.detail.whole_ms as u32,
            trim: st.detail.trim,
            sleep_tag: sleep_tag(&st.detail),
            speed_label: speed_pitch_label(st.sound.speed, st.sound.pitch),
        }
    }

    fn run_item(&mut self, cx: &mut AppCx, item: &MenuItem) -> Flow {
        use MenuItem::*;
        let song = self.song.clone();
        let open = |cx: &mut AppCx, o: Box<dyn Overlay>| cx.overlays.open(o);
        match item {
            PlayNext => play_next(cx, &song),
            AddToQueue => add_to_queue(cx, &song),
            Save => {
                let dl = cx.downloads.clone();
                cx.rt.spawn(async move { dl.save(song, false, false).await });
            }
            RemoveFromSaved => {
                let (dl, sid) = (cx.downloads.clone(), song.id.0.clone());
                cx.rt.spawn(async move { dl.remove(&sid).await });
            }
            SaveAndCopy => {
                let (dl, db) = (cx.downloads.clone(), cx.db.clone());
                cx.rt.spawn(async move {
                    dl.save(song.clone(), false, false).await;
                    let _ = tokio::task::spawn_blocking(move || export(db, song)).await;
                });
            }
            CopyToMusic(Some(true)) => return Flow::Stay,
            CopyToMusic(_) => {
                if self.copy.is_none() {
                    let db = cx.db.clone();
                    self.copy = Some(Job::spawn(cx, async move {
                        tokio::task::spawn_blocking(move || export(db, song))
                            .await
                            .ok()
                            .flatten()
                    }));
                }
                return Flow::Stay;
            }
            AddToPlaylist => {
                self.lists = cx.db.playlists().unwrap_or_default();
                return Flow::Go(View::Lists);
            }
            SleepTimer => return Flow::Go(View::Sleep),
            Share => open(cx, Box::new(ShareDialog::new(ShareTarget::song(&song)))),
            Note => {
                let had = cx.db.note(&song.id.0).ok().flatten().unwrap_or_default();
                open(cx, Box::new(NoteDialog::new(&song, &had)));
            }
            SpeedPitch => open(cx, Box::new(SpeedPitchDialog::new(cx))),
            TrimSong => {
                if let Some(d) = TrimDialog::new(cx) {
                    open(cx, Box::new(d));
                }
            }
            NotThisSong => not_this_song(cx, &song),
            Extra(i) => {
                if let Some(run) = self.runs.get_mut(*i).and_then(Option::take) {
                    run(cx);
                }
            }
            Divider => return Flow::Stay,
        }
        Flow::Close
    }

    fn main_view(&mut self, ui: &mut Ui, cx: &mut AppCx, oid: Id) -> Result<Vec<El<'static>>, Flow> {
        let facts = self.facts(cx);
        let items = menu_items(&facts);
        let mut els = vec![];
        for (n, item) in items.iter().enumerate() {
            let iid = sub(oid, 10 + n as u64);
            if matches!(item, MenuItem::Divider) {
                els.push(menu_divider());
                continue;
            }
            if self.hit(ui, iid) {
                return Err(self.run_item(cx, item));
            }
            let (label, value, tone, ic) = match item {
                MenuItem::Extra(i) => {
                    let e = &self.extras[*i];
                    (
                        e.label.clone(),
                        None,
                        if e.danger { Tone::Danger } else { Tone::Plain },
                        None,
                    )
                }
                _ => {
                    let (l, v) = item_label(item, &facts);
                    (l, v, Tone::Plain, icon_of(item))
                }
            };
            let sub_view = matches!(item, MenuItem::AddToPlaylist | MenuItem::SleepTimer);
            els.push(item_el(ui, iid, ic, &label, value.as_deref(), tone, sub_view));
        }
        Ok(els)
    }

    fn lists_view(&mut self, ui: &mut Ui, cx: &mut AppCx, oid: Id) -> Result<Vec<El<'static>>, Flow> {
        let (back, new) = (sub(oid, 1), sub(oid, 2));
        if self.hit(ui, back) {
            return Err(Flow::Go(View::Main));
        }
        if self.hit(ui, new) {
            cx.overlays
                .open(Box::new(new_playlist_dialog(Some(self.song.clone()), false)));
            return Err(Flow::Close);
        }
        let th = *ui.theme();
        let mut els = vec![
            menu_back(ui, back, "Add to a playlist"),
            item_el(ui, new, Some("plus"), "New playlist…", None, Tone::Accent, false),
            menu_divider(),
        ];
        for (n, p) in self.lists.iter().enumerate() {
            let iid = sub(oid, 100 + n as u64);
            if self.hit(ui, iid) {
                add_to_playlist(cx, p, &self.song);
                return Err(Flow::Close);
            }
            let lit = if ui.hovered(iid) { 1.0 } else { 0.0 };
            let count = format!("{} songs", p.song_count);
            els.push(
                row()
                    .id(iid)
                    .gap(12.0)
                    .pad(7.0, 12.0, 7.0, 12.0)
                    .radius(8.0)
                    .bg(th.ink(0.07 * lit))
                    .ring_inside()
                    .role(Role::MenuItem)
                    .label(p.playlist.name.clone())
                    .child(mosaic(ui, cx, p, 32.0))
                    .child(
                        col()
                            .w(200.0)
                            .child(text(
                                p.playlist.name.clone(),
                                TextStyle::albert(14.0, 400).color(th.ink).lines(1),
                            ))
                            .child(text(count, TextStyle::albert(12.0, 400).color(th.ink(0.45)).lines(1))),
                    ),
            );
        }
        Ok(els)
    }

    fn sleep_view(&mut self, ui: &mut Ui, cx: &mut AppCx, oid: Id) -> Result<Vec<El<'static>>, Flow> {
        let (back, off) = (sub(oid, 1), sub(oid, 2));
        if self.hit(ui, back) {
            return Err(Flow::Go(View::Main));
        }
        if self.hit(ui, off) {
            cx.send(Command::Sleep(SleepCommand::Off));
            return Err(Flow::Close);
        }
        let d = &cx.state.detail;
        let running = running_choice(d);
        let mut els = vec![menu_back(ui, back, "Sleep timer"), note_el(ui, &sleep_say(d))];
        if d.sleep != SleepState::Off {
            els.push(item_el(ui, off, None, "Turn off timer", None, Tone::Danger, false));
        }
        for (i, (label, _)) in SLEEP_CHOICES.iter().enumerate() {
            let iid = sub(oid, 10 + i as u64);
            if self.hit(ui, iid) {
                pick_sleep(cx, i);
                return Err(Flow::Close);
            }
            let tone = if running == Some(i) { Tone::Accent } else { Tone::Plain };
            els.push(item_el(ui, iid, None, label, None, tone, false));
        }
        Ok(els)
    }
}

// menu_item and menu_note take borrowed words; a menu with a playlist's name or a clock in it needs owned ones
fn item_el(
    ui: &Ui,
    iid: Id,
    icon_name: Option<&'static str>,
    label: &str,
    value: Option<&str>,
    tone: Tone,
    chevron: bool,
) -> El<'static> {
    let th = *ui.theme();
    let lit = if ui.hovered(iid) || (ui.is_focused(iid) && ui.keyboard_mode()) {
        1.0
    } else {
        0.0
    };
    let ink = match tone {
        Tone::Accent => th.accent,
        Tone::Danger => th.danger,
        Tone::Plain | Tone::Ink => th.ink,
    };
    let right = TextStyle::albert(13.0, 400).color(th.ink(0.45)).tabular().lines(1);
    row()
        .id(iid)
        .gap(12.0)
        .pad(9.0, 12.0, 9.0, 12.0)
        .radius(8.0)
        .bg(th.ink(0.07 * lit))
        .ring_inside()
        .role(Role::MenuItem)
        .label(label.to_string())
        .child_opt(icon_name.map(|n| icon(n, 17.0, th.ink(0.6))))
        .child(text(
            label.to_string(),
            TextStyle::albert(14.0, 400).color(ink).lines(1),
        ))
        .child_opt(value.map(|v| text(v.to_string(), right).ml_auto().no_shrink()))
        .child_opt(chevron.then(|| {
            let c = icon("chevron", 14.0, th.ink(0.45));
            if value.is_some() { c } else { c.ml_auto() }
        }))
}

fn note_el(ui: &Ui, words: &str) -> El<'static> {
    let style = TextStyle::albert(12.5, 400)
        .color(ui.theme().ink(0.5))
        .line_height(1.45);
    div().pad(2.0, 12.0, 8.0, 12.0).child(text(words.to_string(), style))
}

impl Overlay for SongMenu {
    fn view(&mut self, ui: &mut Ui, cx: &mut AppCx) -> Option<engine::Overlay> {
        let oid = id("song_menu");
        if !self.started {
            self.start(cx);
        }
        if let Some(done) = self.copy.as_mut().and_then(Job::take) {
            self.copy = None;
            self.copied = Some(done.is_some());
        }
        if ui.dismissed(oid) {
            return None;
        }
        let built = match self.view {
            View::Main => self.main_view(ui, cx, oid),
            View::Lists => self.lists_view(ui, cx, oid),
            View::Sleep => self.sleep_view(ui, cx, oid),
        };
        let els = match built {
            Ok(els) => els,
            Err(Flow::Close) => return None,
            Err(flow) => {
                if let Flow::Go(v) = flow {
                    self.view = v;
                }
                // the view draws again at once, not a frame later, without the click that just ran
                self.redraw = true;
                let shown = self.view(ui, cx);
                self.redraw = false;
                return shown;
            }
        };
        Some(engine::Overlay {
            id: oid,
            anchor: Anchor::Point(self.at.0, self.at.1),
            modal: true,
            veil: false,
            el: menu_panel(ui, sub(oid, 0), WIDTH, els),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{self, fake_state, song};
    use tokio::sync::mpsc::unbounded_channel;

    fn facts() -> MenuFacts {
        MenuFacts {
            playing_this: false,
            waiting: false,
            queue_empty: false,
            local: false,
            saved: false,
            copied: None,
            has_note: false,
            extras: 0,
            suggested: false,
            position_ms: 0,
            whole_ms: 0,
            trim: None,
            sleep_tag: None,
            speed_label: None,
        }
    }

    /// Runs `f` over a queue of these ids (the second is playing) and returns what it sent the player.
    fn sent(ids: &[&str], index: usize, f: impl FnOnce(&mut AppCx)) -> Vec<Command> {
        let mut st = fake_state();
        st.player.queue = ids.iter().map(|i| song(i)).collect();
        st.player.index = index;
        st.detail.suggested = ids.iter().map(|i| *i == "x").collect();
        testkit::with_state_cx(&st, |cx| {
            let (tx, mut rx) = unbounded_channel();
            cx.player.commands = tx;
            f(cx);
            std::iter::from_fn(|| rx.try_recv().ok()).collect()
        })
    }

    #[test]
    fn not_playing_not_saved() {
        use MenuItem::*;
        assert_eq!(
            menu_items(&facts()),
            vec![
                PlayNext,
                AddToQueue,
                Divider,
                Save,
                SaveAndCopy,
                AddToPlaylist,
                Share,
                Note
            ]
        );
    }

    #[test]
    fn saved_shows_copy_state() {
        let f = MenuFacts {
            saved: true,
            copied: Some(true),
            ..facts()
        };
        assert!(menu_items(&f).contains(&MenuItem::RemoveFromSaved));
        let words = |c| item_label(&MenuItem::CopyToMusic(c), &facts()).0;
        assert_eq!(words(Some(true)), "In your Music folder");
        assert_eq!(words(Some(false)), "Couldn't copy it");
        assert_eq!(words(None), "Copy to Music folder");
    }

    #[test]
    fn local_song_cannot_be_saved() {
        let f = MenuFacts { local: true, ..facts() };
        assert!(
            !menu_items(&f)
                .iter()
                .any(|i| matches!(i, MenuItem::Save | MenuItem::SaveAndCopy | MenuItem::RemoveFromSaved))
        );
    }

    #[test]
    fn waiting_song_has_no_add_to_queue() {
        let f = MenuFacts {
            waiting: true,
            ..facts()
        };
        assert!(!menu_items(&f).contains(&MenuItem::AddToQueue));
    }

    #[test]
    fn playing_song() {
        use MenuItem::*;
        let f = MenuFacts {
            playing_this: true,
            position_ms: 84_000,
            whole_ms: 200_000,
            sleep_tag: Some("29:12 left".into()),
            suggested: true,
            ..facts()
        };
        let items = menu_items(&f);
        assert!(!items.contains(&PlayNext));
        assert_eq!(
            items[items.len() - 6..].to_vec(),
            vec![Divider, SleepTimer, SpeedPitch, TrimSong, Divider, NotThisSong]
        );
        assert_eq!(item_label(&SleepTimer, &f).1.as_deref(), Some("29:12 left"));
    }

    #[test]
    fn trim_row() {
        let f = MenuFacts {
            playing_this: true,
            trim: Some(Trim {
                start_ms: 15_000,
                end_ms: Some(220_000),
            }),
            whole_ms: 240_000,
            ..facts()
        };
        assert!(menu_items(&f).contains(&MenuItem::TrimSong));
        assert_eq!(
            item_label(&MenuItem::TrimSong, &f),
            ("Trim".into(), Some("plays 0:15 to 3:40".into()))
        );
        assert!(
            !menu_items(&facts()).contains(&MenuItem::TrimSong),
            "only the playing song"
        );
    }

    #[test]
    fn play_next_moves_waiting_copies() {
        let x = song("x");
        let got = sent(&["a", "b", "c", "x", "d", "x"], 1, |cx| play_next(cx, &x));
        let id = x.id.clone();
        assert_eq!(
            got,
            vec![
                Command::Remove {
                    index: 5,
                    id: id.clone()
                },
                Command::Remove { index: 3, id },
                Command::PlayNext(vec![QueueSong::from(x)]),
            ]
        );
    }

    #[test]
    fn empty_queue_plays_it() {
        let x = song("x");
        let play = vec![Command::PlayList {
            songs: vec![QueueSong::from(x.clone())],
            start: 0,
            from: None,
        }];
        assert_eq!(sent(&[], 0, |cx| play_next(cx, &x)), play);
        assert_eq!(sent(&[], 0, |cx| add_to_queue(cx, &x)), play);
    }

    #[test]
    fn long_playlist_name_toast_is_cut() {
        assert_eq!(added_toast(&"a".repeat(120)), format!("Added to {}…", "a".repeat(30)));
        assert_eq!(added_toast("Gym"), "Added to Gym");
    }

    #[test]
    fn not_this_song() {
        let x = song("x");
        let (got, hidden) = {
            let mut hidden = false;
            let got = sent(&["a", "b", "x"], 1, |cx| {
                super::not_this_song(cx, &x);
                hidden = cx.settings.not_suggested().contains("x");
            });
            (got, hidden)
        };
        assert!(hidden);
        assert_eq!(
            got,
            vec![Command::Remove {
                index: 2,
                id: x.id.clone()
            }]
        );
    }

    #[test]
    fn picking_a_playlist_adds_the_song_with_undo() {
        testkit::with_fake_cx(|cx| {
            let pid = cx.db.create_playlist("Gym", 1).unwrap();
            let rows = cx.db.playlists().unwrap();
            add_to_playlist(cx, &rows[0], &song("a"));
            assert_eq!(cx.db.playlists_with("a").unwrap(), vec![pid]);
            assert_eq!(cx.toasts.current(), Some("Added to Gym"));
        });
    }

    #[test]
    fn every_view_draws() {
        testkit::with_fake_cx(|cx| {
            let mut ui = engine::testing::ui_only();
            let mut menu = SongMenu::new(song("a"), vec![], (10.0, 10.0));
            assert!(menu.view(&mut ui, cx).is_some());
            menu.view = View::Lists;
            assert!(menu.view(&mut ui, cx).is_some());
            menu.view = View::Sleep;
            assert!(menu.view(&mut ui, cx).is_some());
        });
    }

    #[test]
    fn corner_tags_show_only_what_is_set() {
        testkit::with_fake_cx(|cx| assert!(corner_tags(cx).is_empty()));
    }
}
