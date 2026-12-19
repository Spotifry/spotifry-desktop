//! The live link to Discord: the shard, the cache of servers, who the bot answers, and what each slash command, button
//! and suggestion box does. Every event goes through `Gateway::handle`, so a recorded payload can be replayed into it
//! without a socket.

use super::guilds::Guilds;
use super::perms::{FoundOnce, RateLimit, owner_in, refused_intent};
use super::rest::Rest;
use super::{Act, BotError, BotMember, BotPlace, BotServer, Caller, CardKeeper, Commands, Reply, message_json};
use crate::BoxFut;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use twilight_gateway::{CloseFrame, Event, Intents, MessageSender, Shard, ShardId, StreamExt};
use twilight_model::application::interaction::application_command::CommandOptionValue;
use twilight_model::application::interaction::{Interaction, InteractionData, InteractionType};
use twilight_model::channel::ChannelType;
use twilight_model::gateway::payload::incoming::VoiceStateUpdate;

const PRIVATE: u64 = 1 << 6;
const EMPTY_VOICE_MS: u64 = 30_000;

/// What the gateway needs from the voice side of the bot (the sound itself lives there).
pub trait VoiceHost: Send + Sync {
    /// Where the bot plays now; None when it is in no voice channel.
    fn place(&self) -> Option<BotPlace>;
    /// A command was typed in this channel: the player card goes there.
    fn command_in(&self, channel: &str);
    /// Into a voice channel; the reason as text when it couldn't.
    fn join(&self, server: &str, channel: &str) -> BoxFut<Result<(), String>>;
    /// Out of the voice channel on purpose.
    fn leave(&self) -> BoxFut<()>;
    /// Out of the voice channel without the bot's say (kicked, disconnected).
    fn left(&self);
    /// Dragged to another voice channel of the same server.
    fn moved(&self, server: &str, channel: &str, channel_name: &str);
    /// How many people listen now.
    fn listeners(&self, n: u32);
    fn reconnecting(&self, on: bool);
    /// The gateway closed for good (the token was revoked, an intent was withdrawn).
    fn failed(&self, e: BotError);
    /// A voice event of the bot's own (`VOICE_STATE_UPDATE`, `VOICE_SERVER_UPDATE`): the voice link needs it.
    fn voice_event(&self, _ev: Event) -> BoxFut<()> {
        Box::pin(async {})
    }
}

struct Me {
    id: String,
    name: String,
    app: String,
}

pub struct Gateway {
    rest: Rest,
    commands: Arc<Commands>,
    keeper: Arc<CardKeeper>,
    host: Arc<dyn VoiceHost>,
    guilds: Guilds,
    owners: Arc<FoundOnce<HashSet<String>>>,
    allowed: Mutex<HashSet<String>>,
    limit: Mutex<RateLimit>,
    me: Mutex<Option<Me>>,
    /// Servers `READY` listed that haven't arrived yet; any other `GUILD_CREATE` is a server the bot just joined.
    initial: Mutex<HashSet<String>>,
    members_intent: AtomicBool,
    servers: watch::Sender<Vec<BotServer>>,
    empty_timer: Mutex<Option<JoinHandle<()>>>,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn act_of(command: &str) -> Option<Act> {
    Some(match command {
        "play" => Act::Play,
        "playlist" => Act::Playlist,
        "skip" => Act::Skip,
        "pause" => Act::Pause,
        "resume" => Act::Resume,
        "queue" => Act::Queue,
        "nowplaying" => Act::Now,
        "leave" => Act::Leave,
        _ => return None,
    })
}

fn private_data(text: &str) -> Value {
    json!({"content": text, "flags": PRIVATE})
}

fn card_data(card: &super::Card, private: bool) -> Value {
    let mut d = message_json(card);
    if private {
        d["flags"] = json!(d["flags"].as_u64().unwrap_or(0) | PRIVATE);
    }
    d
}

fn panic_text(e: tokio::task::JoinError) -> String {
    match e.try_into_panic() {
        Ok(p) => p
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| p.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unknown".into()),
        Err(e) => e.to_string(),
    }
}

/// Parses one gateway message the way the shard does, for replaying recorded payloads.
pub fn parse_event(json: &str) -> Result<Event, String> {
    use serde::de::DeserializeSeed;
    use twilight_model::gateway::event::GatewayEventDeserializer;
    let seed = GatewayEventDeserializer::from_json(json).ok_or("not a gateway message")?;
    let ev = seed
        .deserialize(&mut serde_json::Deserializer::from_str(json))
        .map_err(|e| e.to_string())?;
    Ok(ev.into())
}

impl Gateway {
    pub fn new(
        rest: Rest,
        commands: Arc<Commands>,
        keeper: Arc<CardKeeper>,
        host: Arc<dyn VoiceHost>,
        guilds: Guilds,
        owners: Arc<FoundOnce<HashSet<String>>>,
    ) -> Arc<Self> {
        Arc::new(Gateway {
            rest,
            commands,
            keeper,
            host,
            guilds,
            owners,
            allowed: Mutex::new(HashSet::new()),
            limit: Mutex::new(RateLimit::new(5, 10_000)),
            me: Mutex::new(None),
            initial: Mutex::new(HashSet::new()),
            members_intent: AtomicBool::new(false),
            servers: watch::channel(Vec::new()).0,
            empty_timer: Mutex::new(None),
        })
    }

    pub fn servers(&self) -> watch::Receiver<Vec<BotServer>> {
        self.servers.subscribe()
    }

    pub fn members_intent(&self) -> bool {
        self.members_intent.load(Ordering::Relaxed)
    }

    pub fn name(&self) -> String {
        self.me
            .lock()
            .unwrap()
            .as_ref()
            .map(|m| m.name.clone())
            .unwrap_or_default()
    }

    /// Servers where an owner is a member: the only ones the bot answers in.
    pub fn is_allowed(&self, guild: &str) -> bool {
        self.allowed.lock().unwrap().contains(guild)
    }

    /// The people (not bots) in the bot's voice channel.
    pub fn listeners(&self) -> Vec<BotMember> {
        self.host
            .place()
            .map(|p| self.guilds.listeners(&p.server_id, &p.channel_id))
            .unwrap_or_default()
    }

    /// People to pick from on the page: with the members intent a search by name, else those seen.
    pub async fn members(&self, server: &str, query: &str) -> Vec<BotMember> {
        let q = query.trim();
        let intent = self.members_intent();
        if intent
            && !q.is_empty()
            && let Ok(found) = self.rest.search_members(server, q, 25).await
        {
            return found;
        }
        self.guilds.seen_members(server, q, intent)
    }

    pub fn bot_id(&self) -> String {
        self.me
            .lock()
            .unwrap()
            .as_ref()
            .map(|m| m.id.clone())
            .unwrap_or_default()
    }

    fn publish_servers(&self) {
        let now = self.guilds.servers(&self.bot_id());
        self.servers.send_if_modified(|s| {
            let changed = *s != now;
            if changed {
                *s = now;
            }
            changed
        });
    }

    async fn owners_now(&self) -> HashSet<String> {
        self.owners
            .get(now_ms(), || self.rest.owners())
            .await
            .unwrap_or_default()
    }

    /// Stays in the server with the commands when an owner is a member, leaves it when none is, waits when it can't tell.
    pub async fn vet(&self, guild: &str) {
        let owners = self.owners_now().await;
        let mut known = std::collections::HashMap::new();
        for id in &owners {
            let v = if self.guilds.is_member(guild, id) {
                Some(true)
            } else {
                self.rest.member(guild, id).await.unwrap_or(None)
            };
            known.insert(id.clone(), v);
        }
        match owner_in(&owners, |id| known.get(id).copied().flatten()) {
            Some(true) => {
                if self.allowed.lock().unwrap().insert(guild.to_string()) {
                    let app = self
                        .me
                        .lock()
                        .unwrap()
                        .as_ref()
                        .map(|m| m.app.clone())
                        .unwrap_or_default();
                    if let Err(e) = self.rest.register_commands(&app, guild).await {
                        eprintln!("discord bot: commands not registered: {e}");
                    }
                }
            }
            Some(false) => {
                self.allowed.lock().unwrap().remove(guild);
                eprintln!("discord bot: leaving {}, no owner there", self.guilds.name_of(guild));
                if let Err(e) = self.rest.leave_guild(guild).await {
                    eprintln!("discord bot: couldn't leave: {e}");
                }
            }
            None => {}
        }
    }

    pub async fn vet_all(&self) {
        for g in self.guilds.ids() {
            self.vet(&g).await;
        }
    }

    /// One event from the shard. Commands and buttons run to the end here, so the shard loop starts a task for those.
    pub async fn handle(self: &Arc<Self>, ev: Event) {
        match &ev {
            Event::Ready(r) => {
                let again = self.me.lock().unwrap().is_some();
                *self.me.lock().unwrap() = Some(Me {
                    id: r.user.id.to_string(),
                    name: r.user.name.clone(),
                    app: r.application.id.to_string(),
                });
                *self.initial.lock().unwrap() = r.guilds.iter().map(|g| g.id.to_string()).collect();
                if again {
                    self.host.reconnecting(false);
                }
                return;
            }
            Event::Resumed => return self.host.reconnecting(false),
            Event::GatewayClose(_) => return self.host.reconnecting(true),
            Event::InteractionCreate(i) => return self.interaction(i.0.clone()).await,
            _ => {}
        }
        if matches!(&ev, Event::VoiceStateUpdate(_) | Event::VoiceServerUpdate(_)) {
            self.host.voice_event(ev.clone()).await;
        }
        let new_guild = match &ev {
            Event::GuildCreate(g) => {
                let id = g.id().to_string();
                !self.initial.lock().unwrap().remove(&id) && !self.guilds.has(&id)
            }
            _ => false,
        };
        if let Event::GuildDelete(d) = &ev
            && d.unavailable != Some(true)
        {
            self.allowed.lock().unwrap().remove(&d.id.to_string());
        }
        if self.guilds.apply(&ev) {
            self.publish_servers();
        }
        if let Event::GuildCreate(g) = &ev
            && new_guild
        {
            self.vet(&g.id().to_string()).await;
        }
        if let Event::VoiceStateUpdate(v) = &ev {
            self.voice_update(v);
        }
    }

    // ---- voice

    fn voice_update(self: &Arc<Self>, v: &VoiceStateUpdate) {
        let Some(was) = self.host.place() else { return };
        if v.0.guild_id.map(|g| g.to_string()).as_deref() != Some(was.server_id.as_str()) {
            return;
        }
        let cancel = |this: &Self| {
            if let Some(t) = this.empty_timer.lock().unwrap().take() {
                t.abort();
            }
        };
        if v.0.user_id.to_string() == self.bot_id() {
            match v.0.channel_id {
                // disconnected or kicked: that is leaving
                None => {
                    cancel(self);
                    return self.host.left();
                }
                // dragged to another channel: still in Discord
                Some(c) if c.to_string() != was.channel_id => {
                    let id = c.to_string();
                    let name = self.guilds.channel_name(&was.server_id, &id).unwrap_or_default();
                    self.host.moved(&was.server_id, &id, &name);
                }
                _ => {}
            }
        }
        let Some(p) = self.host.place() else { return };
        let n = self.guilds.listeners(&p.server_id, &p.channel_id).len();
        self.host.listeners(n as u32);
        // nobody left to listen: leave after 30 s, unless someone comes back.
        // An unrelated update must not restart a timer that is already running.
        if n > 0 {
            cancel(self);
        } else if self
            .empty_timer
            .lock()
            .unwrap()
            .as_ref()
            .is_none_or(|t| t.is_finished())
        {
            let this = self.clone();
            *self.empty_timer.lock().unwrap() = Some(tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(EMPTY_VOICE_MS)).await;
                if let Some(now) = this.host.place()
                    && this.guilds.listeners(&now.server_id, &now.channel_id).is_empty()
                {
                    this.host.leave().await;
                }
            }));
        }
    }

    // ---- interactions

    fn caller(&self, i: &Interaction) -> Caller {
        let guild = i.guild_id.map(|g| g.to_string()).unwrap_or_default();
        let member = i.member.as_ref();
        let user = member.and_then(|m| m.user.as_ref());
        let user_id = user.map(|u| u.id.to_string()).unwrap_or_default();
        let voice = self.guilds.voice_of(&guild, &user_id);
        let ch = i.channel.as_ref();
        let thread = ch.is_some_and(|c| {
            matches!(
                c.kind,
                ChannelType::AnnouncementThread | ChannelType::PublicThread | ChannelType::PrivateThread
            )
        });
        Caller {
            voice_channel_id: voice.as_ref().map(|v| v.0.clone()),
            voice_channel_name: voice.map(|v| v.1),
            role_ids: member
                .map(|m| m.roles.iter().map(|r| r.to_string()).collect())
                .unwrap_or_default(),
            channel_id: ch.map(|c| c.id.to_string()).unwrap_or_default(),
            channel_name: ch.and_then(|c| c.name.clone()).unwrap_or_default(),
            user_name: member
                .and_then(|m| m.nick.clone())
                .or_else(|| user.and_then(|u| u.global_name.clone()))
                .or_else(|| user.map(|u| u.name.clone()))
                .unwrap_or_default(),
            parent_channel_id: ch
                .filter(|_| thread)
                .and_then(|c| c.parent_id)
                .map(|p| p.to_string())
                .unwrap_or_default(),
            server_id: guild,
            user_id,
        }
    }

    /// Why this person gets no answer in the server, or None when they get one.
    fn refused(self: &Arc<Self>, guild: &str, user: &str) -> Option<&'static str> {
        if !self.limit.lock().unwrap().allow(user, now_ms()) {
            return Some("Slow down a little, then try again.");
        }
        if self.is_allowed(guild) {
            return None;
        }
        // not known yet (the owner lookup failed at start): look again
        let (this, guild) = (self.clone(), guild.to_string());
        tokio::spawn(async move { this.vet(&guild).await });
        Some("I only play in my owner's servers.")
    }

    async fn callback(&self, i: &Interaction, body: Value) {
        if let Err(e) = self.rest.interaction_reply(&i.id.to_string(), &i.token, body).await {
            eprintln!("discord bot: no answer sent: {e}");
        }
    }

    async fn followup(&self, i: &Interaction, body: Value) {
        if let Err(e) = self.rest.followup(&i.application_id.to_string(), &i.token, body).await {
            eprintln!("discord bot: no answer sent: {e}");
        }
    }

    async fn delete_original(&self, i: &Interaction) {
        let _ = self.rest.delete_original(&i.application_id.to_string(), &i.token).await;
    }

    async fn interaction(self: &Arc<Self>, i: Interaction) {
        if i.guild_id.is_none() {
            return;
        }
        match i.kind {
            InteractionType::ApplicationCommand => self.command(i).await,
            InteractionType::MessageComponent => self.button(i).await,
            InteractionType::ApplicationCommandAutocomplete => self.autocomplete(i).await,
            _ => {}
        }
    }

    async fn command(self: &Arc<Self>, i: Interaction) {
        let Some(InteractionData::ApplicationCommand(data)) = &i.data else {
            return;
        };
        let c = self.caller(&i);
        if let Some(t) = self.refused(&c.server_id, &c.user_id) {
            return self.callback(&i, json!({"type": 4, "data": private_data(t)})).await;
        }
        let name = data.name.clone();
        let arg = data
            .options
            .iter()
            .find_map(|o| match &o.value {
                CommandOptionValue::String(s) => Some(s.clone()),
                _ => None,
            })
            .unwrap_or_default();
        let Some(act) = act_of(&name) else {
            return self
                .callback(&i, json!({"type": 4, "data": private_data("I don't know that one.")}))
                .await;
        };
        // the first answer decides public or private, so a refusal is known before it
        if let Some(r) = self.commands.check(&c, act, true) {
            let t = if let Reply::Text { text, .. } = r {
                text
            } else {
                String::new()
            };
            return self.callback(&i, json!({"type": 4, "data": private_data(&t)})).await;
        }
        // a refused command doesn't move the card to its channel
        self.host.command_in(&c.channel_id);
        self.callback(&i, json!({"type": 5})).await;
        let cmds = self.commands.clone();
        let who = c.clone();
        let ran = tokio::spawn(async move {
            match name.as_str() {
                "play" => cmds.play(&who, &arg).await,
                "playlist" => cmds.playlist(&who, &arg).await,
                "skip" => cmds.skip(&who),
                "pause" => cmds.pause(&who),
                "resume" => cmds.resume(&who),
                "queue" => cmds.queue(&who, 1),
                "nowplaying" => cmds.now_playing(&who),
                _ => cmds.leave(&who),
            }
        })
        .await;
        let mut reply = ran.unwrap_or_else(|e| Reply::Text {
            text: format!("Something went wrong: {}", panic_text(e)),
            private: true,
        });
        if matches!(&reply, Reply::Text { text, .. } if act == Act::Leave && text == "Bye.") {
            self.host.leave().await;
        }
        if let Reply::Join {
            server_id,
            channel_id,
            then,
        } = reply
        {
            reply = match self.host.join(&server_id, &channel_id).await {
                Ok(()) => *then,
                Err(m) => Reply::Text {
                    text: format!(
                        "I couldn't join the voice channel: {}",
                        if m.is_empty() { "Discord refused." } else { &m }
                    ),
                    private: true,
                },
            };
        }
        self.answer(&i, reply, &c.channel_id).await;
    }

    /// Sends a command's answer after "thinking…": a private one replaces it with one only the person sees.
    async fn answer(&self, i: &Interaction, reply: Reply, channel: &str) {
        match reply {
            Reply::Text { text, private: false } => self.followup(i, json!({"content": text})).await,
            Reply::Text { text, private: true } => self.privately(i, private_data(&text)).await,
            Reply::Card { card, private: false } => self.followup(i, card_data(&card, false)).await,
            Reply::Card { card, private: true } => self.privately(i, card_data(&card, true)).await,
            // the new player card is the answer: "thinking…" goes
            Reply::ShowPlayer => {
                if self.keeper.show_in(channel).await {
                    self.delete_original(i).await
                } else {
                    self.privately(i, private_data("I can't post in this channel.")).await
                }
            }
            Reply::EditCard(_) | Reply::Done | Reply::Join { .. } => self.delete_original(i).await,
        }
    }

    async fn privately(&self, i: &Interaction, body: Value) {
        self.delete_original(i).await;
        self.followup(i, body).await;
    }

    async fn button(self: &Arc<Self>, i: Interaction) {
        let Some(InteractionData::MessageComponent(data)) = &i.data else {
            return;
        };
        let id = data.custom_id.clone();
        if !id.starts_with("mb:") {
            return;
        }
        let c = self.caller(&i);
        if let Some(t) = self.refused(&c.server_id, &c.user_id) {
            return self.callback(&i, json!({"type": 4, "data": private_data(t)})).await;
        }
        let message = i.message.as_ref().map(|m| m.id.to_string()).unwrap_or_default();
        let cmds = self.commands.clone();
        let who = c.clone();
        let mid = id.clone();
        let reply = tokio::spawn(async move { cmds.button(&who, &mid, &message) })
            .await
            .unwrap_or_else(|e| Reply::Text {
                text: format!("Something went wrong: {}", panic_text(e)),
                private: true,
            });
        match reply {
            Reply::Text { text, private } => {
                let d = if private {
                    private_data(&text)
                } else {
                    json!({"content": text})
                };
                self.callback(&i, json!({"type": 4, "data": d})).await;
            }
            Reply::Card { card, private } => {
                self.callback(&i, json!({"type": 4, "data": card_data(&card, private)}))
                    .await;
            }
            Reply::EditCard(card) => {
                self.callback(&i, json!({"type": 7, "data": card_data(&card, false)}))
                    .await
            }
            Reply::Done => {
                self.callback(&i, json!({"type": 6})).await;
                if id == "mb:leave" {
                    self.host.leave().await;
                }
            }
            Reply::ShowPlayer | Reply::Join { .. } => self.callback(&i, json!({"type": 6})).await,
        }
    }

    async fn autocomplete(self: &Arc<Self>, i: Interaction) {
        let Some(InteractionData::ApplicationCommand(data)) = &i.data else {
            return;
        };
        if data.name != "playlist" {
            return;
        }
        let c = self.caller(&i);
        // the playlist names are the owner's: only for those who may play one
        let mut choices = Vec::new();
        if self.is_allowed(&c.server_id) && self.commands.check(&c, Act::Playlist, true).is_none() {
            let typed = data
                .options
                .iter()
                .find_map(|o| match &o.value {
                    CommandOptionValue::Focused(v, _) => Some(v.clone()),
                    _ => None,
                })
                .unwrap_or_default();
            choices = self
                .commands
                .playlist_names(&typed)
                .await
                .into_iter()
                .map(|n| {
                    let n: String = n.chars().take(100).collect();
                    json!({"name": n, "value": n})
                })
                .collect();
        }
        self.callback(&i, json!({"type": 8, "data": {"choices": choices}}))
            .await;
    }
}

// ---- the shard

/// The shard and the task that feeds the gateway from it.
pub struct Connection {
    pub name: String,
    pub members_intent: bool,
    /// Sends to Discord through the shard, such as the voice join.
    pub sender: MessageSender,
    task: JoinHandle<()>,
}

impl Connection {
    pub fn close(&self) {
        self.task.abort();
    }
}

fn intents(members: bool) -> Intents {
    let base = Intents::GUILDS | Intents::GUILD_VOICE_STATES;
    if members { base | Intents::GUILD_MEMBERS } else { base }
}

fn close_error(f: &Option<CloseFrame<'static>>) -> Option<BotError> {
    match f.as_ref().map(|f| f.code) {
        Some(4004) => Some(BotError::InvalidToken),
        Some(4014) => Some(BotError::RefusedIntent),
        _ => None,
    }
}

/// Opens the shard and waits for `READY` and every server it lists (10 s at most), so the name and the servers are
/// known. A refused members intent starts it again without.
async fn open(gw: &Arc<Gateway>, token: &str, members: bool) -> Result<Shard, BotError> {
    let mut shard = Shard::new(ShardId::ONE, token.to_string(), intents(members));
    let mut deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let mut ready = false;
    loop {
        let next = tokio::time::timeout_at(deadline, shard.next_event(twilight_gateway::EventTypeFlags::all())).await;
        let ev = match next {
            Ok(Some(Ok(ev))) => ev,
            Ok(Some(Err(_))) => continue,
            Ok(None) => return Err(BotError::Network),
            // READY came but a server never did: start anyway
            Err(_) if ready => break,
            Err(_) => return Err(BotError::Network),
        };
        if let Event::GatewayClose(f) = &ev
            && let Some(e) = close_error(f)
        {
            return Err(e);
        }
        let is_ready = matches!(ev, Event::Ready(_));
        gw.handle(ev).await;
        if is_ready {
            ready = true;
            deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        }
        if ready && gw.initial.lock().unwrap().is_empty() {
            break;
        }
    }
    // a server that arrives late is a new one
    gw.initial.lock().unwrap().clear();
    Ok(shard)
}

/// Logs in. The members intent is asked for first; when Discord refuses it, it starts again without.
pub async fn connect(gw: &Arc<Gateway>, token: &str) -> Result<Connection, BotError> {
    let mut members = true;
    let mut shard = match open(gw, token, true).await {
        Err(e) if refused_intent(&e) => {
            eprintln!("discord bot: no Server Members Intent, starting without it");
            members = false;
            open(gw, token, false).await?
        }
        other => other?,
    };
    gw.members_intent.store(members, Ordering::Relaxed);
    gw.publish_servers();
    let sender = shard.sender();
    // the owner is asked at start; a failed lookup is tried again on a later command
    let g = gw.clone();
    tokio::spawn(async move {
        g.owners_now().await;
        g.vet_all().await;
    });
    let g = gw.clone();
    let task = tokio::spawn(async move {
        while let Some(next) = shard.next_event(twilight_gateway::EventTypeFlags::all()).await {
            let Ok(ev) = next else { continue };
            if let Event::GatewayClose(f) = &ev
                && let Some(e) = close_error(f)
            {
                return g.host.failed(e);
            }
            match ev {
                // commands take their time: the shard keeps reading
                Event::InteractionCreate(_) => {
                    let g = g.clone();
                    tokio::spawn(async move { g.handle(ev).await });
                }
                ev => g.handle(ev).await,
            }
        }
    });
    Ok(Connection {
        name: gw.name(),
        members_intent: members,
        sender,
        task,
    })
}
