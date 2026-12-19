//! What the bot knows about each server, kept up to date from the gateway's events: channels with their permission
//! overwrites, roles, the members seen and who is in which voice channel.

use super::perms::can_connect;
use super::{BotMember, BotServer, Named};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use twilight_model::channel::Channel as TwChannel;
use twilight_model::gateway::event::Event;
use twilight_model::guild::{Member, Role};

pub const TEXT: u8 = 0;
pub const VOICE: u8 = 2;

#[derive(Debug, Clone, PartialEq)]
pub struct Overwrite {
    pub id: String,
    pub member: bool,
    pub allow: u64,
    pub deny: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Channel {
    pub id: String,
    pub name: String,
    /// Discord's channel type number: 0 text, 2 voice.
    pub kind: u8,
    pub position: i32,
    pub over: Vec<Overwrite>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RoleInfo {
    pub id: String,
    pub name: String,
    pub perms: u64,
    pub managed: bool,
    pub position: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Person {
    pub id: String,
    pub name: String,
    pub avatar: Option<String>,
    pub bot: bool,
    pub roles: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Guild {
    pub id: String,
    pub name: String,
    pub owner_id: String,
    pub channels: HashMap<String, Channel>,
    pub roles: HashMap<String, RoleInfo>,
    pub members: HashMap<String, Person>,
    /// Member ids in the order they were first seen.
    pub order: Vec<String>,
    /// User id to the voice channel they are in.
    pub voice: HashMap<String, String>,
}

fn channel_of(c: &TwChannel) -> Channel {
    Channel {
        id: c.id.to_string(),
        name: c.name.clone().unwrap_or_default(),
        kind: u8::from(c.kind),
        position: c.position.unwrap_or(0),
        over: c
            .permission_overwrites
            .iter()
            .flatten()
            .map(|o| Overwrite {
                id: o.id.to_string(),
                member: matches!(
                    o.kind,
                    twilight_model::channel::permission_overwrite::PermissionOverwriteType::Member
                ),
                allow: o.allow.bits(),
                deny: o.deny.bits(),
            })
            .collect(),
    }
}

fn role_of(r: &Role) -> RoleInfo {
    RoleInfo {
        id: r.id.to_string(),
        name: r.name.clone(),
        perms: r.permissions.bits(),
        managed: r.managed,
        position: r.position,
    }
}

fn person_of(m: &Member) -> Person {
    let u = &m.user;
    let id = u.id.to_string();
    Person {
        name: m
            .nick
            .clone()
            .or_else(|| u.global_name.clone())
            .unwrap_or_else(|| u.name.clone()),
        avatar: u
            .avatar
            .as_ref()
            .map(|h| format!("https://cdn.discordapp.com/avatars/{id}/{h}.png")),
        bot: u.bot,
        roles: m.roles.iter().map(|r| r.to_string()).collect(),
        id,
    }
}

impl Guild {
    fn add_member(&mut self, p: Person) {
        if !self.members.contains_key(&p.id) {
            self.order.push(p.id.clone());
        }
        self.members.insert(p.id.clone(), p);
    }

    fn in_channel(&self, channel: &str) -> Vec<&Person> {
        let mut ids = self
            .voice
            .iter()
            .filter(|(_, c)| c.as_str() == channel)
            .map(|(u, _)| u)
            .collect::<Vec<_>>();
        ids.sort();
        ids.into_iter().filter_map(|u| self.members.get(u)).collect()
    }
}

fn member_of(p: &Person) -> BotMember {
    BotMember {
        id: p.id.clone(),
        name: p.name.clone(),
        avatar: p.avatar.clone(),
    }
}

/// The servers the bot is in. Cheap to clone: every copy sees the same data.
#[derive(Clone, Default)]
pub struct Guilds {
    inner: Arc<Mutex<HashMap<String, Guild>>>,
}

impl Guilds {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn has(&self, guild: &str) -> bool {
        self.inner.lock().unwrap().contains_key(guild)
    }

    pub fn name_of(&self, guild: &str) -> String {
        self.with(guild, |g| g.name.clone()).unwrap_or_default()
    }

    fn with<T>(&self, guild: &str, f: impl FnOnce(&Guild) -> T) -> Option<T> {
        self.inner.lock().unwrap().get(guild).map(f)
    }

    pub fn ids(&self) -> Vec<String> {
        self.inner.lock().unwrap().keys().cloned().collect()
    }

    /// Every channel id of the server, whatever its kind.
    pub fn channel_ids(&self, guild: &str) -> HashSet<String> {
        self.with(guild, |g| g.channels.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// The name of a voice channel, None when there is no such voice channel.
    pub fn voice_name(&self, guild: &str, channel: &str) -> Option<String> {
        self.with(guild, |g| {
            g.channels
                .get(channel)
                .filter(|c| c.kind == VOICE)
                .map(|c| c.name.clone())
        })
        .flatten()
    }

    pub fn channel_name(&self, guild: &str, channel: &str) -> Option<String> {
        self.with(guild, |g| g.channels.get(channel).map(|c| c.name.clone()))
            .flatten()
    }

    /// The voice channel (id, name) a person is in.
    pub fn voice_of(&self, guild: &str, user: &str) -> Option<(String, String)> {
        self.with(guild, |g| {
            let id = g.voice.get(user)?;
            Some((
                id.clone(),
                g.channels.get(id).map(|c| c.name.clone()).unwrap_or_default(),
            ))
        })
        .flatten()
    }

    pub fn is_member(&self, guild: &str, user: &str) -> bool {
        self.with(guild, |g| g.owner_id == user || g.members.contains_key(user))
            .unwrap_or(false)
    }

    pub fn servers(&self, bot_user: &str) -> Vec<BotServer> {
        let all = self.inner.lock().unwrap();
        let mut out = all
            .values()
            .map(|g| {
                let me = g.members.get(bot_user).cloned().unwrap_or(Person {
                    id: bot_user.to_string(),
                    name: String::new(),
                    avatar: None,
                    bot: true,
                    roles: vec![],
                });
                let mut chans = g.channels.values().collect::<Vec<_>>();
                chans.sort_by_key(|c| (c.position, c.id.len(), c.id.clone()));
                let named = |c: &&Channel| Named {
                    id: c.id.clone(),
                    name: c.name.clone(),
                };
                let mut roles = g
                    .roles
                    .values()
                    .filter(|r| r.id != g.id && !r.managed)
                    .collect::<Vec<_>>();
                roles.sort_by_key(|r| std::cmp::Reverse(r.position));
                BotServer {
                    id: g.id.clone(),
                    name: g.name.clone(),
                    text: chans.iter().filter(|c| c.kind == TEXT).map(named).collect(),
                    voice: chans
                        .iter()
                        .filter(|c| c.kind == VOICE && can_connect(g, c, &me))
                        .map(named)
                        .collect(),
                    roles: roles
                        .iter()
                        .map(|r| Named {
                            id: r.id.clone(),
                            name: r.name.clone(),
                        })
                        .collect(),
                }
            })
            .collect::<Vec<_>>();
        out.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
        out
    }

    /// The people (not bots) in a voice channel.
    pub fn listeners(&self, guild: &str, channel: &str) -> Vec<BotMember> {
        self.with(guild, |g| {
            g.in_channel(channel)
                .into_iter()
                .filter(|p| !p.bot)
                .map(member_of)
                .collect()
        })
        .unwrap_or_default()
    }

    /// Names that contain `query`, from what the bot has seen: people in voice channels, then (with the members
    /// intent) the first 100 members. Not bots, each once, at most 25.
    pub fn seen_members(&self, guild: &str, query: &str, intent: bool) -> Vec<BotMember> {
        let q = query.trim().to_lowercase();
        self.with(guild, |g| {
            let mut voice = g.voice.iter().collect::<Vec<_>>();
            voice.sort_by(|a, b| (a.1, a.0).cmp(&(b.1, b.0)));
            let mut found = voice
                .into_iter()
                .filter_map(|(u, _)| g.members.get(u))
                .collect::<Vec<_>>();
            if intent {
                found.extend(g.order.iter().filter_map(|id| g.members.get(id)).take(100));
            }
            let mut seen = HashSet::new();
            found
                .into_iter()
                .filter(|p| !p.bot && p.name.to_lowercase().contains(&q) && seen.insert(p.id.clone()))
                .take(25)
                .map(member_of)
                .collect()
        })
        .unwrap_or_default()
    }

    /// Takes one gateway event into the cache. True when it was about servers, channels, roles or people.
    pub fn apply(&self, ev: &Event) -> bool {
        let mut all = self.inner.lock().unwrap();
        match ev {
            Event::GuildCreate(c) => {
                use twilight_model::gateway::payload::incoming::GuildCreate;
                let GuildCreate::Available(g) = &**c else {
                    return false;
                };
                let id = g.id.to_string();
                let mut n = Guild {
                    id: id.clone(),
                    name: g.name.clone(),
                    owner_id: g.owner_id.to_string(),
                    channels: g.channels.iter().map(|c| (c.id.to_string(), channel_of(c))).collect(),
                    roles: g.roles.iter().map(|r| (r.id.to_string(), role_of(r))).collect(),
                    ..Guild::default()
                };
                g.members.iter().for_each(|m| n.add_member(person_of(m)));
                for v in &g.voice_states {
                    if let Some(c) = v.channel_id {
                        n.voice.insert(v.user_id.to_string(), c.to_string());
                    }
                }
                all.insert(id, n);
            }
            Event::GuildUpdate(u) => {
                let Some(g) = all.get_mut(&u.id.to_string()) else {
                    return false;
                };
                g.name = u.name.clone();
                g.owner_id = u.owner_id.to_string();
                g.roles = u.roles.iter().map(|r| (r.id.to_string(), role_of(r))).collect();
            }
            Event::GuildDelete(d) => {
                // an outage keeps the server; leaving or being kicked drops it
                if d.unavailable != Some(true) {
                    all.remove(&d.id.to_string());
                }
            }
            Event::ChannelCreate(c) => return Self::put_channel(&mut all, &c.0),
            Event::ChannelUpdate(c) => return Self::put_channel(&mut all, &c.0),
            Event::ChannelDelete(c) => {
                let Some(g) = c.guild_id.and_then(|g| all.get_mut(&g.to_string())) else {
                    return false;
                };
                g.channels.remove(&c.id.to_string());
            }
            Event::RoleCreate(r) => {
                let Some(g) = all.get_mut(&r.guild_id.to_string()) else {
                    return false;
                };
                g.roles.insert(r.role.id.to_string(), role_of(&r.role));
            }
            Event::RoleUpdate(r) => {
                let Some(g) = all.get_mut(&r.guild_id.to_string()) else {
                    return false;
                };
                g.roles.insert(r.role.id.to_string(), role_of(&r.role));
            }
            Event::RoleDelete(r) => {
                let Some(g) = all.get_mut(&r.guild_id.to_string()) else {
                    return false;
                };
                g.roles.remove(&r.role_id.to_string());
            }
            Event::MemberAdd(m) => {
                let Some(g) = all.get_mut(&m.guild_id.to_string()) else {
                    return false;
                };
                g.add_member(person_of(&m.member));
            }
            Event::MemberUpdate(m) => {
                let Some(g) = all.get_mut(&m.guild_id.to_string()) else {
                    return false;
                };
                let id = m.user.id.to_string();
                let prev = g.members.get(&id).cloned();
                g.add_member(Person {
                    name: m
                        .nick
                        .clone()
                        .or_else(|| m.user.global_name.clone())
                        .unwrap_or_else(|| m.user.name.clone()),
                    avatar: m
                        .user
                        .avatar
                        .as_ref()
                        .map(|h| format!("https://cdn.discordapp.com/avatars/{id}/{h}.png"))
                        .or(prev.and_then(|p| p.avatar)),
                    bot: m.user.bot,
                    roles: m.roles.iter().map(|r| r.to_string()).collect(),
                    id,
                });
            }
            Event::MemberRemove(m) => {
                let Some(g) = all.get_mut(&m.guild_id.to_string()) else {
                    return false;
                };
                let id = m.user.id.to_string();
                g.members.remove(&id);
                g.order.retain(|o| *o != id);
                g.voice.remove(&id);
            }
            Event::VoiceStateUpdate(v) => {
                let v = &v.0;
                let Some(g) = v.guild_id.and_then(|g| all.get_mut(&g.to_string())) else {
                    return false;
                };
                if let Some(m) = &v.member {
                    g.add_member(person_of(m));
                }
                match v.channel_id {
                    Some(c) => g.voice.insert(v.user_id.to_string(), c.to_string()),
                    None => g.voice.remove(&v.user_id.to_string()),
                };
            }
            _ => return false,
        }
        true
    }

    fn put_channel(all: &mut HashMap<String, Guild>, c: &TwChannel) -> bool {
        let Some(g) = c.guild_id.and_then(|g| all.get_mut(&g.to_string())) else {
            return false;
        };
        g.channels.insert(c.id.to_string(), channel_of(c));
        true
    }
}
