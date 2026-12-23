//! Fake services and a test harness, for this crate's, 07's and 08's tests.

use crate::pages::toast::Toasts;
use crate::services::NoImport;
use crate::wiring::{ImportAdapter, SimilarAdapter};
use crate::{AppCx, AppState, Effect, Msg, Overlays, Post, Services, UserEvent, update};
use engine::{Id, Key, Mods, testing};
use model::{QueueSong, Song, SongId};
use serde_json::Value;
use sources::{FakeSources, LyricLine, LyricWord, Lyrics, PageContent, Track};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedReceiver;

/// `update` without any services: what each message asks for is kept in `ran`.
/// Made by `Harness::start` it also runs `view` over fake services, so a test can click and type.
pub struct Harness {
    pub state: AppState,
    pub ran: Vec<Effect>,
    live: Option<Live>,
}

/// The window's side of a started harness.
struct Live {
    rt: Option<tokio::runtime::Runtime>,
    services: Services,
    inbox: UnboundedReceiver<UserEvent>,
    ui: engine::Ui,
    size: (f32, f32),
    overlays: Overlays,
    toasts: Toasts,
    host: crate::window::host::PageHost,
    queue: Vec<Msg>,
    sent: Arc<Mutex<Vec<audio::Command>>>,
    seen: usize,
    gpu: Option<testing::Headless>,
}

impl Drop for Live {
    fn drop(&mut self) {
        if let Some(rt) = self.rt.take() {
            rt.shutdown_background();
        }
    }
}

impl Live {
    fn cx<'a>(&'a mut self, state: &'a AppState) -> AppCx<'a, 'a> {
        let mut cx = AppCx::new(&self.services, state, &mut self.overlays, &mut self.toasts, None);
        cx.host = Some(&mut self.host);
        cx
    }

    /// Runs the queued messages and what they ask for, as `SpotifryApp` does between frames; window effects are dropped.
    fn settle(&mut self, state: &mut AppState, ran: &mut Vec<Effect>) {
        while let Ok(ev) = self.inbox.try_recv() {
            if let UserEvent::Msg(m) = ev {
                self.queue.push(m);
            }
        }
        while !self.queue.is_empty() {
            for m in std::mem::take(&mut self.queue) {
                for e in update(state, m) {
                    ran.push(e.clone());
                    match e {
                        Effect::Dialog(d) => {
                            let mut cx = self.cx(state);
                            crate::open_dialog(d, &mut cx);
                            let asked = cx.into_queued();
                            self.queue.extend(asked);
                        }
                        e @ (Effect::Toast { .. } | Effect::SaveMany { .. }) => {
                            let mut cx = self.cx(state);
                            crate::run_ui_effect(&mut cx, e);
                            let asked = cx.into_queued();
                            self.queue.extend(asked);
                        }
                        Effect::Window(_) | Effect::Quit | Effect::Restart => {}
                        e => crate::run_effect(&self.services, e),
                    }
                }
            }
        }
    }
}

impl Harness {
    /// The effects of this one message.
    pub fn send(&mut self, m: Msg) -> &[Effect] {
        let from = self.ran.len();
        let effects = update(&mut self.state, m);
        self.ran.extend(effects);
        &self.ran[from..]
    }
}

pub fn harness() -> Harness {
    Harness {
        state: fake_state(),
        ran: vec![],
        live: None,
    }
}

impl Harness {
    /// The whole window, w × h, over `fake_services` with their watchers running. Every command the player is sent
    /// from here on is kept for `wait_for_command`.
    pub fn start(w: u32, h: u32) -> Harness {
        Self::start_with(w, h, |_| {})
    }

    /// The same after `change` has swapped some of the services.
    pub fn start_with(w: u32, h: u32, change: impl FnOnce(&mut Services)) -> Harness {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("test runtime");
        let (mut services, inbox) = fake_services(rt.handle());
        change(&mut services);
        services.store.settings.mark_first_launch_seen(); // the shell shows; first launch has its own tests
        let sent = Arc::new(Mutex::new(vec![]));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<audio::Command>();
        let player = std::mem::replace(&mut services.player.commands, tx);
        let log = sent.clone();
        rt.spawn(async move {
            while let Some(c) = rx.recv().await {
                log.lock().unwrap().push(c.clone());
                let _ = player.send(c);
            }
        });
        {
            let _in_rt = rt.enter();
            crate::spawn_watchers(&services);
        }
        let mut h = Harness {
            state: fake_state(),
            ran: vec![],
            live: Some(Live {
                rt: Some(rt),
                services,
                inbox,
                ui: {
                    let mut ui = testing::ui_only();
                    testing::tree_on(&mut ui);
                    ui
                },
                size: (w as f32, h as f32),
                overlays: Overlays::default(),
                toasts: Toasts::default(),
                host: Default::default(),
                queue: vec![],
                sent,
                seen: 0,
                gpu: None,
            }),
        };
        h.first_player_state();
        h
    }

    // the watchers' first post can come late and overwrite what a test has just set
    fn first_player_state(&mut self) {
        let Harness { state, ran, live } = self;
        let live = live.as_mut().expect("made by Harness::start");
        let (mut player, mut detail) = (false, false);
        while !(player && detail) {
            let rt = live.rt.as_ref().expect("running");
            let ev = rt.block_on(async { tokio::time::timeout(Duration::from_secs(5), live.inbox.recv()).await });
            if let UserEvent::Msg(m) = ev.expect("the watchers never posted").expect("inbox open") {
                player |= matches!(m, Msg::Data(crate::DataMsg::Player(_)));
                detail |= matches!(m, Msg::Data(crate::DataMsg::Detail(_)));
                live.queue.push(m);
            }
        }
        live.settle(state, ran);
    }

    fn live(&mut self) -> &mut Live {
        self.live.as_mut().expect("made by Harness::start")
    }

    /// One frame of `view`: what came back from the runtime runs first, then the frame, then what it asked for.
    /// Laid out on the cpu, so no graphics card is needed; the fake clock moves 16 ms. Gives back the boxes that take
    /// clicks, with their words.
    pub fn frame(&mut self) -> Vec<(Id, String)> {
        let Harness { state, ran, live } = self;
        let live = live.as_mut().expect("made by Harness::start");
        live.settle(state, ran);
        let theme = crate::theme(&live.services.store.settings, &mut live.ui, state);
        live.ui.set_theme(theme);
        let gone = state.nav.take_dropped();
        live.host.forget(&gone);
        let Live {
            services,
            ui,
            size: (w, h),
            overlays,
            toasts,
            host,
            ..
        } = live;
        let mut cx = AppCx::new(services, state, overlays, toasts, None);
        cx.host = Some(host);
        testing::layout(ui, *w, *h, |ui| crate::view(ui, &mut cx));
        let asked = cx.into_queued();
        live.queue.extend(asked);
        live.settle(state, ran);
        testing::advance(&mut live.ui, 16);
        testing::clickables(&live.ui)
    }

    /// The fake app's own data folder.
    pub fn data_root(&mut self) -> std::path::PathBuf {
        self.live().services.store.paths.root.clone()
    }

    pub fn services(&mut self) -> &Services {
        &self.live().services
    }

    pub fn settings(&mut self) -> store::Settings {
        self.live().services.store.settings.clone()
    }

    /// Whether the last frame has these words in a label or a text.
    pub fn has_text(&mut self, words: &str) -> bool {
        testing::words(&self.live().ui).iter().any(|w| w.contains(words))
    }

    /// The toast the last frame showed, while it is up.
    pub fn toast(&mut self) -> Option<String> {
        testing::toast_text(&self.live().ui).map(str::to_owned)
    }

    /// A message run before the next frame, its effects carried out as the window would (dialogs open).
    pub fn post(&mut self, m: Msg) {
        self.live().queue.push(m);
    }

    /// The next frame drawn on a headless gpu (the software one where there is), to look at a page beside its
    /// mockup; None without any graphics adapter.
    pub fn picture(&mut self) -> Option<image::RgbaImage> {
        let Harness { state, ran, live } = self;
        let live = live.as_mut().expect("made by Harness::start");
        if live.gpu.is_none() {
            live.gpu = Some(testing::headless()?);
        }
        live.settle(state, ran);
        let theme = crate::theme(&live.services.store.settings, &mut live.ui, state);
        live.ui.set_theme(theme);
        let Live {
            services,
            ui,
            size: (w, h),
            overlays,
            toasts,
            host,
            gpu,
            ..
        } = live;
        let gpu = gpu.as_mut().expect("made above");
        std::mem::swap(ui, &mut gpu.ui);
        let mut cx = AppCx::new(services, state, overlays, toasts, None);
        cx.host = Some(host);
        let img = gpu.frame(*w as u32, *h as u32, 1.0, |ui| crate::view(ui, &mut cx));
        let asked = cx.into_queued();
        std::mem::swap(ui, &mut gpu.ui);
        live.queue.extend(asked);
        live.settle(state, ran);
        testing::advance(&mut live.ui, 16);
        Some(img)
    }

    /// Whether the last frame laid out a box with this id.
    pub fn shows(&mut self, id: Id) -> bool {
        self.live().ui.rect(id).is_some()
    }

    /// Draws other scripts with the system's fonts, for pictures.
    pub fn system_fonts(&mut self) {
        testing::system_fonts(&mut self.live().ui);
    }

    /// Where the last frame laid out the box.
    pub fn rect(&mut self, id: Id) -> engine::Rect {
        self.live().ui.rect(id).expect("shown")
    }

    pub fn is_focused(&mut self, id: Id) -> bool {
        self.live().ui.is_focused(id)
    }

    /// The cursor with the pointer at a point of the box's row, `x` from the window's left.
    pub fn cursor_beside(&mut self, id: Id, x: f32) -> engine::Cursor {
        self.wait_until("the box to show", |h| h.shows(id));
        let ui = &mut self.live().ui;
        let r = ui.rect(id).expect("shown");
        testing::pointer(ui, x, r.y + r.h / 2.0);
        self.input_frames();
        self.live().ui.cursor()
    }

    /// Whether keys moved the focus and a focus ring was drawn at the last frame.
    pub fn focus_ring_shown(&mut self) -> bool {
        let ui = &self.live().ui;
        ui.keyboard_mode() && ui.focus_ring().is_some()
    }

    /// A frame that reads the input, then one that shows what it did.
    fn input_frames(&mut self) {
        self.frame();
        self.frame();
    }

    /// A left click in the middle of the box, once it is on screen (a page fades in before it takes clicks).
    pub fn click(&mut self, id: Id) {
        self.wait_until("the box to click", |h| h.shows(id));
        let r = self.rect(id);
        self.click_at(r.x + r.w / 2.0, r.y + r.h / 2.0);
    }

    pub fn click_at(&mut self, x: f32, y: f32) {
        let ui = &mut self.live().ui;
        testing::pointer(ui, x, y);
        testing::press(ui, Mods::default());
        testing::release(ui);
        self.input_frames();
    }

    pub fn key(&mut self, key: Key, mods: Mods) {
        testing::key(&mut self.live().ui, key, mods);
        self.input_frames();
    }

    pub fn type_text(&mut self, s: &str) {
        testing::type_text(&mut self.live().ui, s);
        self.input_frames();
    }

    /// Frames until `done` holds, at most 5 s.
    pub fn wait_until(&mut self, what: &str, mut done: impl FnMut(&mut Harness) -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !done(self) {
            assert!(Instant::now() < end, "waited 5 s for {what}");
            std::thread::sleep(Duration::from_millis(10));
            self.frame();
        }
    }

    /// The first command sent to the player since the last one this returned that matches, waiting up to 5 s.
    pub fn wait_for_command(&mut self, want: impl Fn(&audio::Command) -> bool) -> audio::Command {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            let live = self.live();
            let sent = live.sent.lock().unwrap().clone();
            if let Some(i) = sent[live.seen..].iter().position(&want) {
                live.seen += i + 1;
                return sent[live.seen - 1].clone();
            }
            assert!(Instant::now() < end, "waited 5 s for a player command; sent {sent:?}");
            std::thread::sleep(Duration::from_millis(10));
            self.frame();
        }
    }
}

pub fn fake_state() -> AppState {
    AppState::new(audio::SoundSettings::read(&audio::fake::MemoryPrefs::default()))
}

pub fn song(id: &str) -> Song {
    Song {
        id: SongId(id.into()),
        title: format!("Song {id}"),
        artist: "Artist".into(),
        duration_sec: 180,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

/// `FakeSources::sample()` with the recorded search, album page and lyrics: the search answer is its songs, the album
/// is at its url and every song has the recorded lyrics.
pub fn fake_sources() -> FakeSources {
    let mut f = FakeSources::sample();
    f.tracks = fixture_search();
    let (url, page) = fixture_page();
    f.pages.insert(url, page);
    let lyrics = fixture_lyrics();
    f.lyrics = f.tracks.iter().map(|t| (t.song.id.0.clone(), lyrics.clone())).collect();
    f
}

fn json(s: &str) -> Value {
    serde_json::from_str(s).expect("fixture is json")
}

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().to_string()
}

fn ms(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or_default()
}

fn track(v: &Value) -> Track {
    let album = v["album"].as_str().map(String::from);
    Track {
        song: Song {
            id: SongId(text(v, "id")),
            title: text(v, "title"),
            artist: text(v, "artist"),
            duration_sec: ms(v, "duration_sec") as u32,
            thumbnail_url: v["thumbnail_url"].as_str().map(String::from),
            saved_at: None,
            file_path: None,
            thumb_path: None,
            album: album.clone(),
        },
        album,
        is_video: v["is_video"].as_bool().unwrap_or(false),
    }
}

fn tracks(v: &Value) -> Vec<Track> {
    v.as_array().map_or(vec![], |a| a.iter().map(track).collect())
}

/// The songs a search for "frank" found (tests/fixtures/search_frank.json).
pub fn fixture_search() -> Vec<Track> {
    tracks(&json(include_str!("../tests/fixtures/search_frank.json")))
}

/// The album "Blonde" and its url (tests/fixtures/page_blonde.json).
pub fn fixture_page() -> (String, PageContent) {
    let v = json(include_str!("../tests/fixtures/page_blonde.json"));
    let page = PageContent {
        name: text(&v, "name"),
        by: text(&v, "by"),
        kind: text(&v, "kind"),
        year: v["year"].as_u64().map(|y| y as u16),
        thumbnail_url: v["thumbnail_url"].as_str().map(String::from),
        songs: tracks(&v["songs"]),
    };
    (text(&v, "url"), page)
}

/// Word-timed lyrics in the shape of "Love Galore"'s (tests/fixtures/lyrics_love_galore.json).
pub fn fixture_lyrics() -> Lyrics {
    let v = json(include_str!("../tests/fixtures/lyrics_love_galore.json"));
    let word = |w: &Value| LyricWord {
        start_ms: ms(w, "start_ms"),
        end_ms: ms(w, "end_ms"),
        text: text(w, "text"),
    };
    let line = |l: &Value| LyricLine {
        at_ms: ms(l, "at_ms"),
        text: text(l, "text"),
        words: l["words"].as_array().map_or(vec![], |a| a.iter().map(word).collect()),
    };
    Lyrics::Timed {
        lines: v["lines"].as_array().map_or(vec![], |a| a.iter().map(line).collect()),
        from: text(&v, "from"),
    }
}

/// Sync on a free port that only this computer reaches.
pub fn sync_options() -> crate::SyncOptions {
    // below the ports the system gives to outgoing connections, or another test's client could take it first
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let at = std::iter::repeat_with(|| {
        let n = std::process::id() * 64 + NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, 20_000 + (n % 12_000) as u16))
    })
    .find(|at| std::net::TcpListener::bind(at).is_ok())
    .expect("a free port");
    crate::SyncOptions {
        at,
        name: "my-pc".into(),
        tuning: platform::sync::Tuning {
            addresses: || vec![std::net::Ipv4Addr::new(192, 168, 1, 20)],
            ..Default::default()
        },
    }
}

/// An empty in-memory store, `fake_sources()` and the fake player with the sample songs queued and paused.
pub fn fake_services(rt: &tokio::runtime::Handle) -> (Services, UnboundedReceiver<UserEvent>) {
    // some of audio's constructors spawn on the current runtime
    let _in_rt = rt.enter();
    let store = store::Store::in_memory();
    let fake = Arc::new(fake_sources());
    let (player, _events) = audio::fake::spawn_fake_player(rt);
    let songs: Vec<QueueSong> = fake.tracks.iter().map(|t| t.song.clone().into()).collect();
    player.send(audio::Command::PlayList {
        songs,
        start: 0,
        from: None,
    });
    player.send(audio::Command::Pause);
    let mut detail = player.detail.clone();
    let queued = rt.block_on(async {
        let ready = detail.wait_for(|d| !d.wants_play && !d.suggested.is_empty());
        tokio::time::timeout(Duration::from_secs(5), ready).await.is_ok()
    });
    assert!(queued, "the fake player never took the queue");

    let client = reqwest::Client::new();
    let paths = &store.paths;
    let downloads = audio::Downloads::new(
        paths.songs_dir(),
        client.clone(),
        Arc::new(audio::fake::FakeStreamSource::new(&paths.cache_root)),
        Arc::new(audio::fake::MemorySaved::default()),
        rt.clone(),
        Arc::new(|| false),
        Arc::new(String::new),
    );
    let bulk = audio::saving::bulk::BulkSave::new(
        rt.clone(),
        Arc::new(|_, _| Box::pin(async {})),
        Arc::new(|_| Box::pin(async { audio::DownloadState::Saved })),
        Arc::new(|_| Box::pin(async { None })),
    );
    let folder = audio::MusicFolder::new(
        paths.cache_root.clone(),
        paths.root.join("music"),
        tokio::sync::watch::channel(false).1,
    );
    let replay = audio::stream::replay::ReplayStore::new(client, rt.clone(), paths.replay_dir(), Arc::new(|| 0));
    let (tx, inbox) = tokio::sync::mpsc::unbounded_channel();
    let services = Services {
        rt: rt.clone(),
        store: store.clone(),
        sources: crate::services::offline_sources(&paths.cache_root),
        catalog: fake.clone(),
        lyrics: fake.clone(),
        radio: fake.clone(),
        player,
        downloads: Arc::new(downloads),
        bulk,
        folder: Arc::new(folder),
        replay: Arc::new(replay),
        output: tokio::sync::watch::channel(None).1,
        for_you: Arc::new(store::ForYouShelf::new(
            store.db.clone(),
            store.prefs.clone(),
            store.settings.clone(),
            SimilarAdapter(fake.clone()),
            jiff::tz::TimeZone::UTC,
            Some(1),
        )),
        import: Arc::new(sources::PlaylistImport::with_source(
            Arc::new(NoImport(fake.clone())),
            Arc::new(ImportAdapter(store.clone())),
            rt.clone(),
        )),
        add_ons: None,
        real: None,
        open_url: platform::fake::fake_opener(),
        sync: crate::PhoneSync::start(rt, store.clone(), sync_options()),
        post: Post::new(tx, Arc::new(|| {})),
    };
    (services, inbox)
}

/// An `AppCx` over fake services, its own runtime, no window. Messages and navigation it queues are dropped.
pub fn with_fake_cx<R>(f: impl FnOnce(&mut AppCx) -> R) -> R {
    with_state_cx(&fake_state(), f)
}

/// The same over a state the test made.
pub fn with_state_cx<R>(state: &AppState, f: impl FnOnce(&mut AppCx) -> R) -> R {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("test runtime");
    let (services, _inbox) = fake_services(rt.handle());
    let (mut overlays, mut toasts) = (Overlays::default(), Toasts::default());
    let mut host = crate::window::host::PageHost::default();
    let mut cx = AppCx::new(&services, state, &mut overlays, &mut toasts, None);
    cx.host = Some(&mut host);
    let out = f(&mut cx);
    drop(cx);
    drop(services);
    // a plain drop panics when the caller is itself inside a runtime
    rt.shutdown_background();
    out
}

/// Draws `o` once on a window-less `Ui`, as the host does every frame.
pub fn host_draw_overlays(o: &mut Overlays, cx: &mut AppCx) {
    o.draw(&mut engine::testing::ui_only(), cx);
}
