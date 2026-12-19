//! Who may connect where, and the small rules the gateway applies: who owns the bot, how fast people may type
//! commands, and what a refused login looks like.

use super::BotError;
use super::guilds::{Channel, Guild, Person};
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::sync::Mutex;

const ADMINISTRATOR: u64 = 1 << 3;
const VIEW_CHANNEL: u64 = 1 << 10;
const CONNECT: u64 = 1 << 20;

/// Discord's rule for whether `me` can open a voice channel: the server-wide roles first, then the channel's
/// overwrites for everyone, for the member's roles and for the member.
pub fn can_connect(g: &Guild, ch: &Channel, me: &Person) -> bool {
    let mut p = g.roles.get(&g.id).map_or(0, |r| r.perms);
    for r in me.roles.iter().filter_map(|r| g.roles.get(r)) {
        p |= r.perms;
    }
    if p & ADMINISTRATOR != 0 {
        return true;
    }
    let apply = |p: u64, deny: u64, allow: u64| p & !deny | allow;
    if let Some(o) = ch.over.iter().find(|o| !o.member && o.id == g.id) {
        p = apply(p, o.deny, o.allow);
    }
    let (mut deny, mut allow) = (0, 0);
    for o in ch.over.iter().filter(|o| !o.member && me.roles.contains(&o.id)) {
        deny |= o.deny;
        allow |= o.allow;
    }
    p = apply(p, deny, allow);
    if let Some(o) = ch.over.iter().find(|o| o.member && o.id == me.id) {
        p = apply(p, o.deny, o.allow);
    }
    p & VIEW_CHANNEL != 0 && p & CONNECT != 0
}

/// Whether the bot may stay in a server: one of the owners is a member there. `None` when it can't tell yet (owner
/// unknown, or Discord didn't answer), so a hiccup never makes it leave the owner's own server.
pub fn owner_in(owners: &HashSet<String>, is_member: impl Fn(&str) -> Option<bool>) -> Option<bool> {
    if owners.is_empty() {
        return None;
    }
    let mut unsure = false;
    for id in owners {
        match is_member(id) {
            Some(true) => return Some(true),
            None => unsure = true,
            Some(false) => {}
        }
    }
    if unsure { None } else { Some(false) }
}

/// At most `max` commands per person in any `per_ms`, so nobody can flood the bot.
pub struct RateLimit {
    max: usize,
    per_ms: i64,
    seen: HashMap<String, VecDeque<i64>>,
}

impl RateLimit {
    pub fn new(max: usize, per_ms: i64) -> Self {
        RateLimit {
            max,
            per_ms,
            seen: HashMap::new(),
        }
    }

    pub fn allow(&mut self, user: &str, now_ms: i64) -> bool {
        let per = self.per_ms;
        self.seen.retain(|_, q| {
            while q.front().is_some_and(|t| now_ms - t >= per) {
                q.pop_front();
            }
            !q.is_empty()
        });
        let q = self.seen.entry(user.to_string()).or_default();
        if q.len() >= self.max {
            return false;
        }
        q.push_back(now_ms);
        true
    }
}

/// A value fetched until it is found once: while the fetch fails, it is tried again at most every `every_ms`.
pub struct FoundOnce<T> {
    every_ms: i64,
    state: Mutex<(Option<T>, Option<i64>)>,
}

impl<T: Clone> FoundOnce<T> {
    pub fn new(every_ms: i64) -> Self {
        FoundOnce {
            every_ms,
            state: Mutex::new((None, None)),
        }
    }

    /// What was found, without asking.
    pub fn cached(&self) -> Option<T> {
        self.state.lock().unwrap().0.clone()
    }

    pub async fn get<F: Future<Output = Result<T, BotError>>>(
        &self,
        now_ms: i64,
        fetch: impl FnOnce() -> F,
    ) -> Option<T> {
        {
            let mut s = self.state.lock().unwrap();
            if let Some(v) = &s.0 {
                return Some(v.clone());
            }
            if s.1.is_some_and(|t| now_ms - t < self.every_ms) {
                return None;
            }
            s.1 = Some(now_ms);
        }
        match fetch().await {
            Ok(v) => {
                self.state.lock().unwrap().0 = Some(v.clone());
                Some(v)
            }
            Err(e) => {
                eprintln!("discord bot: owner unknown: {e}");
                None
            }
        }
    }
}

/// Discord closed the login with 4014: the bot asked for the members intent without having it turned on.
pub fn refused_intent(e: &BotError) -> bool {
    match e {
        BotError::RefusedIntent => true,
        BotError::Other(m) | BotError::Voice(m) => m.contains("4014") || m.to_lowercase().contains("disallowed intent"),
        _ => false,
    }
}
