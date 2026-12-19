//! The Discord calls the music bot makes over plain HTTPS.

use super::{BotError, BotMember, Card, ChatOut, message_json};
use crate::{BoxFut, links::REPO_PAGE};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub struct User {
    pub id: String,
    pub name: String,
}

#[derive(Clone)]
pub struct Rest {
    http: reqwest::Client,
    auth: String,
    agent: String,
    base: String,
}

type Res<T> = Result<T, BotError>;

fn id_of(v: &Value) -> String {
    v["id"].as_str().unwrap_or_default().to_string()
}

fn code(v: &Value) -> i64 {
    v["code"].as_i64().unwrap_or(0)
}

/// The slash commands, as Discord wants them.
pub fn commands_json() -> Value {
    let opt = |name: &str, desc: &str, auto: bool| json!([{"type": 3, "name": name, "description": desc, "required": true, "autocomplete": auto}]);
    let cmd = |name: &str, desc: &str, options: Value| {
        let mut c = json!({"type": 1, "name": name, "description": desc});
        if !options.is_null() {
            c["options"] = options;
        }
        c
    };
    json!([
        cmd(
            "play",
            "Play a song, or add it to the queue",
            opt("song", "Song name", false)
        ),
        cmd(
            "playlist",
            "Play one of the host's playlists",
            opt("name", "Playlist", true)
        ),
        cmd("skip", "Next song", Value::Null),
        cmd("pause", "Pause", Value::Null),
        cmd("resume", "Play again", Value::Null),
        cmd("queue", "What's playing and what's next", Value::Null),
        cmd("nowplaying", "The song playing now", Value::Null),
        cmd("leave", "Leave the voice channel", Value::Null),
    ])
}

fn member_of(v: &Value) -> BotMember {
    let u = &v["user"];
    let pick = |x: &Value| x.as_str().map(str::to_string);
    let id = id_of(u);
    BotMember {
        name: pick(&v["nick"])
            .or_else(|| pick(&u["global_name"]))
            .or_else(|| pick(&u["username"]))
            .unwrap_or_default(),
        avatar: pick(&u["avatar"]).map(|h| format!("https://cdn.discordapp.com/avatars/{id}/{h}.png")),
        id,
    }
}

fn members_of(v: &Value) -> Vec<BotMember> {
    v.as_array()
        .map(|a| a.iter().map(member_of).collect())
        .unwrap_or_default()
}

impl Rest {
    pub fn new(http: reqwest::Client, token: &str, base: &str) -> Self {
        Rest {
            http,
            auth: format!("Bot {token}"),
            agent: format!("DiscordBot ({REPO_PAGE}, {})", env!("CARGO_PKG_VERSION")),
            base: base.trim_end_matches('/').to_string(),
        }
    }

    /// One call; waits and retries (up to 3 times) when Discord says slow down. Non-JSON replies come back as null.
    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> Res<(StatusCode, Value)> {
        let mut attempt = 0;
        loop {
            let mut req = self
                .http
                .request(method.clone(), format!("{}{path}", self.base))
                .header("Authorization", &self.auth)
                .header("User-Agent", &self.agent);
            if let Some(b) = &body {
                req = req.json(b);
            }
            let resp = req.send().await.map_err(|_| BotError::Network)?;
            let status = resp.status();
            let bytes = resp.bytes().await.map_err(|_| BotError::Network)?;
            let json: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            if status == StatusCode::TOO_MANY_REQUESTS && attempt < 3 {
                attempt += 1;
                let secs = json["retry_after"].as_f64().unwrap_or(1.0).clamp(0.0, 10.0);
                tokio::time::sleep(Duration::from_secs_f64(secs)).await;
                continue;
            }
            return Ok((status, json));
        }
    }

    async fn ok(&self, method: Method, path: &str, body: Option<Value>) -> Res<Value> {
        let (status, json) = self.call(method, path, body).await?;
        fail_unless_ok(status).map(|_| json)
    }

    pub async fn me(&self) -> Res<User> {
        let v = self.ok(Method::GET, "/users/@me", None).await?;
        Ok(User {
            id: id_of(&v),
            name: v["username"].as_str().unwrap_or_default().to_string(),
        })
    }

    /// The team's members, or the single owner when the bot isn't on a team.
    pub async fn owners(&self) -> Res<HashSet<String>> {
        let v = self.ok(Method::GET, "/oauth2/applications/@me", None).await?;
        Ok(match v["team"]["members"].as_array() {
            Some(m) => m.iter().map(|m| id_of(&m["user"])).collect(),
            None => HashSet::from([id_of(&v["owner"])]),
        })
    }

    pub async fn register_commands(&self, app_id: &str, guild_id: &str) -> Res<()> {
        let path = format!("/applications/{app_id}/guilds/{guild_id}/commands");
        self.ok(Method::PUT, &path, Some(commands_json())).await.map(drop)
    }

    /// `Some(false)` when they left or never joined; `None` when Discord couldn't say.
    pub async fn member(&self, guild: &str, user: &str) -> Res<Option<bool>> {
        let (status, json) = self
            .call(Method::GET, &format!("/guilds/{guild}/members/{user}"), None)
            .await?;
        Ok(match status {
            s if s.is_success() => Some(true),
            StatusCode::NOT_FOUND if matches!(code(&json), 10007 | 10013) => Some(false),
            _ => None,
        })
    }

    pub async fn search_members(&self, guild: &str, q: &str, limit: u32) -> Res<Vec<BotMember>> {
        let limit = limit.to_string();
        let query = reqwest::Url::parse_with_params("http://x/", [("query", q), ("limit", limit.as_str())])
            .map(|u| u.query().unwrap_or_default().to_string())
            .unwrap_or_default();
        let v = self
            .ok(Method::GET, &format!("/guilds/{guild}/members/search?{query}"), None)
            .await?;
        Ok(members_of(&v))
    }

    pub async fn list_members(&self, guild: &str, limit: u32) -> Res<Vec<BotMember>> {
        let v = self
            .ok(Method::GET, &format!("/guilds/{guild}/members?limit={limit}"), None)
            .await?;
        Ok(members_of(&v))
    }

    pub async fn leave_guild(&self, guild: &str) -> Res<()> {
        self.ok(Method::DELETE, &format!("/users/@me/guilds/{guild}"), None)
            .await
            .map(drop)
    }

    pub async fn post(&self, channel: &str, card: &Card) -> Res<String> {
        let path = format!("/channels/{channel}/messages");
        let v = self.ok(Method::POST, &path, Some(message_json(card))).await?;
        Ok(id_of(&v))
    }

    /// `Ok(false)` when the message is gone.
    pub async fn edit(&self, channel: &str, message: &str, card: &Card) -> Res<bool> {
        let path = format!("/channels/{channel}/messages/{message}");
        let (status, json) = self.call(Method::PATCH, &path, Some(message_json(card))).await?;
        if status == StatusCode::NOT_FOUND && matches!(code(&json), 10008 | 10003) {
            return Ok(false);
        }
        fail_unless_ok(status).map(|_| true)
    }

    /// `body` is the whole callback ({"type", "data"}); the message in `data` never pings anyone.
    pub async fn interaction_reply(&self, id: &str, token: &str, mut body: Value) -> Res<()> {
        if let Some(d) = body.get_mut("data").and_then(Value::as_object_mut) {
            d.entry("allowed_mentions").or_insert(json!({"parse": []}));
        }
        let path = format!("/interactions/{id}/{token}/callback");
        self.ok(Method::POST, &path, Some(body)).await.map(drop)
    }

    pub async fn followup(&self, app: &str, token: &str, mut body: Value) -> Res<()> {
        if let Some(o) = body.as_object_mut() {
            o.entry("allowed_mentions").or_insert(json!({"parse": []}));
        }
        self.ok(Method::POST, &format!("/webhooks/{app}/{token}"), Some(body))
            .await
            .map(drop)
    }

    pub async fn delete_original(&self, app: &str, token: &str) -> Res<()> {
        let path = format!("/webhooks/{app}/{token}/messages/@original");
        self.ok(Method::DELETE, &path, None).await.map(drop)
    }
}

fn fail_unless_ok(status: StatusCode) -> Res<()> {
    match status {
        s if s.is_success() => Ok(()),
        StatusCode::UNAUTHORIZED => Err(BotError::InvalidToken),
        s => Err(BotError::Other(format!("Discord answered {s}"))),
    }
}

impl ChatOut for Rest {
    fn post(&self, channel: &str, card: &Card) -> BoxFut<Res<String>> {
        let (this, channel, card) = (self.clone(), channel.to_string(), card.clone());
        Box::pin(async move { Rest::post(&this, &channel, &card).await })
    }

    fn edit(&self, channel: &str, message: &str, card: &Card) -> BoxFut<Res<bool>> {
        let (this, channel, message, card) = (self.clone(), channel.to_string(), message.to_string(), card.clone());
        Box::pin(async move { Rest::edit(&this, &channel, &message, &card).await })
    }
}
