//! The desktop pieces (tray, media keys, single copy, Discord, updates) and what they send into the loop.

pub mod bot_wiring;
mod media_map;
mod window;

use crate::{AppState, Dialog, Effect, Services, WindowOp};
use model::{QueueSong, Song, SongId};
use platform::bot::{BotStatus, DiscordBot};
use platform::updates::{Release, ReleaseList, UpdateAction, UpdateView, Updates};
use platform::{DesktopEvent, NowPlaying};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::watch;
use tokio::task::JoinHandle;

pub use media_map::player_command;
pub use window::{close_to_tray, now_playing, tray_wanted};

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Event(DesktopEvent),
    /// The tray now exists or is gone.
    TrayOn(bool),
    /// What the music bot is doing now.
    BotStatus(BotStatus),
    /// What the updater says now: its Settings view and the release it found.
    Update(UpdateView, Option<Release>),
    /// The import dialog took `pending_link`.
    LinkTaken,
}

#[derive(Debug, Default)]
pub struct DesktopState {
    /// From the last raise; the window hand-off (08.21) uses it to take focus.
    pub activation_token: Option<String>,
    /// The tray icon exists; closing the window may then hide it.
    pub tray_on: bool,
    /// None until the bot has said anything.
    pub bot: Option<BotStatus>,
    /// A link from a launch; the import dialog takes it when it opens.
    pub pending_link: Option<String>,
    pub update: Option<UpdateView>,
    pub update_available: Option<Release>,
}

/// What runs for as long as the window does. Later tasks add presence, bot and updates.
pub struct DesktopServices {
    /// Aborted by `stop`, in Kotlin's closing order.
    tasks: Vec<JoinHandle<()>>,
    rt: tokio::runtime::Handle,
    player: audio::PlayerHandle,
    events: platform::EventTx,
    wake: platform::Wake,
    media: Option<platform::media::MediaControls>,
    media_tried: bool,
    tray: Option<platform::tray::Tray>,
    /// A failed start is not tried again until the setting is turned off and on.
    tray_failed: bool,
    last: Option<platform::NowPlaying>,
    last_wants: bool,
    bot: Arc<DiscordBot>,
    now_tx: Arc<watch::Sender<NowPlaying>>,
    presence_tx: watch::Sender<bool>,
    bot_on_tx: watch::Sender<bool>,
    prefs: crate::wiring::PrefsAdapter,
    updates: Arc<Updates>,
    /// The sound set last asked for, so the player hears about a change once.
    set: Option<audio::SoundSet>,
    #[cfg(target_os = "macos")]
    _reopen: platform::macos::Reopen,
}

impl DesktopServices {
    /// The events from a later launch go into the loop. The forwarder lives to the end of the process, so a restart keeps it.
    pub fn start(s: &Services, guard: &mut platform::instance::Guard) -> Self {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (post, w) = (s.post.clone(), s.post.waker());
        s.rt.spawn(async move {
            while let Some(e) = rx.recv().await {
                post.send(crate::Msg::Desktop(Msg::Event(e)));
            }
        });
        let wake = s.post.waker();
        guard.listen(tx.clone(), Arc::new(move || w()));
        let (bot, now_tx, presence_tx, bot_on_tx) = Self::bind(s);
        let updates = start_updates(s, releases_list(), now_ms());
        Self {
            tasks: vec![],
            rt: s.rt.clone(),
            player: s.player.clone(),
            #[cfg(target_os = "macos")]
            _reopen: platform::macos::on_reopen(tx.clone(), wake.clone()),
            events: tx,
            wake,
            media: None,
            media_tried: false,
            tray: None,
            tray_failed: false,
            last: None,
            last_wants: false,
            bot,
            now_tx,
            presence_tx,
            bot_on_tx,
            prefs: crate::wiring::PrefsAdapter(s.store.prefs.clone()),
            set: None,
            updates,
        }
    }

    /// For the About group and the title bar pill.
    pub fn updates(&self) -> &Updates {
        &self.updates
    }

    /// The bot, presence and their tasks over these services; a restart makes them again over the new ones.
    fn bind(
        s: &Services,
    ) -> (
        Arc<DiscordBot>,
        Arc<watch::Sender<NowPlaying>>,
        watch::Sender<bool>,
        watch::Sender<bool>,
    ) {
        let now_tx = Arc::new(watch::channel(NowPlaying::default()).0);
        let bot = Arc::new(DiscordBot::new(
            &s.store.paths.root,
            s.rt.clone(),
            Arc::new(bot_wiring::AppBotPlayer {
                player: s.player.clone(),
                now: now_tx.clone(),
            }),
            Arc::new(bot_wiring::AppBotLibrary {
                catalog: s.catalog.clone(),
                db: s.store.db.clone(),
            }),
            Arc::new(bot_wiring::AppBotAudio::new(s.player.clone())),
        ));
        let (presence_tx, presence_rx) = watch::channel(false);
        let (bot_on_tx, bot_on_rx) = watch::channel(false);
        platform::discord::spawn_presence(&s.rt, now_tx.subscribe(), presence_rx);
        let (b1, b2, settings, post) = (bot.clone(), bot.clone(), s.store.settings.clone(), s.post.clone());
        bot_wiring::spawn_bot_tasks(
            &s.rt,
            bot_on_rx,
            bot.status(),
            bot_wiring::BotHooks {
                start: Box::new(move || b1.start()),
                stop: Box::new(move || b2.stop()),
                failed: Box::new(move || settings.set_discord_bot(false)),
                shown: Box::new(move |st| post.send(crate::Msg::Desktop(Msg::BotStatus(st)))),
            },
        );
        (bot, now_tx, presence_tx, bot_on_tx)
    }

    /// After a restart: closes what held the old services and binds to the new ones.
    pub fn rebind(&mut self, s: &Services) {
        self.stop();
        (self.bot, self.now_tx, self.presence_tx, self.bot_on_tx) = Self::bind(s);
        self.prefs = crate::wiring::PrefsAdapter(s.store.prefs.clone());
        self.updates = start_updates(s, releases_list(), now_ms());
        self.set = None;
        self.last_wants = false;
    }

    /// Run on the window's thread (the tray must be made there). Starts or drops the media controls and the tray,
    /// tells them what plays, and answers with the message that records the tray's state when it changed.
    pub fn sync(&mut self, state: &AppState, hwnd: Option<*mut std::ffi::c_void>) -> Option<crate::Msg> {
        // Windows waits for the window, since its controls attach to it
        if !self.media_tried && (hwnd.is_some() || !cfg!(windows)) {
            self.media_tried = true;
            self.media = platform::media::MediaControls::start(&self.rt, hwnd, self.events.clone(), self.wake.clone());
        }
        let keep = state.data.settings.keep_in_tray;
        if !keep {
            self.tray_failed = false;
        }
        let has = self.tray.is_some();
        // the support check can call the bus, so it runs only when a tray would be made
        let wanted = keep && (has || !self.tray_failed && tray_wanted(state, platform::tray::tray_supported(&self.rt)));
        match (wanted, has) {
            (true, false) => {
                self.tray = platform::tray::Tray::start(&self.rt, self.events.clone(), self.wake.clone());
                self.tray_failed = self.tray.is_none();
                self.last_wants = false;
            }
            (false, true) => self.tray = None,
            _ => {}
        }
        let now = now_playing(&state.player, &state.detail, state.position_ms);
        let set = &state.data.settings;
        self.now_tx
            .send_if_modified(|v| (*v != now).then(|| *v = now.clone()).is_some());
        self.presence_tx
            .send_if_modified(|v| replace_if_new(v, set.discord_presence));
        self.bot_on_tx.send_if_modified(|v| replace_if_new(v, set.discord_bot));
        let want = sound_set(state, state.sound.per_device);
        if want.is_some() && want != self.set {
            self.set = want;
            if let Some(set) = want {
                let next = audio::settings::use_sound_set(&mut self.prefs, set);
                self.player.send(audio::Command::SetSound(next));
            }
        }
        if self.last.as_ref() != Some(&now) {
            if let Some(m) = &self.media {
                m.publish(&now);
            }
            if let Some(t) = &self.tray
                && (self.last_wants != now.wants_play || self.last.is_none())
            {
                t.set_playing(now.wants_play);
                self.last_wants = now.wants_play;
            }
            self.last = Some(now);
        }
        let on = self.tray.is_some();
        (on != state.desktop.tray_on).then_some(crate::Msg::Desktop(Msg::TrayOn(on)))
    }

    pub fn bot(&self) -> &DiscordBot {
        &self.bot
    }

    /// For work that outlives a frame (joining a channel, searching people).
    pub fn bot_arc(&self) -> Arc<DiscordBot> {
        self.bot.clone()
    }

    /// Closes what `start` and later tasks opened, before the services go: the bot first (5 s at most, so it
    /// leaves voice), then the media keys, the tray, the presence. Run on the window's thread.
    pub fn stop(&mut self) {
        self.rt.block_on(self.bot.close());
        self.media = None;
        self.tray = None;
        self.presence_tx.send_replace(false);
        self.bot_on_tx.send_replace(false);
        for t in self.tasks.drain(..) {
            t.abort();
        }
        // the next `sync` turns them on again if the settings still ask for them
        self.media_tried = false;
        self.last = None;
    }
}

/// The Discord voice channel the music bot plays into, for "Discord · <channel>".
pub fn discord_channel(state: &AppState) -> Option<String> {
    match &state.desktop.bot {
        Some(BotStatus::InVoice { channel, .. }) => Some(channel.clone()),
        _ => None,
    }
}

/// The sound set the output asks for now. While the bot is in voice the listeners hear it on their own devices, so
/// the speakers' set is used even with headphones on.
pub fn sound_set(state: &AppState, per_device: bool) -> Option<audio::SoundSet> {
    audio::settings::sound_set_for(state.data.output.as_ref(), per_device, discord_channel(state).is_some())
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// GitHub's release list through 03's `Releases`.
fn releases_list() -> ReleaseList {
    let releases = Arc::new(sources::updates::Releases::new(
        sources::Http::new(env!("CARGO_PKG_VERSION")),
        sources::updates::RELEASES_URL.into(),
    ));
    Arc::new(move || {
        let r = releases.clone();
        Box::pin(async move { r.fetch().await.map_err(|e| e.to_string()) })
    })
}

/// Makes the updater, asks if the last answer is over a day old, and posts every change of it into the loop;
/// a new answer from GitHub is saved as `desktop_update_checked`. The tasks end when the updater is dropped.
pub fn start_updates(s: &Services, list: ReleaseList, now: i64) -> Arc<Updates> {
    let http = reqwest::Client::builder()
        .user_agent(concat!("spotifry-desktop/", env!("CARGO_PKG_VERSION")))
        .build()
        .unwrap_or_default();
    let u = Arc::new(
        Updates::new(
            s.rt.clone(),
            http,
            env!("CARGO_PKG_VERSION"),
            s.store.settings.update_checked(),
            list,
        )
        .with_opener(s.open_url.clone()),
    );
    let show = {
        // weak, so the tasks do not keep the updater (and its senders) alive after a rebind
        let (u, post) = (Arc::downgrade(&u), s.post.clone());
        move || {
            if let Some(u) = u.upgrade() {
                post.send(crate::Msg::Desktop(Msg::Update(
                    u.view(),
                    u.available().borrow().clone(),
                )))
            }
        }
    };
    macro_rules! follow {
        ($rx:expr, $f:expr) => {{
            let (mut rx, f) = ($rx, $f);
            s.rt.spawn(async move {
                loop {
                    // its own statement: `f` reads this channel again, which deadlocks behind a waiting writer
                    let value = rx.borrow_and_update().clone();
                    f(value);
                    if rx.changed().await.is_err() {
                        break;
                    }
                }
            });
        }};
    }
    let settings = s.store.settings.clone();
    follow!(u.last_checked(), {
        let show = show.clone();
        move |ms: i64| {
            // 0 is "never", which the setting already says
            if ms != 0 {
                settings.set_update_checked(ms);
            }
            show()
        }
    });
    follow!(u.available(), {
        let show = show.clone();
        move |_| show()
    });
    follow!(u.checking(), {
        let show = show.clone();
        move |_| show()
    });
    follow!(u.progress(), move |_| show());
    u.check_daily(now);
    u
}

/// The title bar pill's words: the action, or the progress while an install runs. None when there is nothing to offer.
pub fn pill_label(state: &AppState) -> Option<String> {
    let d = &state.desktop;
    let view = d.update.as_ref()?;
    match view.action {
        UpdateAction::Update => Some("Update".into()),
        UpdateAction::Install => Some("Install".into()),
        UpdateAction::Restart => Some("Restart".into()),
        // a check in progress also reads Nothing; only an update that was found is working
        UpdateAction::Nothing if d.update_available.is_some() => {
            // the line is "Version x · <progress>"
            view.line.rsplit(" · ").next().map(str::to_string)
        }
        _ => None,
    }
}

/// What pressing the pill does: restart or install when the new version is ready, nothing while it downloads,
/// else download it. `Some(Quit)` means the caller quits now.
pub fn press_update(state: &AppState, u: &Updates) -> Option<Effect> {
    let d = &state.desktop;
    match d.update.as_ref()?.action {
        UpdateAction::Install | UpdateAction::Restart => {
            u.finish();
            Some(Effect::Quit)
        }
        UpdateAction::Update => {
            if let Some(r) = &d.update_available {
                u.install(r);
            }
            None
        }
        _ => None,
    }
}

fn replace_if_new(v: &mut bool, new: bool) -> bool {
    std::mem::replace(v, new) != new
}

// shortcut: a copy of audio's folder list, which is private; export that one when a third place needs it.
const AUDIO: [&str; 15] = [
    "mp3", "flac", "m4a", "aac", "ogg", "oga", "opus", "wav", "wma", "aif", "aiff", "ape", "wv", "mka", "alac",
];

fn local_song(path: &Path) -> Song {
    Song {
        id: SongId(format!("local:{}", path.display())),
        title: path
            .file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned()),
        artist: String::new(),
        duration_sec: 0,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

/// What one argument of a launch asks for: play a file, or open a link. Anything else is ignored.
fn open_arg(state: &mut AppState, arg: &str) -> Option<Effect> {
    if arg.starts_with("http://") || arg.starts_with("https://") {
        // 07's import dialog takes the link from `pending_link` when it opens
        state.desktop.pending_link = Some(arg.to_string());
        return Some(Effect::Dialog(Dialog::Import));
    }
    let path = Path::new(arg);
    let audio = path
        .extension()
        .is_some_and(|e| AUDIO.iter().any(|a| e.eq_ignore_ascii_case(a)));
    audio.then(|| {
        Effect::Player(audio::Command::PlayList {
            songs: vec![QueueSong::from(local_song(path))],
            start: 0,
            from: None,
        })
    })
}

pub(crate) fn update(state: &mut AppState, m: Msg) -> Vec<Effect> {
    let e = match m {
        Msg::Event(e) => e,
        Msg::TrayOn(on) => {
            state.desktop.tray_on = on;
            return vec![];
        }
        Msg::BotStatus(s) => {
            state.desktop.bot = Some(s);
            return vec![];
        }
        Msg::Update(view, available) => {
            state.desktop.update = Some(view);
            state.desktop.update_available = available;
            return vec![];
        }
        Msg::LinkTaken => {
            state.desktop.pending_link = None;
            return vec![];
        }
    };
    match e {
        DesktopEvent::Raise { activation_token } => {
            state.desktop.activation_token = activation_token;
            vec![Effect::Window(WindowOp::Raise)]
        }
        DesktopEvent::Quit => vec![Effect::Quit],
        DesktopEvent::Player(c) => vec![Effect::Player(player_command(c))],
        DesktopEvent::Open(args) => {
            let mut out = vec![Effect::Window(WindowOp::Raise)];
            out.extend(args.iter().filter_map(|a| open_arg(state, a)));
            out
        }
    }
}
