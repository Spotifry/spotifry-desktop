//! What each Discord command does to the player, without Discord: the bot turns slash commands into these calls and
//! the replies into messages. Only people in the bot's voice channel can change the music, and only DJs can change
//! what plays; `check` says why not, before anything runs.

use super::{BotPlace, Card, RulesStore, added_card, playlist_card, queue_card};
use crate::{BoxFut, MediaCommand, NowPlaying};
use model::{Song, SongId};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;

/// The player the bot drives; the app implements it over the audio player.
pub trait BotPlayer: Send + Sync {
    fn now(&self) -> NowPlaying;
    fn changes(&self) -> watch::Receiver<NowPlaying>;
    fn send(&self, c: MediaCommand);
    fn play_list(&self, songs: Vec<Song>, start: usize, from: &str);
}

/// Songs and playlists the bot can play; the app implements it over the sources and the store.
pub trait BotLibrary: Send + Sync {
    fn search(&self, q: String) -> BoxFut<Vec<Song>>;
    /// "Saved songs" first, then each playlist's name.
    fn playlists(&self) -> BoxFut<Vec<String>>;
    fn playlist_songs(&self, name: String) -> BoxFut<Option<Vec<Song>>>;
}

/// The player's sound for the bot; the app implements it over the audio crate's `DiscordFeed`.
pub trait BotAudio: Send + Sync {
    /// True: the sound goes to the bot, not the speakers. False: back to the speakers.
    fn route(&self, on: bool);
    /// 20 ms of 48 kHz stereo; None when nothing is ready.
    fn next_frame(&self) -> Option<[i16; 1920]>;
}

/// Who sent a command: their server, the voice channel they are in, who they are (empty when Discord gave no
/// member), their roles, and the channel they typed in (`parent_channel_id`: the channel a thread belongs to).
#[derive(Debug, Clone, Default)]
pub struct Caller {
    pub server_id: String,
    pub voice_channel_id: Option<String>,
    pub voice_channel_name: Option<String>,
    pub user_id: String,
    pub role_ids: HashSet<String>,
    pub channel_id: String,
    pub channel_name: String,
    pub user_name: String,
    pub parent_channel_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Play,
    Playlist,
    Skip,
    Pause,
    Resume,
    Queue,
    Now,
    Leave,
}

impl Act {
    /// The words of a non-DJ's refusal; None: everyone may.
    fn words(self) -> Option<&'static str> {
        match self {
            Act::Playlist => Some("play a playlist"),
            Act::Skip => Some("skip"),
            Act::Pause => Some("pause"),
            Act::Resume => Some("resume"),
            Act::Leave => Some("make me leave"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// `private`: only the person who typed the command sees it.
    Text {
        text: String,
        private: bool,
    },
    Card {
        card: Card,
        private: bool,
    },
    /// The pressed message becomes this card (a queue page).
    EditCard(Card),
    /// A new player card goes where the command was typed.
    ShowPlayer,
    /// A button did its job: the player card shows it.
    Done,
    /// The bot has to go to this channel first, then answer `then`.
    Join {
        server_id: String,
        channel_id: String,
        then: Box<Reply>,
    },
}

fn text(t: impl Into<String>) -> Reply {
    Reply::Text {
        text: t.into(),
        private: false,
    }
}

fn private(t: impl Into<String>) -> Reply {
    Reply::Text {
        text: t.into(),
        private: true,
    }
}

type Channels = Arc<dyn Fn(&str) -> HashSet<String> + Send + Sync>;
type VoiceName = Arc<dyn Fn(&str, &str) -> Option<String> + Send + Sync>;
type Set = Arc<dyn Fn() -> HashSet<String> + Send + Sync>;

pub struct Commands {
    player: Arc<dyn BotPlayer>,
    library: Arc<dyn BotLibrary>,
    rules: Arc<RulesStore>,
    owners: Set,
    channels: Channels,
    voice_name: VoiceName,
    place: Arc<dyn Fn() -> Option<BotPlace> + Send + Sync>,
    is_live: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    added: Mutex<HashMap<SongId, String>>,
}

impl Commands {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        player: Arc<dyn BotPlayer>,
        library: Arc<dyn BotLibrary>,
        rules: Arc<RulesStore>,
        owners: Set,
        channels: Channels,
        voice_name: VoiceName,
        place: Arc<dyn Fn() -> Option<BotPlace> + Send + Sync>,
        is_live: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    ) -> Self {
        Commands {
            player,
            library,
            rules,
            owners,
            channels,
            voice_name,
            place,
            is_live,
            added: Mutex::new(HashMap::new()),
        }
    }

    /// Who added this song with /play, by their server name.
    pub fn added_by(&self, song: &SongId) -> Option<String> {
        self.added.lock().unwrap().get(song).cloned()
    }

    /// Why `c` may not do `act`, as a private reply, or None when they may: where, then who, then the voice channel.
    pub fn check(&self, c: &Caller, act: Act, where_: bool) -> Option<Reply> {
        let owners = (self.owners)();
        let owner = !c.user_id.is_empty() && owners.contains(&c.user_id);
        let r = self.rules.get(&c.server_id);
        let bring = matches!(act, Act::Play | Act::Playlist);
        if !owner && where_ {
            let existing = (self.channels)(&c.server_id);
            // a thread answers where its channel does
            let here = if c.parent_channel_id.is_empty() {
                &c.channel_id
            } else {
                &c.parent_channel_id
            };
            if !r.answers_in(here, &existing) {
                let first = r.only_channels.iter().flatten().find(|n| existing.contains(&n.id))?;
                return Some(private(format!("I only answer in #{}.", first.name)));
            }
            // the voice list limits where /play brings the bot; next to it, anyone may add songs
            if bring && (self.place)().is_none() {
                let listed = r
                    .only_channels
                    .iter()
                    .flatten()
                    .filter(|n| existing.contains(&n.id) && (self.voice_name)(&c.server_id, &n.id).is_some())
                    .collect::<Vec<_>>();
                if let Some(v) = &c.voice_channel_id
                    && !listed.is_empty()
                    && listed.iter().all(|n| &n.id != v)
                {
                    let name = c.voice_channel_name.as_deref().unwrap_or_default();
                    return Some(private(format!("I can't play in {name}.")));
                }
            }
        }
        if let Some(w) = act.words()
            && !r.is_dj(&c.user_id, &c.role_ids, &owners)
        {
            return Some(private(format!("You don't have permission to {w}.")));
        }
        self.refusal(c, bring)
    }

    fn refusal(&self, c: &Caller, can_bring: bool) -> Option<Reply> {
        let Some(v) = &c.voice_channel_id else {
            return Some(private("Join a voice channel first."));
        };
        let Some(p) = (self.place)() else {
            return if can_bring {
                None
            } else {
                Some(private("I'm not in a voice channel. Use /play or /playlist."))
            };
        };
        if p.server_id != c.server_id {
            return Some(private(format!("Playing in {} right now.", p.server_name)));
        }
        if &p.channel_id != v {
            return Some(private(format!("Join {} first.", p.channel_name)));
        }
        None
    }

    /// A non-private answer while the bot isn't in voice and the caller is: the bot comes first.
    fn with_access(&self, c: &Caller, reply: Reply) -> Reply {
        let nothing_done = matches!(reply, Reply::Text { private: true, .. });
        match &c.voice_channel_id {
            Some(v) if !nothing_done && (self.place)().is_none() => Reply::Join {
                server_id: c.server_id.clone(),
                channel_id: v.clone(),
                then: Box::new(reply),
            },
            _ => reply,
        }
    }

    pub async fn play(&self, c: &Caller, query: &str) -> Reply {
        if let Some(r) = self.check(c, Act::Play, true) {
            return r;
        }
        let Some(song) = self.library.search(query.to_string()).await.into_iter().next() else {
            return private(format!("Nothing found for \"{query}\"."));
        };
        if !c.user_name.is_empty() {
            self.added.lock().unwrap().insert(song.id.clone(), c.user_name.clone());
        }
        let now = self.player.now();
        let card = if now.playing || now.wants_play {
            let nth = self.add_to_queue(song.clone()).await;
            added_card(&song, Some(nth), &c.user_name)
        } else {
            if now.queue_len == 0 {
                self.player.play_list(vec![song.clone()], 0, "Discord");
            } else {
                self.player.send(MediaCommand::PlayNext(vec![song.clone()]));
                self.player.send(MediaCommand::Next);
            }
            added_card(&song, None, &c.user_name)
        };
        self.with_access(c, Reply::Card { card, private: false })
    }

    /// Adds the song and says its 1-based place in up next once the player shows it (2 s at most).
    async fn add_to_queue(&self, song: Song) -> usize {
        let mut rx = self.player.changes();
        let before = rx.borrow_and_update().up_next.len();
        self.player.send(MediaCommand::AddToQueue(vec![song.clone()]));
        let find = |n: &NowPlaying| {
            (n.up_next.len() > before)
                .then(|| n.up_next.iter().rposition(|s| s.id == song.id).map(|i| i + 1))
                .flatten()
        };
        let wait = async {
            loop {
                if let Some(k) = find(&rx.borrow_and_update()) {
                    return Some(k);
                }
                if rx.changed().await.is_err() {
                    return None;
                }
            }
        };
        match tokio::time::timeout(Duration::from_secs(2), wait).await {
            Ok(Some(k)) => k,
            _ => self.player.now().up_next.len() + 1,
        }
    }

    pub async fn playlist(&self, c: &Caller, name: &str) -> Reply {
        if let Some(r) = self.check(c, Act::Playlist, true) {
            return r;
        }
        let wanted = name.trim();
        let title = self
            .library
            .playlists()
            .await
            .into_iter()
            .find(|t| t.to_lowercase() == wanted.to_lowercase());
        let Some(title) = title else {
            return private(format!("No playlist called \"{name}\"."));
        };
        let songs = self.library.playlist_songs(title.clone()).await.unwrap_or_default();
        if songs.is_empty() {
            return self.with_access(c, text(format!("{title} is empty.")));
        }
        self.player.play_list(songs.clone(), 0, &title);
        self.with_access(
            c,
            Reply::Card {
                card: playlist_card(&title, &songs),
                private: false,
            },
        )
    }

    fn run(&self, c: &Caller, act: Act, run: impl FnOnce() -> &'static str) -> Reply {
        self.check(c, act, true).unwrap_or_else(|| text(run()))
    }

    pub fn skip(&self, c: &Caller) -> Reply {
        self.run(c, Act::Skip, || {
            self.player.send(MediaCommand::Next);
            "Skipped."
        })
    }

    pub fn pause(&self, c: &Caller) -> Reply {
        self.run(c, Act::Pause, || {
            self.player.send(MediaCommand::Pause);
            "Paused."
        })
    }

    pub fn resume(&self, c: &Caller) -> Reply {
        self.run(c, Act::Resume, || {
            self.resume_player();
            "Playing."
        })
    }

    pub fn leave(&self, c: &Caller) -> Reply {
        self.run(c, Act::Leave, || "Bye.")
    }

    fn resume_player(&self) {
        if !self.player.now().wants_play {
            self.player.send(MediaCommand::Resume);
        }
    }

    pub fn queue(&self, c: &Caller, page: i64) -> Reply {
        self.check(c, Act::Queue, true).unwrap_or_else(|| self.queue_now(page))
    }

    fn queue_now(&self, page: i64) -> Reply {
        let n = self.player.now();
        if n.song.is_none() {
            return text("Nothing in the queue.");
        }
        Reply::Card {
            card: queue_card(&n, page),
            private: false,
        }
    }

    /// A new player card, at the bottom of the chat.
    pub fn now_playing(&self, c: &Caller) -> Reply {
        self.check(c, Act::Now, true).unwrap_or_else(|| {
            if self.player.now().song.is_none() {
                text("Nothing playing.")
            } else {
                Reply::ShowPlayer
            }
        })
    }

    /// A button under one of the bot's cards. Pause, Play, Skip and Leave need a DJ, as the commands do.
    pub fn button(&self, c: &Caller, id: &str, message_id: &str) -> Reply {
        // queue pages are anyone's, on any queue card
        if let Some(p) = id.strip_prefix("mb:page:").and_then(|p| p.parse::<i64>().ok()) {
            return Reply::EditCard(queue_card(&self.player.now(), p));
        }
        if !(self.is_live)(message_id) {
            return private("This player has stopped.");
        }
        if id == "mb:queue" {
            return Reply::Card {
                card: queue_card(&self.player.now(), 1),
                private: true,
            };
        }
        let act = match id {
            "mb:pause" => Act::Pause,
            "mb:play" => Act::Resume,
            "mb:skip" => Act::Skip,
            "mb:leave" => Act::Leave,
            _ => return private("I don't know that one."),
        };
        // the card sits where the bot put it, so "Only these" doesn't stop its buttons
        if let Some(r) = self.check(c, act, false) {
            return r;
        }
        match act {
            Act::Pause => self.player.send(MediaCommand::Pause),
            Act::Resume => self.resume_player(),
            Act::Skip => self.player.send(MediaCommand::Next),
            _ => {}
        }
        Reply::Done
    }

    /// The playlist names for /playlist's suggestions, at most 25 (Discord's limit).
    pub async fn playlist_names(&self, prefix: &str) -> Vec<String> {
        let p = prefix.trim().to_lowercase();
        let all = self.library.playlists().await;
        all.into_iter()
            .filter(|n| n.to_lowercase().contains(&p))
            .take(25)
            .collect()
    }
}
