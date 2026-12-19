//! The bot as a whole: started and stopped from Settings, joining, moving and leaving voice channels, the player
//! card that appears when music plays. Discord itself sits behind `BotConnection`, so tests pass a fake one.

use super::{
    BotAudio, BotError, BotLibrary, BotMember, BotPlace, BotPlayer, BotServer, BotStatus, CardKeeper, ChatOut,
    Commands, FoundOnce, Guilds, RulesStore, TokenStore, failure_text,
};
use crate::{BoxFut, MediaCommand};
use model::SongId;
use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use twilight_gateway::Event;

use super::gateway::VoiceHost;

const CARD_TICK: Duration = Duration::from_secs(15);
const OFF: &str = "The bot is off.";
const SHUTDOWN: Duration = Duration::from_secs(5);

/// The live link to Discord: the shard, the rest calls and the voice. The real one is `link::connector`.
pub trait BotConnection: Send + Sync {
    fn name(&self) -> String;
    /// Discord let the bot see every member of its servers (Server Members Intent).
    fn members_intent(&self) -> bool {
        false
    }
    fn servers(&self) -> watch::Receiver<Vec<BotServer>> {
        watch::channel(Vec::new()).1
    }
    /// People to pick as DJs whose name has `query`.
    fn members(&self, _server: &str, _query: &str) -> BoxFut<Vec<BotMember>> {
        Box::pin(async { Vec::new() })
    }
    /// Who is in the bot's voice channel, bots left out.
    fn listeners(&self) -> Vec<BotMember> {
        Vec::new()
    }
    /// Into this voice channel, or over to it from another of the same server; where the bot is now.
    fn join(&self, _server: &str, _channel: &str) -> BoxFut<Result<BotPlace, String>> {
        Box::pin(async { Err("join".to_string()) })
    }
    fn leave_voice(&self) -> BoxFut<()> {
        Box::pin(async {})
    }
    /// Where the bot's cards are posted and edited; None: no cards.
    fn chat(&self) -> Option<Arc<dyn ChatOut>> {
        None
    }
    /// The bot's own voice events, for the voice link.
    fn voice_event(&self, _ev: Event) -> BoxFut<()> {
        Box::pin(async {})
    }
    /// Leaves voice and closes the shard.
    fn close(&self) -> BoxFut<()>;
}

/// Logs in with the token; the core gives it what the gateway needs.
pub type Connector =
    Arc<dyn Fn(String, Arc<BotCore>) -> BoxFut<Result<Arc<dyn BotConnection>, BotError>> + Send + Sync>;

/// What the cache and the owner lookup hold: new at every start, so a restart doesn't see servers it has left.
#[derive(Clone)]
struct Live {
    guilds: Guilds,
    owners: Arc<FoundOnce<HashSet<String>>>,
}

impl Live {
    fn new() -> Live {
        Live {
            guilds: Guilds::new(),
            owners: Arc::new(FoundOnce::new(30_000)),
        }
    }
}

/// What the commands and the card keeper read while they run.
struct Shared {
    place: Mutex<Option<BotPlace>>,
    status: watch::Sender<BotStatus>,
    live: RwLock<Live>,
}

/// The card keeper's chat: whatever connection is current.
struct Chat(Arc<RwLock<Option<Arc<dyn ChatOut>>>>);

impl ChatOut for Chat {
    fn post(&self, channel: &str, card: &super::Card) -> BoxFut<Result<String, BotError>> {
        match self.0.read().unwrap().clone() {
            Some(c) => c.post(channel, card),
            None => Box::pin(async { Err(BotError::Other("the bot is off".into())) }),
        }
    }
    fn edit(&self, channel: &str, message: &str, card: &super::Card) -> BoxFut<Result<bool, BotError>> {
        match self.0.read().unwrap().clone() {
            Some(c) => c.edit(channel, message, card),
            None => Box::pin(async { Err(BotError::Other("the bot is off".into())) }),
        }
    }
}

#[derive(Default)]
struct State {
    conn: Option<Arc<dyn BotConnection>>,
    starting: bool,
    /// Goes up at every stop: a start that finishes under another number was stopped meanwhile.
    epoch: u64,
    tasks: Vec<JoinHandle<()>>,
}

pub struct BotCore {
    rt: tokio::runtime::Handle,
    player: Arc<dyn BotPlayer>,
    audio: Arc<dyn BotAudio>,
    shared: Arc<Shared>,
    keeper: Arc<CardKeeper>,
    commands: Arc<Commands>,
    chat: Arc<RwLock<Option<Arc<dyn ChatOut>>>>,
    rules: Arc<RulesStore>,
    tokens: TokenStore,
    connector: Connector,
    state: Mutex<State>,
    servers: watch::Sender<Vec<BotServer>>,
    in_voice: watch::Sender<bool>,
    /// Where the last command was typed: the player card goes there; None when the music started from the app.
    card_channel: Mutex<Option<String>>,
}

impl BotCore {
    pub fn commands(&self) -> Arc<Commands> {
        self.commands.clone()
    }
    pub fn keeper(&self) -> Arc<CardKeeper> {
        self.keeper.clone()
    }
    pub fn guilds(&self) -> Guilds {
        self.shared.live.read().unwrap().guilds.clone()
    }
    pub fn owners(&self) -> Arc<FoundOnce<HashSet<String>>> {
        self.shared.live.read().unwrap().owners.clone()
    }
    pub fn host(self: &Arc<Self>) -> Arc<dyn VoiceHost> {
        Arc::new(Host(self.clone()))
    }

    fn conn(&self) -> Option<Arc<dyn BotConnection>> {
        self.state.lock().unwrap().conn.clone()
    }

    fn set_status(&self, s: BotStatus) {
        self.shared.status.send_replace(s);
    }

    fn listeners_shown(&self) -> u32 {
        match &*self.shared.status.borrow() {
            BotStatus::InVoice { listeners, .. } => *listeners,
            _ => 0,
        }
    }

    fn start(self: &Arc<Self>) {
        let epoch = {
            let mut st = self.state.lock().unwrap();
            if st.conn.is_some() || st.starting {
                return;
            }
            let Some(token) = self.tokens.read() else {
                self.set_status(BotStatus::Failed("Paste your bot's token first.".into()));
                return;
            };
            self.set_status(BotStatus::Starting);
            st.starting = true;
            *self.shared.live.write().unwrap() = Live::new();
            (st.epoch, token)
        };
        let (epoch, token) = epoch;
        let me = self.clone();
        self.rt.spawn(async move {
            let made = (me.connector)(token, me.clone()).await;
            let (online, late) = {
                let mut st = me.state.lock().unwrap();
                let current = st.epoch == epoch;
                if current {
                    st.starting = false;
                }
                match (current, made) {
                    (true, Ok(c)) => {
                        *me.chat.write().unwrap() = c.chat();
                        st.conn = Some(c.clone());
                        st.tasks.push(me.forward_servers(c.servers()));
                        st.tasks.push(me.watch_cards());
                        me.set_status(BotStatus::Online { name: c.name() });
                        (Some(c), None)
                    }
                    (true, Err(e)) => {
                        tracing::warn!("discord bot: start failed: {e}");
                        me.set_status(BotStatus::Failed(failure_text(&e)));
                        (None, None)
                    }
                    // turned off while it was starting: the late connection is closed
                    (false, Ok(c)) => (None, Some(c)),
                    (false, Err(_)) => (None, None),
                }
            };
            if let Some(c) = late {
                c.close().await;
            }
            if let Some(c) = online {
                tracing::info!("discord bot: online as {}", c.name());
            }
        });
    }

    /// Everything stopped at once; what is left to wait for (the card, the connection) comes back as a future.
    fn halt(&self) -> Option<BoxFut<()>> {
        let (conn, tasks) = {
            let mut st = self.state.lock().unwrap();
            let running = st.conn.is_some() || st.starting;
            st.epoch += 1;
            st.starting = false;
            let conn = st.conn.take();
            let tasks = std::mem::take(&mut st.tasks);
            // a failed start's reason stays on screen when the switch goes off
            if running || !matches!(*self.shared.status.borrow(), BotStatus::Failed(_)) {
                self.set_status(BotStatus::Off);
            }
            (conn, tasks)
        };
        tasks.into_iter().for_each(|t| t.abort());
        let card = self.drop_place();
        self.servers.send_replace(Vec::new());
        let keeper = self.keeper.clone();
        conn.map(|c| -> BoxFut<()> {
            Box::pin(async move {
                if card {
                    keeper.stop().await;
                }
                c.close().await;
            })
        })
    }

    pub fn stop(&self) {
        if let Some(f) = self.halt() {
            self.rt.spawn(f);
        }
    }

    pub async fn close(&self) {
        if let Some(f) = self.halt()
            && tokio::time::timeout(SHUTDOWN, f).await.is_err()
        {
            tracing::warn!("discord bot: shutdown took too long");
        }
    }

    fn forward_servers(&self, mut rx: watch::Receiver<Vec<BotServer>>) -> JoinHandle<()> {
        let tx = self.servers.clone();
        self.rt.spawn(async move {
            loop {
                tx.send_replace(rx.borrow_and_update().clone());
                if rx.changed().await.is_err() {
                    return;
                }
            }
        })
    }

    /// A player card appears when music plays in voice and none is live.
    fn watch_cards(self: &Arc<Self>) -> JoinHandle<()> {
        let me = self.clone();
        self.rt.spawn(async move {
            let mut rx = me.player.changes();
            loop {
                let playing = rx.borrow_and_update().playing;
                let at = me.shared.place.lock().unwrap().clone();
                if let Some(at) = at
                    && playing
                    && !me.keeper.live()
                {
                    let channel = me.card_channel.lock().unwrap().clone().unwrap_or(at.channel_id);
                    me.keeper.show_in(&channel).await;
                }
                if rx.changed().await.is_err() {
                    return;
                }
            }
        })
    }

    // ---- voice

    fn joined(&self, c: &dyn BotConnection, p: BotPlace, quiet: bool) {
        *self.shared.place.lock().unwrap() = Some(p.clone());
        self.in_voice.send_replace(true);
        self.audio.route(true);
        if quiet {
            self.player.send(MediaCommand::Pause);
        }
        let listeners = c.listeners().len() as u32;
        self.set_status(BotStatus::InVoice {
            name: c.name(),
            channel: p.channel_name,
            listeners,
        });
    }

    /// Moved to another channel (from the app, or dragged in Discord): still in Discord, paused.
    fn moved(&self, p: BotPlace) {
        if self.shared.place.lock().unwrap().is_none() {
            return;
        }
        *self.shared.place.lock().unwrap() = Some(p.clone());
        self.player.send(MediaCommand::Pause);
        if let Some(c) = self.conn() {
            self.set_status(BotStatus::InVoice {
                name: c.name(),
                channel: p.channel_name,
                listeners: self.listeners_shown(),
            });
        }
    }

    /// Forgets the voice channel: the sound goes back to the speakers. True when the bot was in one.
    fn drop_place(&self) -> bool {
        if self.shared.place.lock().unwrap().take().is_none() {
            return false;
        }
        self.in_voice.send_replace(false);
        self.audio.route(false);
        true
    }

    /// Out of the voice channel, for whatever reason.
    fn left(self: &Arc<Self>) {
        if !self.drop_place() {
            return;
        }
        let keeper = self.keeper.clone();
        self.rt.spawn(async move { keeper.stop().await });
        if let Some(c) = self.conn() {
            self.set_status(BotStatus::Online { name: c.name() });
        }
    }

    async fn enter(&self, c: Arc<dyn BotConnection>, server: &str, channel: &str, quiet: bool) -> Result<(), String> {
        let p = c.join(server, channel).await?;
        self.joined(&*c, p, quiet);
        Ok(())
    }

    fn join_failed(m: String) -> String {
        format!(
            "I couldn't join: {}",
            if m.is_empty() { "Discord refused." } else { &m }
        )
    }
}

/// The gateway's view of the bot.
struct Host(Arc<BotCore>);

impl VoiceHost for Host {
    fn place(&self) -> Option<BotPlace> {
        self.0.shared.place.lock().unwrap().clone()
    }
    fn command_in(&self, channel: &str) {
        *self.0.card_channel.lock().unwrap() = Some(channel.to_string());
    }
    fn join(&self, server: &str, channel: &str) -> BoxFut<Result<(), String>> {
        let (core, server, channel) = (self.0.clone(), server.to_string(), channel.to_string());
        Box::pin(async move {
            let c = core.conn().ok_or(OFF)?;
            core.enter(c, &server, &channel, false).await
        })
    }
    fn leave(&self) -> BoxFut<()> {
        let core = self.0.clone();
        Box::pin(async move {
            if let Some(c) = core.conn() {
                c.leave_voice().await;
            }
            core.left();
        })
    }
    fn left(&self) {
        // kicked or disconnected: the voice link is still up on our side
        if let Some(c) = self.0.conn() {
            self.0.rt.spawn(async move { c.leave_voice().await });
        }
        self.0.left();
    }
    fn moved(&self, server: &str, channel: &str, channel_name: &str) {
        let Some(was) = self.place() else { return };
        self.0.moved(BotPlace {
            server_id: server.to_string(),
            server_name: was.server_name,
            channel_id: channel.to_string(),
            channel_name: channel_name.to_string(),
        });
    }
    fn listeners(&self, n: u32) {
        self.0.shared.status.send_if_modified(|s| match s {
            BotStatus::InVoice { listeners, .. } if *listeners != n => {
                *listeners = n;
                true
            }
            _ => false,
        });
    }
    fn reconnecting(&self, on: bool) {
        let Some(c) = self.0.conn() else { return };
        let now = if on {
            BotStatus::Reconnecting
        } else {
            match self.place() {
                Some(p) => BotStatus::InVoice {
                    name: c.name(),
                    channel: p.channel_name,
                    listeners: self.0.listeners_shown(),
                },
                None => BotStatus::Online { name: c.name() },
            }
        };
        self.0.set_status(now);
    }
    fn failed(&self, e: BotError) {
        if let Some(f) = self.0.halt() {
            self.0.rt.spawn(f);
        }
        self.0.set_status(BotStatus::Failed(failure_text(&e)));
    }
    fn voice_event(&self, ev: Event) -> BoxFut<()> {
        match self.0.conn() {
            Some(c) => c.voice_event(ev),
            None => Box::pin(async {}),
        }
    }
}

/// Your own Discord bot, run by the app: one at most, started and stopped from Settings. While it is in a voice
/// channel the player's sound goes there instead of the speakers. Joined from the app or moved, it arrives paused.
pub struct DiscordBot {
    core: Arc<BotCore>,
}

impl DiscordBot {
    pub fn new(
        data_dir: &Path,
        rt: tokio::runtime::Handle,
        player: Arc<dyn BotPlayer>,
        library: Arc<dyn BotLibrary>,
        audio: Arc<dyn BotAudio>,
    ) -> Self {
        let connector = super::link::connector(audio.clone());
        Self::with_connector(data_dir, rt, player, library, audio, connector)
    }

    /// The same bot over any connection; tests pass a fake one.
    pub fn with_connector(
        data_dir: &Path,
        rt: tokio::runtime::Handle,
        player: Arc<dyn BotPlayer>,
        library: Arc<dyn BotLibrary>,
        audio: Arc<dyn BotAudio>,
        connector: Connector,
    ) -> Self {
        let rules = Arc::new(RulesStore::open(data_dir.join("discord-bot-rules.json")));
        let shared = Arc::new(Shared {
            place: Mutex::new(None),
            status: watch::channel(BotStatus::Off).0,
            live: RwLock::new(Live::new()),
        });
        let chat: Arc<RwLock<Option<Arc<dyn ChatOut>>>> = Arc::default();
        // the keeper and the commands know each other; neither owns the other
        let commands_cell: Arc<OnceLock<Weak<Commands>>> = Arc::default();
        let (s, cell) = (shared.clone(), commands_cell.clone());
        let keeper = Arc::new(CardKeeper::new(
            Arc::new(Chat(chat.clone())),
            player.clone(),
            Arc::new(move || {
                let place = s.place.lock().unwrap().clone()?;
                let n = match &*s.status.borrow() {
                    BotStatus::InVoice { listeners, .. } => *listeners,
                    _ => 0,
                };
                Some((place.channel_name, n))
            }),
            Arc::new(move |id: &SongId| cell.get()?.upgrade()?.added_by(id)),
            CARD_TICK,
        ));
        let (s1, s2, s3, s4) = (shared.clone(), shared.clone(), shared.clone(), shared.clone());
        let k = Arc::downgrade(&keeper);
        let commands = Arc::new(Commands::new(
            player.clone(),
            library,
            rules.clone(),
            Arc::new(move || s1.live.read().unwrap().owners.cached().unwrap_or_default()),
            Arc::new(move |g| s2.live.read().unwrap().guilds.channel_ids(g)),
            Arc::new(move |g, ch| s3.live.read().unwrap().guilds.voice_name(g, ch)),
            Arc::new(move || s4.place.lock().unwrap().clone()),
            Arc::new(move |m| k.upgrade().is_some_and(|k| k.is_live(m))),
        ));
        let _ = commands_cell.set(Arc::downgrade(&commands));
        DiscordBot {
            core: Arc::new(BotCore {
                rt,
                player,
                audio,
                shared,
                keeper,
                commands,
                chat,
                rules,
                tokens: TokenStore::open(data_dir.join("discord-bot.token")),
                connector,
                state: Mutex::default(),
                servers: watch::channel(Vec::new()).0,
                in_voice: watch::channel(false).0,
                card_channel: Mutex::new(None),
            }),
        }
    }

    /// What the gateway calls into; tests use it to play Discord's part.
    pub fn host(&self) -> Arc<dyn VoiceHost> {
        self.core.host()
    }

    /// The bot's token is read from its file now; without one the status says so.
    pub fn start(&self) {
        self.core.start();
    }

    pub fn stop(&self) {
        self.core.stop();
    }

    /// For good, when the app quits: stops, then waits (5 s at most) for voice and the shard to close.
    pub async fn close(&self) {
        self.core.close().await;
    }

    pub fn status(&self) -> watch::Receiver<BotStatus> {
        self.core.shared.status.subscribe()
    }

    /// The servers the bot is in, with their channels and roles; empty while it is off.
    pub fn servers(&self) -> watch::Receiver<Vec<BotServer>> {
        self.core.servers.subscribe()
    }

    /// Where the bot plays now; None when it is in no voice channel.
    pub fn place(&self) -> Option<BotPlace> {
        self.core.shared.place.lock().unwrap().clone()
    }

    pub fn in_voice(&self) -> watch::Receiver<bool> {
        self.core.in_voice.subscribe()
    }

    pub fn members_intent(&self) -> bool {
        self.core.conn().is_some_and(|c| c.members_intent())
    }

    pub fn added_by(&self, song: &SongId) -> Option<String> {
        self.core.commands.added_by(song)
    }

    pub async fn listeners(&self) -> Vec<BotMember> {
        self.core.conn().map(|c| c.listeners()).unwrap_or_default()
    }

    pub async fn members(&self, server: &str, query: &str) -> Vec<BotMember> {
        match self.core.conn() {
            Some(c) => c.members(server, query).await,
            None => Vec::new(),
        }
    }

    /// Into a voice channel from the app: the sound goes to Discord, paused. The reason when it couldn't, else None.
    pub async fn join_quietly(&self, server: &str, channel: &str) -> Option<String> {
        let Some(c) = self.core.conn() else {
            return Some(OFF.into());
        };
        // music that starts now starts from the app: its card goes to the voice channel's chat
        *self.core.card_channel.lock().unwrap() = None;
        self.core
            .enter(c, server, channel, true)
            .await
            .err()
            .map(BotCore::join_failed)
    }

    /// Over to another voice channel of the same server, paused.
    pub async fn move_to(&self, channel: &str) -> Option<String> {
        let Some(c) = self.core.conn() else {
            return Some(OFF.into());
        };
        let at = self.place()?;
        match c.join(&at.server_id, channel).await {
            Ok(p) => {
                self.core.moved(p);
                None
            }
            Err(m) => Some(BotCore::join_failed(m)),
        }
    }

    pub async fn leave_voice(&self) {
        if let Some(c) = self.core.conn() {
            c.leave_voice().await;
        }
        self.core.left();
    }

    pub fn rules(&self) -> &RulesStore {
        &self.core.rules
    }

    pub fn tokens(&self) -> &TokenStore {
        &self.core.tokens
    }
}
