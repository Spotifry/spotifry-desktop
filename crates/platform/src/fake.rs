//! In-memory stand-ins for the desktop parts, for the app's tests and other lanes.

use crate::bot::{BotMember, BotPlace, BotServer, BotStatus, RulesStore, TokenStore};
use crate::updates::{Opener, Release, ReleaseList, Updates};
use crate::{DesktopEvent, EventTx, NowPlaying};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, watch};

pub struct FakeDesktop {
    pub events: EventTx,
    pub published: Arc<Mutex<Vec<NowPlaying>>>,
}

impl FakeDesktop {
    pub fn new() -> (FakeDesktop, mpsc::UnboundedReceiver<DesktopEvent>) {
        let (events, rx) = mpsc::unbounded_channel();
        (
            FakeDesktop {
                events,
                published: Arc::default(),
            },
            rx,
        )
    }
    /// A key, tray click or second launch.
    pub fn press(&self, e: DesktopEvent) {
        let _ = self.events.send(e);
    }
    /// What the app handed to the media controls, as `MediaControls::publish` would get it.
    pub fn publish(&self, n: &NowPlaying) {
        self.published.lock().unwrap().push(n.clone());
    }
    pub fn published(&self) -> Vec<NowPlaying> {
        self.published.lock().unwrap().clone()
    }
}

pub struct FakeBot {
    dir: PathBuf,
    status: watch::Sender<BotStatus>,
    servers: watch::Sender<Vec<BotServer>>,
    in_voice: watch::Sender<bool>,
    place: Mutex<Option<BotPlace>>,
    rules: RulesStore,
    tokens: TokenStore,
}

impl FakeBot {
    pub fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "spotifry-fake-bot-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::create_dir_all(&dir);
        FakeBot {
            status: watch::channel(BotStatus::Off).0,
            servers: watch::channel(Vec::new()).0,
            in_voice: watch::channel(false).0,
            place: Mutex::new(None),
            rules: RulesStore::open(dir.join("discord-bot-rules.json")),
            tokens: TokenStore::open(dir.join("discord-bot.token")),
            dir,
        }
    }

    pub fn set_status(&self, s: BotStatus) {
        self.status.send_replace(s);
    }
    pub fn set_servers(&self, s: Vec<BotServer>) {
        self.servers.send_replace(s);
    }

    pub fn start(&self) {
        self.set_status(BotStatus::Online {
            name: "Test bot".into(),
        });
    }
    pub fn stop(&self) {
        self.clear_voice();
        self.set_status(BotStatus::Off);
    }
    pub async fn close(&self) {
        self.stop();
    }
    pub fn status(&self) -> watch::Receiver<BotStatus> {
        self.status.subscribe()
    }
    pub fn servers(&self) -> watch::Receiver<Vec<BotServer>> {
        self.servers.subscribe()
    }
    pub fn place(&self) -> Option<BotPlace> {
        self.place.lock().unwrap().clone()
    }
    pub fn in_voice(&self) -> watch::Receiver<bool> {
        self.in_voice.subscribe()
    }
    pub fn members_intent(&self) -> bool {
        true
    }
    pub fn added_by(&self, _song: &model::SongId) -> Option<String> {
        None
    }
    pub async fn listeners(&self) -> Vec<BotMember> {
        Vec::new()
    }
    pub async fn members(&self, _server: &str, _query: &str) -> Vec<BotMember> {
        Vec::new()
    }
    /// Some(reason) when the server or channel isn't in `set_servers`.
    pub async fn join_quietly(&self, server: &str, channel: &str) -> Option<String> {
        let found = self.servers.borrow().iter().find(|s| s.id == server).and_then(|s| {
            let c = s.voice.iter().find(|c| c.id == channel)?;
            Some(BotPlace {
                server_id: s.id.clone(),
                server_name: s.name.clone(),
                channel_id: c.id.clone(),
                channel_name: c.name.clone(),
            })
        });
        let Some(p) = found else {
            return Some("That voice channel isn't there.".into());
        };
        self.enter(p);
        None
    }
    pub async fn move_to(&self, channel: &str) -> Option<String> {
        let server = self.place()?.server_id;
        self.join_quietly(&server, channel).await
    }
    pub async fn leave_voice(&self) {
        self.clear_voice();
        if *self.status.borrow() != BotStatus::Off {
            self.start();
        }
    }
    pub fn rules(&self) -> &RulesStore {
        &self.rules
    }
    pub fn tokens(&self) -> &TokenStore {
        &self.tokens
    }

    fn enter(&self, p: BotPlace) {
        self.set_status(BotStatus::InVoice {
            name: "Test bot".into(),
            channel: p.channel_name.clone(),
            listeners: 1,
        });
        *self.place.lock().unwrap() = Some(p);
        self.in_voice.send_replace(true);
    }
    fn clear_voice(&self) {
        *self.place.lock().unwrap() = None;
        self.in_voice.send_replace(false);
    }
}

impl Default for FakeBot {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for FakeBot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Updates whose release list holds `available`, or nothing. Call inside a tokio runtime.
pub fn fake_updates(available: Option<Release>) -> Updates {
    let sys = crate::updates::System::current();
    let list: ReleaseList = Arc::new(move || {
        let text = match &available {
            Some(r) => serde_json::json!([{
                "html_url": r.page, "draft": false, "prerelease": false,
                "assets": [{
                    "name": crate::updates::asset_name(&r.version, sys, std::env::consts::ARCH),
                    "browser_download_url": r.file, "size": r.size,
                    "digest": r.sha256.as_ref().map(|s| format!("sha256:{s}")),
                }],
            }])
            .to_string(),
            None => "[]".into(),
        };
        Box::pin(async move { Ok(text) })
    });
    Updates::new(
        tokio::runtime::Handle::current(),
        reqwest::Client::new(),
        env!("CARGO_PKG_VERSION"),
        0,
        list,
    )
    .with_opener(fake_opener())
}

static OPENED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Opens nothing: keeps the link for `opened`, so tests never start a browser.
pub fn fake_opener() -> Opener {
    Arc::new(|url: &str| OPENED.lock().unwrap_or_else(|e| e.into_inner()).push(url.to_owned()))
}

/// Every link a fake opener was handed in this test binary, oldest first.
pub fn opened() -> Vec<String> {
    OPENED.lock().unwrap_or_else(|e| e.into_inner()).clone()
}
