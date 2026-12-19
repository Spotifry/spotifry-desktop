use thiserror::Error;

#[derive(Debug, Clone, PartialEq)]
pub enum BotStatus {
    Off,
    Starting,
    Online {
        name: String,
    },
    InVoice {
        name: String,
        channel: String,
        listeners: u32,
    },
    Reconnecting,
    Failed(String),
}

impl BotStatus {
    pub fn text(&self) -> String {
        match self {
            BotStatus::Off => "Off".into(),
            BotStatus::Starting => "Starting…".into(),
            BotStatus::Online { name } => format!("Online as {name}"),
            BotStatus::InVoice {
                name,
                channel,
                listeners,
            } => format!("Online as {name} · in {channel} · {listeners} listening"),
            BotStatus::Reconnecting => "Reconnecting…".into(),
            BotStatus::Failed(t) => t.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Error)]
pub enum BotError {
    #[error("invalid token")]
    InvalidToken,
    #[error("no network")]
    Network,
    #[error("voice: {0}")]
    Voice(String),
    #[error("disallowed intent")]
    RefusedIntent,
    #[error("{0}")]
    Other(String),
}

pub fn failure_text(e: &BotError) -> String {
    match e {
        BotError::InvalidToken => "The token is wrong, paste it again.".into(),
        BotError::Network => "No internet.".into(),
        BotError::Voice(_) => "Discord refused the voice connection.".into(),
        BotError::RefusedIntent | BotError::Other(_) => format!("The bot couldn't start: {e}"),
    }
}
