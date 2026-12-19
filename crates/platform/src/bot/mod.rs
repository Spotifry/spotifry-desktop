//! Music bot: status, token and rules files, and the shared plain types.

pub mod cards;
pub mod commands;
pub mod components;
pub mod gateway;
pub mod guilds;
pub mod keeper;
pub mod life;
mod link;
pub mod pcm;
pub mod perms;
pub mod rest;
pub mod rules;
pub mod status;
pub mod token;
pub mod voice;

pub use cards::{
    Card, CardButton, added_card, clock, moved_card, ordinal, player_card, playlist_card, queue_card, stopped_card,
    time_bar,
};
pub use commands::{Act, BotAudio, BotLibrary, BotPlayer, Caller, Commands, Reply};
pub use components::message_json;
pub use gateway::{Connection, Gateway, VoiceHost, connect, parse_event};
pub use guilds::Guilds;
pub use keeper::{CardKeeper, ChatOut};
pub use life::{BotConnection, BotCore, Connector, DiscordBot};
pub use pcm::PcmSource;
pub use perms::{FoundOnce, RateLimit, can_connect, owner_in, refused_intent};
pub use rules::{Named, RulesStore, ServerRules};
pub use status::{BotError, BotStatus, failure_text};
pub use token::{TokenStore, bot_id_of, clean_token, invite_link};
pub use voice::Voice;

#[derive(Debug, Clone, PartialEq)]
pub struct BotServer {
    pub id: String,
    pub name: String,
    pub text: Vec<Named>,
    pub voice: Vec<Named>,
    pub roles: Vec<Named>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BotMember {
    pub id: String,
    pub name: String,
    pub avatar: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BotPlace {
    pub server_id: String,
    pub server_name: String,
    pub channel_id: String,
    pub channel_name: String,
}
