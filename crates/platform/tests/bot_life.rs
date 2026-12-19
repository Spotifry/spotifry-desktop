use model::{Song, SongId};
use platform::bot::*;
use platform::{BoxFut, MediaCommand, NowPlaying};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Notify, watch};

const TOKEN: &str = "MTU3NjI3NzIzNjk3MTk5OTM0Mw.x.y";

fn song(i: usize) -> Song {
    Song {
        id: SongId(format!("s{i}")),
        title: format!("Song {i}"),
        artist: format!("Artist {i}"),
        duration_sec: 200,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

fn playing(i: usize) -> NowPlaying {
    NowPlaying {
        song: Some(song(i)),
        wants_play: true,
        playing: true,
        duration_ms: 200_000,
        queue_len: 1,
        ..NowPlaying::default()
    }
}

struct Player {
    now: watch::Sender<NowPlaying>,
    sent: Mutex<Vec<MediaCommand>>,
}
impl BotPlayer for Player {
    fn now(&self) -> NowPlaying {
        self.now.borrow().clone()
    }
    fn changes(&self) -> watch::Receiver<NowPlaying> {
        self.now.subscribe()
    }
    fn send(&self, c: MediaCommand) {
        self.sent.lock().unwrap().push(c);
    }
    fn play_list(&self, _: Vec<Song>, _: usize, _: &str) {}
}

struct Lib;
impl BotLibrary for Lib {
    fn search(&self, _: String) -> BoxFut<Vec<Song>> {
        Box::pin(async { vec![] })
    }
    fn playlists(&self) -> BoxFut<Vec<String>> {
        Box::pin(async { vec![] })
    }
    fn playlist_songs(&self, _: String) -> BoxFut<Option<Vec<Song>>> {
        Box::pin(async { None })
    }
}

#[derive(Default)]
struct Audio(Mutex<Vec<bool>>);
impl BotAudio for Audio {
    fn route(&self, on: bool) {
        self.0.lock().unwrap().push(on);
    }
    fn next_frame(&self) -> Option<[i16; 1920]> {
        None
    }
}

#[derive(Default)]
struct Chat {
    posts: Mutex<Vec<(String, Card)>>,
    edits: Mutex<Vec<Card>>,
}
impl ChatOut for Chat {
    fn post(&self, channel: &str, card: &Card) -> BoxFut<Result<String, BotError>> {
        let mut p = self.posts.lock().unwrap();
        p.push((channel.into(), card.clone()));
        let id = format!("m{}", p.len());
        Box::pin(async move { Ok(id) })
    }
    fn edit(&self, _: &str, _: &str, card: &Card) -> BoxFut<Result<bool, BotError>> {
        self.edits.lock().unwrap().push(card.clone());
        Box::pin(async { Ok(true) })
    }
}

fn named(id: &str, name: &str) -> Named {
    Named {
        id: id.into(),
        name: name.into(),
    }
}

fn kitchen() -> BotServer {
    BotServer {
        id: "srv".into(),
        name: "Kitchen".into(),
        text: vec![named("music", "music")],
        voice: vec![named("jam", "Jamming"), named("lobby", "Lobby")],
        roles: vec![named("dj", "DJ")],
    }
}

struct Conn {
    world: Arc<World>,
    servers: watch::Sender<Vec<BotServer>>,
}
impl BotConnection for Conn {
    fn name(&self) -> String {
        "Test Bot".into()
    }
    fn servers(&self) -> watch::Receiver<Vec<BotServer>> {
        self.servers.subscribe()
    }
    fn join(&self, server: &str, channel: &str) -> BoxFut<Result<BotPlace, String>> {
        self.world.joins.lock().unwrap().push(channel.to_string());
        let fail = self.world.join_error.lock().unwrap().clone();
        let place = BotPlace {
            server_id: server.into(),
            server_name: "Kitchen".into(),
            channel_id: channel.into(),
            channel_name: kitchen()
                .voice
                .iter()
                .find(|c| c.id == channel)
                .map(|c| c.name.clone())
                .unwrap_or_default(),
        };
        Box::pin(async move { fail.map_or(Ok(place), Err) })
    }
    fn leave_voice(&self) -> BoxFut<()> {
        self.world.voice_leaves.fetch_add(1, Ordering::Relaxed);
        Box::pin(async {})
    }
    fn chat(&self) -> Option<Arc<dyn ChatOut>> {
        Some(self.world.chat.clone())
    }
    fn close(&self) -> BoxFut<()> {
        self.world.closes.fetch_add(1, Ordering::Relaxed);
        Box::pin(async {})
    }
}

#[derive(Default)]
struct World {
    connects: AtomicUsize,
    closes: AtomicUsize,
    voice_leaves: AtomicUsize,
    fail: Mutex<Option<BotError>>,
    join_error: Mutex<Option<String>>,
    gate: Mutex<Option<Arc<Notify>>>,
    joins: Mutex<Vec<String>>,
    chat: Arc<Chat>,
}

struct Rig {
    bot: DiscordBot,
    world: Arc<World>,
    player: Arc<Player>,
    audio: Arc<Audio>,
    _dir: tempfile::TempDir,
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let world = Arc::new(World::default());
    let player = Arc::new(Player {
        now: watch::channel(NowPlaying::default()).0,
        sent: Mutex::new(vec![]),
    });
    let audio = Arc::new(Audio::default());
    let w = world.clone();
    let connector: Connector = Arc::new(move |_token, _core| {
        let w = w.clone();
        Box::pin(async move {
            w.connects.fetch_add(1, Ordering::Relaxed);
            let gate = w.gate.lock().unwrap().clone();
            if let Some(g) = gate {
                g.notified().await;
            }
            if let Some(e) = w.fail.lock().unwrap().clone() {
                return Err(e);
            }
            let conn: Arc<dyn BotConnection> = Arc::new(Conn {
                world: w.clone(),
                servers: watch::channel(vec![kitchen()]).0,
            });
            Ok(conn)
        })
    });
    let bot = DiscordBot::with_connector(
        dir.path(),
        tokio::runtime::Handle::current(),
        player.clone(),
        Arc::new(Lib),
        audio.clone(),
        connector,
    );
    Rig {
        bot,
        world,
        player,
        audio,
        _dir: dir,
    }
}

async fn online() -> Rig {
    let r = rig();
    r.bot.tokens().write(TOKEN).unwrap();
    r.bot.start();
    wait(&r.bot, |s| matches!(s, BotStatus::Online { .. })).await;
    r
}

async fn wait(b: &DiscordBot, what: impl Fn(&BotStatus) -> bool) -> BotStatus {
    let mut rx = b.status();
    tokio::time::timeout(Duration::from_secs(5), rx.wait_for(|s| what(s)))
        .await
        .unwrap()
        .unwrap()
        .clone()
}

async fn eventually(what: impl Fn() -> bool) {
    for _ in 0..300 {
        if what() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out");
}

fn in_voice(channel: &str, listeners: u32) -> BotStatus {
    BotStatus::InVoice {
        name: "Test Bot".into(),
        channel: channel.into(),
        listeners,
    }
}

fn online_status() -> BotStatus {
    BotStatus::Online {
        name: "Test Bot".into(),
    }
}

fn place(channel: &str, name: &str) -> BotPlace {
    BotPlace {
        server_id: "srv".into(),
        server_name: "Kitchen".into(),
        channel_id: channel.into(),
        channel_name: name.into(),
    }
}

fn paused(r: &Rig) -> usize {
    r.player
        .sent
        .lock()
        .unwrap()
        .iter()
        .filter(|c| **c == MediaCommand::Pause)
        .count()
}

// ---- start and stop

#[tokio::test]
async fn no_token_no_start() {
    let r = rig();
    r.bot.start();
    assert_eq!(
        wait(&r.bot, |s| matches!(s, BotStatus::Failed(_))).await,
        BotStatus::Failed("Paste your bot's token first.".into())
    );
    assert_eq!(r.world.connects.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn start_shows_starting_then_online() {
    let r = rig();
    r.bot.tokens().write(TOKEN).unwrap();
    let gate = Arc::new(Notify::new());
    *r.world.gate.lock().unwrap() = Some(gate.clone());
    r.bot.start();
    assert_eq!(*r.bot.status().borrow(), BotStatus::Starting);
    gate.notify_one();
    assert_eq!(
        wait(&r.bot, |s| matches!(s, BotStatus::Online { .. })).await,
        online_status()
    );
}

#[tokio::test]
async fn wrong_token_fails_and_leaves_nothing() {
    let r = rig();
    r.bot.tokens().write(TOKEN).unwrap();
    *r.world.fail.lock().unwrap() = Some(BotError::InvalidToken);
    r.bot.start();
    assert_eq!(
        wait(&r.bot, |s| matches!(s, BotStatus::Failed(_))).await,
        BotStatus::Failed("The token is wrong, paste it again.".into())
    );
    *r.world.fail.lock().unwrap() = None;
    r.bot.start();
    assert_eq!(
        wait(&r.bot, |s| matches!(s, BotStatus::Online { .. })).await,
        online_status()
    );
    assert_eq!(r.world.connects.load(Ordering::Relaxed), 2);
    assert_eq!(r.world.closes.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn start_twice_makes_one_bot() {
    let r = rig();
    r.bot.tokens().write(TOKEN).unwrap();
    r.bot.start();
    r.bot.start();
    wait(&r.bot, |s| matches!(s, BotStatus::Online { .. })).await;
    r.bot.start();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(r.world.connects.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn stop_while_starting_closes_the_late_connection() {
    let r = rig();
    r.bot.tokens().write(TOKEN).unwrap();
    let gate = Arc::new(Notify::new());
    *r.world.gate.lock().unwrap() = Some(gate.clone());
    r.bot.start();
    r.bot.stop();
    assert_eq!(*r.bot.status().borrow(), BotStatus::Off);
    gate.notify_one();
    eventually(|| r.world.closes.load(Ordering::Relaxed) == 1).await;
    assert_eq!(*r.bot.status().borrow(), BotStatus::Off);
}

#[tokio::test]
async fn stop_after_a_failed_start_keeps_the_reason() {
    let r = rig();
    r.bot.start();
    wait(&r.bot, |s| matches!(s, BotStatus::Failed(_))).await;
    r.bot.stop();
    assert_eq!(
        *r.bot.status().borrow(),
        BotStatus::Failed("Paste your bot's token first.".into())
    );
}

#[tokio::test]
async fn stop_of_a_running_bot_closes_it_once() {
    let r = online().await;
    r.bot.stop();
    assert_eq!(*r.bot.status().borrow(), BotStatus::Off);
    eventually(|| r.world.closes.load(Ordering::Relaxed) == 1).await;
    r.bot.stop();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(r.world.closes.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn close_waits_for_the_connection_to_shut() {
    let r = online().await;
    r.bot.close().await;
    assert_eq!(r.world.closes.load(Ordering::Relaxed), 1);
    assert_eq!(*r.bot.status().borrow(), BotStatus::Off);
}

#[tokio::test]
async fn servers_follow_the_connection_and_clear_on_stop() {
    let r = online().await;
    let mut rx = r.bot.servers();
    tokio::time::timeout(Duration::from_secs(5), rx.wait_for(|s| !s.is_empty()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(*rx.borrow(), vec![kitchen()]);
    r.bot.stop();
    assert!(rx.borrow().is_empty());
}

// ---- voice

#[tokio::test]
async fn join_from_the_app_is_quiet() {
    let r = online().await;
    assert_eq!(r.bot.join_quietly("srv", "jam").await, None);
    assert_eq!(*r.world.joins.lock().unwrap(), vec!["jam"]);
    assert_eq!(r.audio.0.lock().unwrap().last(), Some(&true));
    assert_eq!(paused(&r), 1);
    assert_eq!(r.bot.place(), Some(place("jam", "Jamming")));
    assert_eq!(*r.bot.status().borrow(), in_voice("Jamming", 0));
    assert!(*r.bot.in_voice().borrow());
}

#[tokio::test]
async fn join_errors_are_told_in_words() {
    let r = rig();
    assert_eq!(r.bot.join_quietly("srv", "jam").await, Some("The bot is off.".into()));
    let r = online().await;
    *r.world.join_error.lock().unwrap() = Some("Missing permission.".into());
    assert_eq!(
        r.bot.join_quietly("srv", "jam").await,
        Some("I couldn't join: Missing permission.".into())
    );
    *r.world.join_error.lock().unwrap() = Some(String::new());
    assert_eq!(
        r.bot.join_quietly("srv", "jam").await,
        Some("I couldn't join: Discord refused.".into())
    );
    assert_eq!(r.bot.place(), None);
    assert_eq!(*r.bot.status().borrow(), online_status());
    assert!(r.audio.0.lock().unwrap().is_empty());
}

#[tokio::test]
async fn move_to_is_quiet_and_keeps_the_listeners() {
    let r = online().await;
    r.bot.join_quietly("srv", "jam").await;
    r.bot.host().listeners(2);
    assert_eq!(r.bot.move_to("lobby").await, None);
    assert_eq!(*r.world.joins.lock().unwrap(), vec!["jam", "lobby"]);
    assert_eq!(paused(&r), 2);
    assert_eq!(r.audio.0.lock().unwrap().iter().filter(|b| **b).count(), 1);
    assert_eq!(r.bot.place(), Some(place("lobby", "Lobby")));
    assert_eq!(*r.bot.status().borrow(), in_voice("Lobby", 2));
}

#[tokio::test]
async fn dragged_in_discord_is_a_quiet_move() {
    let r = online().await;
    r.bot.join_quietly("srv", "jam").await;
    r.bot.host().listeners(2);
    r.bot.host().moved("srv", "lobby", "Lobby");
    assert_eq!(paused(&r), 2);
    assert_eq!(r.bot.place(), Some(place("lobby", "Lobby")));
    assert_eq!(*r.bot.status().borrow(), in_voice("Lobby", 2));
}

#[tokio::test]
async fn kicked_out_is_leaving() {
    let r = online().await;
    r.bot.join_quietly("srv", "jam").await;
    r.bot.host().left();
    assert_eq!(r.audio.0.lock().unwrap().last(), Some(&false));
    assert_eq!(r.bot.place(), None);
    assert_eq!(*r.bot.status().borrow(), online_status());
    eventually(|| r.world.voice_leaves.load(Ordering::Relaxed) == 1).await;
}

#[tokio::test]
async fn leaving_from_the_app() {
    let r = online().await;
    r.bot.join_quietly("srv", "jam").await;
    r.bot.leave_voice().await;
    assert_eq!(r.world.voice_leaves.load(Ordering::Relaxed), 1);
    assert_eq!(r.audio.0.lock().unwrap().last(), Some(&false));
    assert_eq!(r.bot.place(), None);
    assert!(!*r.bot.in_voice().borrow());
}

#[tokio::test]
async fn the_gateway_joins_loud_and_the_bot_off_refuses() {
    let r = online().await;
    r.bot.host().join("srv", "jam").await.unwrap();
    assert_eq!(paused(&r), 0);
    assert_eq!(r.bot.place(), Some(place("jam", "Jamming")));
    r.bot.stop();
    assert_eq!(r.bot.host().join("srv", "jam").await, Err("The bot is off.".into()));
}

#[tokio::test]
async fn reconnecting_shows_and_goes_back() {
    let r = online().await;
    r.bot.join_quietly("srv", "jam").await;
    r.bot.host().reconnecting(true);
    assert_eq!(*r.bot.status().borrow(), BotStatus::Reconnecting);
    r.bot.host().reconnecting(false);
    assert_eq!(*r.bot.status().borrow(), in_voice("Jamming", 0));
}

#[tokio::test]
async fn a_dead_gateway_fails_the_bot() {
    let r = online().await;
    r.bot.host().failed(BotError::InvalidToken);
    assert_eq!(
        *r.bot.status().borrow(),
        BotStatus::Failed("The token is wrong, paste it again.".into())
    );
    eventually(|| r.world.closes.load(Ordering::Relaxed) == 1).await;
}

// ---- the player card

#[tokio::test]
async fn music_in_voice_posts_a_card_where_the_command_was() {
    let r = online().await;
    r.bot.host().command_in("music");
    r.bot.host().join("srv", "jam").await.unwrap();
    r.bot.host().listeners(2);
    r.player.now.send_replace(playing(1));
    eventually(|| r.world.chat.posts.lock().unwrap().len() == 1).await;
    let posts = r.world.chat.posts.lock().unwrap().clone();
    assert_eq!(posts[0].0, "music");
    assert!(posts[0].1.lines.contains(&"in Jamming · 2 listening".to_string()));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(r.world.chat.posts.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn music_started_from_the_app_posts_in_the_voice_chat() {
    let r = online().await;
    r.bot.host().command_in("music");
    r.bot.join_quietly("srv", "jam").await;
    r.player.now.send_replace(playing(1));
    eventually(|| r.world.chat.posts.lock().unwrap().len() == 1).await;
    assert_eq!(r.world.chat.posts.lock().unwrap()[0].0, "jam");
}

#[tokio::test]
async fn no_card_outside_voice() {
    let r = online().await;
    r.player.now.send_replace(playing(1));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(r.world.chat.posts.lock().unwrap().is_empty());
}

#[tokio::test]
async fn leaving_ends_the_card() {
    let r = online().await;
    r.bot.join_quietly("srv", "jam").await;
    r.player.now.send_replace(playing(1));
    eventually(|| r.world.chat.posts.lock().unwrap().len() == 1).await;
    r.bot.host().left();
    eventually(|| r.world.chat.edits.lock().unwrap().last() == Some(&stopped_card(Some("Song 1")))).await;
}

#[tokio::test]
async fn added_by_comes_from_the_commands() {
    let r = rig();
    assert_eq!(r.bot.added_by(&SongId("x".into())), None);
}
