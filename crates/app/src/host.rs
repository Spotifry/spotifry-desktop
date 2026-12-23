//! One context for 06's views and 07's and 08's pages.

use crate::pages::settings::{RemovalQuestion, SETTLE};
use crate::pages::toast::Toasts;
use crate::window::host::menu_extra;
use crate::{AppState, Dialog, Msg, NavMsg, Route, Services, ShellMsg};
use std::sync::Arc;

pub trait Page {
    fn view<'a>(&'a mut self, ui: &mut engine::Ui, cx: &mut AppCx) -> engine::El<'a>;
}

/// `None`: closed, the host drops it.
pub trait Overlay {
    fn view(&mut self, ui: &mut engine::Ui, cx: &mut AppCx) -> Option<engine::Overlay>;

    /// Something the page is in the middle of: a new song leaves it open, and leaving the page closes it.
    fn belongs_to_page(&self) -> bool {
        false
    }
}

#[derive(Default)]
pub struct Overlays {
    list: Vec<Box<dyn Overlay>>,
    /// Not in the list, so nothing that closes overlays closes it.
    removal: RemovalQuestion,
    /// The question covered the list in the last frame.
    covered: bool,
    /// When the list came back from under the question.
    back_at: Option<f32>,
}

impl Overlays {
    pub fn open(&mut self, o: Box<dyn Overlay>) {
        self.list.push(o);
    }

    pub fn is_open(&self) -> bool {
        !self.list.is_empty() || self.removal.is_open()
    }

    pub fn close_all(&mut self) {
        self.list.clear();
    }

    pub(crate) fn song_changed(&mut self) {
        self.list.retain(|o| o.belongs_to_page());
    }

    pub(crate) fn page_left(&mut self) {
        self.list.retain(|o| !o.belongs_to_page());
        // asked again by the next frame that has room for it: the mini player has none
        self.removal = RemovalQuestion::default();
    }

    /// Whether the question about removing things is up.
    pub(crate) fn asks_removal(&self) -> bool {
        self.removal.is_open()
    }

    /// Places each open overlay on `ui`, dropping the ones that closed.
    pub fn draw(&mut self, ui: &mut engine::Ui, cx: &mut AppCx) {
        self.list.retain_mut(|o| match o.view(ui, cx) {
            Some(shown) => {
                ui.overlay(shown);
                true
            }
            None => false,
        });
    }
}

/// Draws every open overlay; ones opened while drawing join the list after them.
pub(crate) fn draw_overlays(ui: &mut engine::Ui, cx: &mut AppCx) {
    let mut open = std::mem::take(&mut *cx.overlays);
    // alone: Enter would also reach a dialog under it
    match open.removal.view(ui, cx) {
        Some(question) => {
            open.covered = true;
            ui.overlay(question);
        }
        None => {
            if std::mem::take(&mut open.covered) {
                open.back_at = Some(ui.time());
                ui.blur();
            }
            // the rest of a double click on the question is no answer to a dialog in its place
            if !open.list.is_empty() && open.back_at.is_some_and(|at| ui.time() - at < SETTLE) {
                ui.drop_answer();
            }
            open.draw(ui, cx);
        }
    }
    open.list.append(&mut cx.overlays.list);
    *cx.overlays = open;
}

/// Navigation asked for during a frame, run through `update` after it.
pub struct NavCtl {
    current: Route,
    queued: Vec<NavMsg>,
}

impl NavCtl {
    pub fn go(&mut self, r: Route) {
        self.queued.push(NavMsg::Go(r));
    }

    pub fn back(&mut self) {
        self.queued.push(NavMsg::Back);
    }

    pub fn forward(&mut self) {
        self.queued.push(NavMsg::Forward);
    }

    #[cfg(test)]
    pub(crate) fn queued(&self) -> &[NavMsg] {
        &self.queued
    }

    /// The route this frame draws; a `go` shows from the next frame.
    pub fn current(&self) -> &Route {
        &self.current
    }
}

/// `'a` is what the frame's elements may borrow (the state); `'w` the window, which lives only for the frame call.
/// `win` is `None` in tests: an `engine::WindowCtl` can't be made without a window.
pub struct AppCx<'a, 'w> {
    pub settings: store::Settings,
    pub db: store::Db,
    pub store: store::Store,
    pub sources: Arc<sources::Sources>,
    pub player: audio::PlayerHandle,
    pub lyrics: Arc<dyn sources::LyricsLookup>,
    pub catalog: Arc<dyn sources::Catalog>,
    pub radio: Arc<dyn sources::RadioLookup>,
    pub downloads: Arc<audio::Downloads>,
    pub bulk: audio::saving::bulk::BulkSave,
    pub folder: Arc<audio::MusicFolder>,
    pub replay: Arc<audio::stream::replay::ReplayStore>,
    pub import: Arc<sources::PlaylistImport>,
    pub sync: crate::PhoneSync,
    pub state: &'a AppState,
    pub nav: NavCtl,
    pub overlays: &'a mut Overlays,
    pub toasts: &'a mut Toasts,
    pub rt: tokio::runtime::Handle,
    pub win: Option<&'w mut engine::WindowCtl>,
    pub add_ons: Option<Arc<sources::lossless::AddOns>>,
    pub real: Option<Arc<sources::Sources>>,
    open: platform::updates::Opener,
    pub(crate) post: crate::Post,
    pub bottom_inset: f32,
    /// The page host's kept pages, for `window::host::view`; `None` outside the frame's view.
    pub(crate) host: Option<&'a mut crate::window::host::PageHost>,
    /// The desktop pieces; `None` in tests.
    pub(crate) desktop: Option<&'a crate::desktop::DesktopServices>,
    for_you: Arc<store::ForYouShelf<crate::wiring::SimilarAdapter>>,
    queued: Vec<Msg>,
}

impl<'a, 'w> AppCx<'a, 'w> {
    pub(crate) fn new(
        s: &Services,
        state: &'a AppState,
        overlays: &'a mut Overlays,
        toasts: &'a mut Toasts,
        win: Option<&'w mut engine::WindowCtl>,
    ) -> Self {
        Self {
            settings: s.store.settings.clone(),
            db: s.store.db.clone(),
            store: s.store.clone(),
            sources: s.sources.clone(),
            player: s.player.clone(),
            lyrics: s.lyrics.clone(),
            catalog: s.catalog.clone(),
            radio: s.radio.clone(),
            downloads: s.downloads.clone(),
            bulk: s.bulk.clone(),
            folder: s.folder.clone(),
            replay: s.replay.clone(),
            import: s.import.clone(),
            sync: s.sync.clone(),
            state,
            nav: NavCtl {
                current: state.nav.current().clone(),
                queued: vec![],
            },
            overlays,
            toasts,
            rt: s.rt.clone(),
            win,
            add_ons: s.add_ons.clone(),
            real: s.real.clone(),
            open: s.open_url.clone(),
            post: s.post.clone(),
            bottom_inset: 0.0,
            host: None,
            desktop: None,
            for_you: s.for_you.clone(),
            queued: vec![],
        }
    }

    /// What the frame asked for, navigation first.
    pub(crate) fn into_queued(self) -> Vec<Msg> {
        let mut out: Vec<Msg> = self.nav.queued.into_iter().map(Msg::Nav).collect();
        out.extend(self.queued);
        out
    }
}

impl AppCx<'_, '_> {
    #[cfg(test)]
    pub(crate) fn take_queued_for_test(&mut self) -> Vec<Msg> {
        std::mem::take(&mut self.queued)
    }

    /// Queued, run through `update` after the frame.
    pub fn msg(&mut self, m: Msg) {
        self.queued.push(m);
    }

    pub fn send(&self, c: audio::Command) {
        self.player.send(c);
    }

    pub fn redraw(&self) {
        if let Some(w) = &self.win {
            w.waker().wake();
        }
    }

    pub fn reduce_motion(&self) -> bool {
        self.settings.reduce_motion()
    }

    pub fn quit(&mut self) {
        self.msg(Msg::Quit);
    }

    /// Empty until the shelf is filled.
    pub fn for_you(&self) -> Vec<model::Song> {
        self.for_you.shown().borrow().clone().unwrap_or_default()
    }

    /// Tells the For you shelf whether Home is on screen.
    pub fn for_you_visible(&self, on: bool) {
        self.for_you.home_visible(on);
    }

    /// The For you row was hovered or clicked: a new list waits until Home is left.
    pub fn for_you_touched(&self) {
        self.for_you.row_touched();
    }

    pub fn show_keys(&mut self) {
        self.msg(Msg::Shell(ShellMsg::ShowKeys(true)));
    }

    pub fn open_url(&self, url: &str) {
        (self.open)(url);
    }

    pub fn sound(&self) -> &audio::SoundSettings {
        &self.state.sound
    }

    /// The player always gets `s`; `save` also writes it to settings.json. The state follows after the frame.
    pub fn set_sound(&mut self, s: audio::SoundSettings, save: bool) {
        if save {
            let mut prefs = self.prefs();
            s.write(&mut prefs);
            audio::Prefs::save(&mut prefs);
        }
        self.send(audio::Command::SetSound(s.clone()));
        self.msg(Msg::Sound(s));
    }

    pub fn prefs(&self) -> crate::wiring::PrefsAdapter {
        crate::wiring::PrefsAdapter(self.store.prefs.clone())
    }

    /// `None` in tests.
    pub fn desktop(&self) -> Option<&crate::desktop::DesktopServices> {
        self.desktop
    }
}

/// Maps each `Dialog` to 07's overlay.
pub fn open_dialog(d: Dialog, cx: &mut AppCx) {
    use crate::pages::{dialogs, share, song_menu};
    let o: Box<dyn Overlay> = match d {
        Dialog::NewPlaylist { open_after, then_add } => Box::new(dialogs::new_playlist_dialog(then_add, open_after)),
        Dialog::RenamePlaylist(id, name) => Box::new(dialogs::rename_playlist_dialog(id, &name)),
        Dialog::DeletePlaylist(id) => Box::new(dialogs::delete_playlist_dialog(id)),
        Dialog::ChangeCover(id) => {
            let name = cx.db.cover_of(id).ok().flatten();
            let custom = cx.store.covers.file(name.as_deref()).is_some();
            crate::pages::change_cover_dialog(id, custom, cx.db.playlist_songs(id).unwrap_or_default())
        }
        Dialog::Import => return crate::pages::open_import(cx),
        Dialog::Share(t) => Box::new(share::ShareDialog::new(t)),
        Dialog::Note(song) => {
            let note = cx.db.note(&song.id.0).ok().flatten().unwrap_or_default();
            Box::new(dialogs::NoteDialog::new(&song, &note))
        }
        Dialog::SongMenu { song, extra, at } => {
            let extra = extra.into_iter().map(|e| menu_extra(e, &song)).collect();
            Box::new(song_menu::SongMenu::new(song, extra, at))
        }
    };
    cx.overlays.open(o);
}
