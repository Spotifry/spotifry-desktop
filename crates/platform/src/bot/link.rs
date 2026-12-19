//! The real connection: the shard and gateway, the rest calls and the voice link of one logged-in bot.

use super::gateway::{self, Gateway};
use super::life::{BotConnection, BotCore, Connector};
use super::rest::Rest;
use super::{BotAudio, BotError, BotMember, BotPlace, BotServer, ChatOut, Guilds, Voice};
use crate::BoxFut;
use std::sync::Arc;
use tokio::sync::watch;
use twilight_gateway::Event;

const API: &str = "https://discord.com/api/v10";

struct Parts {
    gw: Arc<Gateway>,
    conn: gateway::Connection,
    rest: Rest,
    voice: Voice,
    guilds: Guilds,
}

struct Link(Arc<Parts>);

impl BotConnection for Link {
    fn name(&self) -> String {
        self.0.conn.name.clone()
    }

    fn members_intent(&self) -> bool {
        self.0.conn.members_intent
    }

    fn servers(&self) -> watch::Receiver<Vec<BotServer>> {
        self.0.gw.servers()
    }

    fn members(&self, server: &str, query: &str) -> BoxFut<Vec<BotMember>> {
        let (gw, server, query) = (self.0.gw.clone(), server.to_string(), query.to_string());
        Box::pin(async move { gw.members(&server, &query).await })
    }

    fn listeners(&self) -> Vec<BotMember> {
        self.0.gw.listeners()
    }

    fn join(&self, server: &str, channel: &str) -> BoxFut<Result<BotPlace, String>> {
        let (server, channel) = (server.to_string(), channel.to_string());
        let p = self.0.clone();
        let me = p.gw.bot_id();
        Box::pin(async move {
            p.voice
                .join(&p.conn.sender, &server, &channel, &me)
                .await
                .map_err(|e| match e {
                    BotError::Voice(m) => m,
                    e => e.to_string(),
                })?;
            Ok(BotPlace {
                server_name: p.guilds.name_of(&server),
                channel_name: p.guilds.voice_name(&server, &channel).unwrap_or_default(),
                server_id: server,
                channel_id: channel,
            })
        })
    }

    fn leave_voice(&self) -> BoxFut<()> {
        let p = self.0.clone();
        Box::pin(async move { p.voice.leave().await })
    }

    fn chat(&self) -> Option<Arc<dyn ChatOut>> {
        Some(Arc::new(self.0.rest.clone()))
    }

    fn voice_event(&self, ev: Event) -> BoxFut<()> {
        let p = self.0.clone();
        Box::pin(async move { p.voice.event(&ev).await })
    }

    fn close(&self) -> BoxFut<()> {
        let p = self.0.clone();
        Box::pin(async move {
            p.voice.leave().await;
            p.conn.close();
        })
    }
}

/// Logs in through Discord's gateway.
pub fn connector(audio: Arc<dyn BotAudio>) -> Connector {
    Arc::new(move |token: String, core: Arc<BotCore>| {
        let audio = audio.clone();
        Box::pin(async move {
            let rest = Rest::new(reqwest::Client::new(), &token, API);
            let guilds = core.guilds();
            let gw = Gateway::new(
                rest.clone(),
                core.commands(),
                core.keeper(),
                core.host(),
                guilds.clone(),
                core.owners(),
            );
            let conn = gateway::connect(&gw, &token).await?;
            let link: Arc<dyn BotConnection> = Arc::new(Link(Arc::new(Parts {
                gw,
                conn,
                rest,
                voice: Voice::new(audio),
                guilds,
            })));
            Ok(link)
        })
    })
}
