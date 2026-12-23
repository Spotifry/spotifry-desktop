use crate::host::open_dialog;
use crate::pages::PageStates;
use crate::pages::toast::Toasts;
use crate::{
    AppCx, DataMsg, Effect, LibraryData, LoadKey, LoadValue, NavMsg, NavStack, Overlays, Route, Services, ShellMsg,
    UiState, UserEvent, WindowOp, data, desktop, nav, run_effect, run_ui_effect, ui_state, window,
};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedReceiver;

/// Plain data; `update` changes it, `view` draws it.
pub struct AppState {
    pub nav: NavStack,
    /// Mirror of audio's `state` watch.
    pub player: model::PlayerState,
    /// Mirror of audio's `detail` watch (the notice, sleep timer and smart shuffle come from here).
    pub detail: audio::PlayerDetail,
    /// Audio's `position` watch.
    pub position_ms: u64,
    /// Read at start (06.2).
    pub sound: audio::SoundSettings,
    pub data: LibraryData,
    pub ui: UiState,
    pub pages: PageStates,
    /// Pages fetched this run (06.5).
    pub loaded: crate::Loaded,
    pub desktop: desktop::DesktopState,
    pub now: Instant,
}

impl AppState {
    /// Where the playing song's trim starts; `position_ms` counts from here.
    pub fn trim_start_ms(&self) -> u64 {
        self.detail.trim.map_or(0, |t| u64::from(t.start_ms))
    }

    /// The time in the whole song, as lyrics count it.
    pub fn song_ms(&self) -> u64 {
        self.trim_start_ms() + self.position_ms
    }

    pub fn new(sound: audio::SoundSettings) -> Self {
        Self {
            nav: NavStack::new(Route::Home),
            player: Default::default(),
            detail: Default::default(),
            position_ms: 0,
            sound,
            data: Default::default(),
            ui: Default::default(),
            pages: Default::default(),
            loaded: Default::default(),
            desktop: Default::default(),
            now: Instant::now(),
        }
    }
}

/// Pages added by later tasks add their variant and its arm in `update`.
#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Nav(NavMsg),
    /// Seconds since the last frame.
    Tick(f32),
    Data(DataMsg),
    Shell(ShellMsg),
    Picks(crate::PicksMsg),
    Corner(window::corner::CornerMsg),
    NowPlaying(crate::pages::now_playing::Msg),
    Queue(crate::pages::queue::Msg),
    Lyrics(crate::pages::lyrics::Msg),
    Home(crate::pages::home::Msg),
    Search(crate::pages::search::Msg),
    Mood(crate::pages::mood::Msg),
    Library(crate::pages::library::Msg),
    List(crate::pages::song_list::Msg),
    Artists(crate::pages::artists::Msg),
    Loaded(LoadKey, Result<LoadValue, String>),
    /// What `AppCx::set_sound` gave the player.
    Sound(audio::SoundSettings),
    Desktop(desktop::Msg),
    Window(WindowOp),
    /// An effect asked for from a closure that only has the context (a song menu row).
    Run(Box<Effect>),
    /// Starts a fetch once; asking again while it runs or after it landed does nothing.
    Fetch(LoadKey),
    Restart,
    Quit,
}

pub fn update(state: &mut AppState, msg: Msg) -> Vec<Effect> {
    match msg {
        Msg::Nav(m) => {
            let (back, was) = (m == NavMsg::Back, state.nav.key());
            nav::update(&mut state.nav, m);
            state.ui.panel_over = false;
            state.pages.list = Default::default();
            crate::pages::now_playing::on_nav(state, was);
            // picks die with their visit; Back also stops picking on a page with nowhere to go back to
            if back || state.ui.picks.owner != state.nav.key() {
                state.ui.picks.leave();
            }
            crate::pages::song_list::on_open(state)
        }
        Msg::Tick(dt) => {
            state.now += Duration::from_secs_f32(dt.max(0.0));
            vec![]
        }
        Msg::Data(m) => data::update(state, m),
        Msg::Shell(m) => ui_state::update(&mut state.ui, m),
        Msg::Picks(m) => {
            crate::picks::update(&mut state.ui.picks, state.nav.key(), m);
            vec![]
        }
        Msg::Corner(m) => window::corner::update(state, m),
        Msg::NowPlaying(m) => crate::pages::now_playing::update(state, m),
        Msg::Queue(m) => crate::pages::queue::update(state, m),
        Msg::Lyrics(m) => crate::pages::lyrics::update(state, m),
        Msg::Home(m) => crate::pages::home::update(state, m),
        Msg::Search(m) => crate::pages::search::update(state, m),
        Msg::Mood(m) => crate::pages::mood::update(state, m),
        Msg::Library(m) => crate::pages::library::update(state, m),
        Msg::List(m) => crate::pages::song_list::update(state, m),
        Msg::Artists(m) => crate::pages::artists::update(state, m),
        Msg::Loaded(key, result) => {
            state.loaded.finish(key, result);
            vec![]
        }
        Msg::Sound(s) => {
            state.sound = s;
            vec![]
        }
        Msg::Desktop(m) => desktop::update(state, m),
        Msg::Window(op) => vec![Effect::Window(op)],
        Msg::Run(e) => vec![*e],
        Msg::Fetch(key) => {
            if state.loaded.start(&key) {
                vec![Effect::Load(key)]
            } else {
                vec![]
            }
        }
        Msg::Restart => vec![Effect::Restart],
        Msg::Quit => vec![Effect::Quit],
    }
}

/// The whole window.
pub fn view<'a>(ui: &mut engine::Ui, cx: &mut AppCx<'a, '_>) -> engine::El<'a> {
    window::host::view(ui, cx)
}

pub struct SpotifryApp {
    pub state: AppState,
    /// `None` only between the old services going and the new ones standing (a restart).
    services: Option<Services>,
    pub overlays: Overlays,
    pub toasts: Toasts,
    pub host: window::host::PageHost,
    /// Asked for during a frame or posted from other threads; run at the next frame or wake.
    pub queue: Vec<Msg>,
    inbox: UnboundedReceiver<UserEvent>,
    /// Builds the services again after a restored backup; the old ones are dropped first.
    pub restart: Option<Box<dyn FnMut() -> anyhow::Result<Services>>>,
    restarting: bool,
    /// What the cover fetcher may read; refreshed every frame.
    pub cover_folders: Option<crate::covers::Folders>,
    /// Tray, media keys and the like; closed before the services go.
    pub desktop: Option<desktop::DesktopServices>,
}

impl SpotifryApp {
    /// `inbox` is the other end of `services.post`.
    pub fn new(state: AppState, services: Services, inbox: UnboundedReceiver<UserEvent>) -> Self {
        Self {
            state,
            services: Some(services),
            overlays: Overlays::default(),
            toasts: Toasts::default(),
            host: Default::default(),
            queue: vec![],
            inbox,
            restart: None,
            restarting: false,
            cover_folders: None,
            desktop: None,
        }
    }

    /// Runs the queued messages and what they ask for, until nothing is left.
    fn settle(&mut self, win: &mut engine::WindowCtl) {
        loop {
            for m in std::mem::take(&mut self.queue) {
                for e in update(&mut self.state, m) {
                    self.run(e, win);
                }
            }
            // the tray is made on this thread; what it did comes back as a message
            if let Some(d) = &mut self.desktop
                && self.services.is_some()
            {
                self.queue.extend(d.sync(&self.state, win.hwnd()));
            }
            if self.queue.is_empty() {
                break;
            }
        }
    }

    /// Builds the services again if that was asked for. Not only in a frame: a hidden window draws none.
    fn restart_if_asked(&mut self, win: &mut engine::WindowCtl) {
        if std::mem::take(&mut self.restarting)
            && let Some(start) = self.restart.as_mut()
        {
            if let Some(d) = &mut self.desktop {
                d.stop();
            }
            // the old services go first: the new ones open the same database, audio device and folder
            drop(self.services.take());
            match start() {
                Ok(new) => {
                    if let Some(d) = &mut self.desktop {
                        d.rebind(&new);
                    }
                    self.services = Some(new);
                }
                Err(e) => {
                    log::error!("restart failed: {e:#}");
                    win.exit();
                }
            }
        }
    }

    fn run(&mut self, e: Effect, win: &mut engine::WindowCtl) {
        match e {
            Effect::Dialog(d) => {
                let Some(services) = &self.services else { return };
                let mut cx = AppCx::new(services, &self.state, &mut self.overlays, &mut self.toasts, Some(win));
                open_dialog(d, &mut cx);
                let asked = cx.into_queued();
                self.queue.extend(asked);
            }
            e @ (Effect::Toast { .. } | Effect::SaveMany { .. }) => {
                let Some(services) = &self.services else { return };
                let mut cx = AppCx::new(services, &self.state, &mut self.overlays, &mut self.toasts, Some(win));
                run_ui_effect(&mut cx, e);
                let asked = cx.into_queued();
                self.queue.extend(asked);
            }
            Effect::Window(op) => {
                if let Some(m) = window::window_op(op, win, &self.state) {
                    self.queue.push(m);
                }
            }
            Effect::Quit => {
                if let Some(d) = &mut self.desktop {
                    d.stop();
                }
                if let Some(s) = self.services.take() {
                    s.player.send(audio::Command::Stop);
                }
                win.exit()
            }
            Effect::Restart => self.restarting = true,
            e => {
                if let Some(services) = &self.services {
                    run_effect(services, e)
                }
            }
        }
    }
}

impl engine::App for SpotifryApp {
    // what a frame asks for runs at the start of the next one: the elements a frame returns borrow the state
    fn frame<'a>(&'a mut self, ui: &mut engine::Ui, win: &mut engine::WindowCtl) -> engine::El<'a> {
        self.settle(win);
        self.restart_if_asked(win);
        let Some(services) = &self.services else {
            win.exit();
            return engine::div();
        };
        let theme = crate::theme::theme(&services.store.settings, ui, &self.state);
        ui.set_theme(theme);
        ui.set_reduce_motion(services.store.settings.reduce_motion());
        if let Some(f) = &self.cover_folders {
            *f.lock().unwrap() = vec![super::startup::data_dir(), services.store.settings.music_folder()];
        }
        let gone = self.state.nav.take_dropped();
        self.host.forget(&gone);
        let waker = win.waker();
        let mut cx = AppCx::new(services, &self.state, &mut self.overlays, &mut self.toasts, Some(win));
        cx.host = Some(&mut self.host);
        cx.desktop = self.desktop.as_ref();
        let root = view(ui, &mut cx);
        let asked = cx.into_queued();
        if !asked.is_empty() {
            self.queue.extend(asked);
            waker.wake();
        }
        root
    }

    fn wake(&mut self, win: &mut engine::WindowCtl) {
        while let Ok(ev) = self.inbox.try_recv() {
            if let UserEvent::Msg(m) = ev {
                self.queue.push(m);
            }
        }
        self.settle(win);
        self.restart_if_asked(win);
    }

    fn close_requested(&mut self, win: &mut engine::WindowCtl) -> bool {
        if let Some(m) = window::on_close(&self.state, win) {
            self.queue.push(m);
            self.settle(win);
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;
    use engine::App;

    /// Without a frame, as a hidden window draws none.
    #[test]
    fn a_wake_restarts_the_services() {
        let Some(mut win) = engine::testing::fake_window() else {
            return;
        };
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (old, inbox) = testkit::fake_services(rt.handle());
        let folder = old.store.paths.root.clone();
        let post = old.post.clone();
        let mut app = SpotifryApp::new(testkit::fake_state(), old, inbox);
        let mut new = Some(testkit::fake_services(rt.handle()).0);
        app.restart = Some(Box::new(move || Ok(new.take().expect("one restart"))));
        post.send(Msg::Restart);
        app.wake(&mut win);
        app.wake(&mut win);
        assert_ne!(app.services.as_ref().unwrap().store.paths.root, folder);
        drop(app);
        rt.shutdown_background();
    }
}
