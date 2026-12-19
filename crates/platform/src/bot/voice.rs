//! The bot's voice link: songbird on its own call, fed the gateway's voice events by hand.

use std::num::NonZeroU64;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use songbird::Call;
use songbird::input::{Input, RawAdapter};
use tokio::sync::Mutex as AsyncMutex;
use twilight_gateway::{Event, MessageSender};
use twilight_model::gateway::payload::outgoing::UpdateVoiceState;
use twilight_model::id::Id;
use twilight_model::id::marker::{ChannelMarker, GuildMarker};

use super::{BotAudio, BotError, PcmSource};

const JOIN_TIMEOUT: Duration = Duration::from_secs(15);

struct Live {
    call: Arc<AsyncMutex<Call>>,
    shard: MessageSender,
    guild: Id<GuildMarker>,
    bot_user: NonZeroU64,
    ended: Arc<std::sync::atomic::AtomicBool>,
}

pub struct Voice {
    audio: Arc<dyn BotAudio>,
    live: Mutex<Option<Live>>,
}

fn id<M>(s: &str) -> Result<Id<M>, BotError> {
    s.parse::<u64>()
        .ok()
        .and_then(Id::new_checked)
        .ok_or_else(|| BotError::Voice(format!("bad id {s}")))
}

fn voice_err(e: impl std::fmt::Display) -> BotError {
    BotError::Voice(e.to_string())
}

impl Voice {
    pub fn new(audio: Arc<dyn BotAudio>) -> Voice {
        Voice {
            audio,
            live: Mutex::new(None),
        }
    }

    /// Joins a voice channel and starts sending the player's sound. Voice events must reach `event` meanwhile.
    pub async fn join(
        &self,
        shard: &MessageSender,
        guild: &str,
        channel: &str,
        bot_user: &str,
    ) -> Result<(), BotError> {
        let guild_id: Id<GuildMarker> = id(guild)?;
        let channel_id: Id<ChannelMarker> = id(channel)?;
        let user = id::<()>(bot_user)?.into_nonzero();
        // a join over a live call starts clean
        self.leave().await;
        let call = Arc::new(AsyncMutex::new(Call::standalone(guild_id.into_nonzero(), user)));
        let pcm = PcmSource::new(self.audio.clone());
        let ended = pcm.end_flag();
        *self.live.lock().unwrap() = Some(Live {
            call: call.clone(),
            shard: shard.clone(),
            guild: guild_id,
            bot_user: user,
            ended,
        });
        // the call must be unlocked while we wait: the voice events take it to deliver the session
        let join = call
            .lock()
            .await
            .join(channel_id.into_nonzero())
            .await
            .map_err(voice_err)?;
        let ask = UpdateVoiceState::new(guild_id, Some(channel_id), true, false);
        let asked = shard.command(&ask).map_err(voice_err);
        let joined = match asked {
            Ok(()) => match tokio::time::timeout(JOIN_TIMEOUT, join).await {
                Ok(r) => r.map(|_| ()).map_err(voice_err),
                Err(_) => Err(BotError::Voice("joining the voice channel timed out".into())),
            },
            Err(e) => Err(e),
        };
        if let Err(e) = joined {
            self.leave().await;
            return Err(e);
        }
        call.lock()
            .await
            .play_only_input(Input::from(RawAdapter::new(pcm, 48_000, 2)));
        Ok(())
    }

    /// Out of the voice channel. Harmless when not in one.
    pub async fn leave(&self) {
        let Some(live) = self.live.lock().unwrap().take() else {
            return;
        };
        live.ended.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = live
            .shard
            .command(&UpdateVoiceState::new(live.guild, None, true, false));
        let _ = live.call.lock().await.leave().await;
    }

    /// Feed it every gateway event: it takes the bot's own `VOICE_STATE_UPDATE` and `VOICE_SERVER_UPDATE`.
    pub async fn event(&self, ev: &Event) {
        let (call, guild, user) = match &*self.live.lock().unwrap() {
            Some(l) => (l.call.clone(), l.guild, l.bot_user),
            None => return,
        };
        match ev {
            Event::VoiceStateUpdate(v) if v.0.user_id.into_nonzero() == user && v.0.guild_id == Some(guild) => {
                call.lock()
                    .await
                    .update_state(v.0.session_id.clone(), v.0.channel_id.map(|c| c.into_nonzero()));
            }
            Event::VoiceServerUpdate(v) if v.guild_id == guild => {
                if let Some(endpoint) = &v.endpoint {
                    call.lock().await.update_server(endpoint.clone(), v.token.clone());
                }
            }
            _ => {}
        }
    }
}
