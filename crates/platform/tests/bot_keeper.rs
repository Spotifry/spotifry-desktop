use model::{RepeatMode, Song, SongId};
use platform::bot::*;
use platform::{BoxFut, MediaCommand, NowPlaying};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;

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

fn np(i: usize, playing: bool) -> NowPlaying {
    NowPlaying {
        song: Some(song(i)),
        wants_play: playing,
        playing,
        duration_ms: 200_000,
        queue_len: 6,
        up_next: (i + 1..6).map(song).collect(),
        repeat: RepeatMode::Off,
        ..NowPlaying::default()
    }
}

struct Player(watch::Sender<NowPlaying>);
impl BotPlayer for Player {
    fn now(&self) -> NowPlaying {
        self.0.borrow().clone()
    }
    fn changes(&self) -> watch::Receiver<NowPlaying> {
        self.0.subscribe()
    }
    fn send(&self, _: MediaCommand) {}
    fn play_list(&self, _: Vec<Song>, _: usize, _: &str) {}
}

#[derive(Default)]
struct Chat {
    posts: Mutex<Vec<(String, Card)>>,
    edits: Mutex<Vec<(String, String, Card)>>,
    deleted: Mutex<Vec<String>>,
    refuse: Mutex<Vec<String>>,
    gate: Mutex<Option<Arc<tokio::sync::Notify>>>,
}
impl Chat {
    fn edits_of(&self, id: &str) -> Vec<Card> {
        self.edits
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.1 == id)
            .map(|e| e.2.clone())
            .collect()
    }
    fn posts(&self) -> usize {
        self.posts.lock().unwrap().len()
    }
}
impl ChatOut for Chat {
    fn post(&self, channel: &str, card: &Card) -> BoxFut<Result<String, BotError>> {
        let gate = self.gate.lock().unwrap().clone();
        let refused = self.refuse.lock().unwrap().contains(&channel.to_string());
        let mut p = self.posts.lock().unwrap();
        p.push((channel.into(), card.clone()));
        let id = format!("m{}", p.len());
        Box::pin(async move {
            if let Some(g) = gate {
                g.notified().await;
            }
            if refused {
                Err(BotError::Other("Missing permission".into()))
            } else {
                Ok(id)
            }
        })
    }
    fn edit(&self, channel: &str, message: &str, card: &Card) -> BoxFut<Result<bool, BotError>> {
        let gone = self.deleted.lock().unwrap().contains(&message.to_string());
        if !gone {
            self.edits
                .lock()
                .unwrap()
                .push((channel.into(), message.into(), card.clone()));
        }
        Box::pin(async move { Ok(!gone) })
    }
}

fn setup(tick: u64) -> (Arc<Chat>, Arc<Player>, CardKeeper) {
    let chat = Arc::new(Chat::default());
    let player = Arc::new(Player(watch::channel(np(0, true)).0));
    let k = CardKeeper::new(
        chat.clone(),
        player.clone(),
        Arc::new(|| Some(("Jamming".into(), 2))),
        Arc::new(|_| None),
        Duration::from_millis(tick),
    );
    (chat, player, k)
}

async fn settle() {
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
}

#[tokio::test(start_paused = true)]
async fn first_show_posts() {
    let (chat, _p, k) = setup(60_000);
    assert!(k.show_in("music").await);
    let posts = chat.posts.lock().unwrap();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].0, "music");
    assert_eq!(posts[0].1.lines[0], "NOW PLAYING");
    assert!(posts[0].1.lines.contains(&"in Jamming · 2 listening".to_string()));
}

#[tokio::test(start_paused = true)]
async fn second_show_retires_first() {
    let (chat, _p, k) = setup(60_000);
    k.show_in("music").await;
    k.show_in("general").await;
    assert_eq!(chat.edits_of("m1"), vec![moved_card()]);
    let channels: Vec<String> = chat.posts.lock().unwrap().iter().map(|p| p.0.clone()).collect();
    assert_eq!(channels, ["music", "general"]);
    assert!(!k.is_live("m1") && k.is_live("m2"));
}

#[tokio::test(start_paused = true)]
async fn song_change_edits_at_once() {
    let (chat, p, k) = setup(60_000);
    k.show_in("music").await;
    p.0.send_replace(np(1, true));
    settle().await;
    assert_eq!(chat.edits_of("m1").last().unwrap().lines[1], "**Song 1** · Artist 1");
    p.0.send_replace(np(1, false));
    settle().await;
    assert_eq!(chat.edits_of("m1").last().unwrap().lines[0], "PAUSED");
}

#[tokio::test(start_paused = true)]
async fn next_three_change_edits_at_once() {
    let (chat, p, k) = setup(60_000);
    k.show_in("music").await;
    let mut n = np(0, true);
    n.up_next.swap(0, 1);
    p.0.send_replace(n);
    settle().await;
    assert_eq!(chat.edits_of("m1").len(), 1);
}

#[tokio::test(start_paused = true)]
async fn same_state_no_edit() {
    let (chat, p, k) = setup(60_000);
    k.show_in("music").await;
    p.0.send_modify(|n| {
        n.duration_ms = 200_001;
        n.position_ms = 5000;
        n.up_next.truncate(3); // the fourth song is not on the card
    });
    settle().await;
    assert!(chat.edits_of("m1").is_empty());
}

#[tokio::test(start_paused = true)]
async fn loading_is_no_change() {
    let (chat, p, k) = setup(60_000);
    k.show_in("music").await;
    p.0.send_modify(|n| n.playing = false);
    settle().await;
    assert!(chat.edits_of("m1").is_empty());
}

#[tokio::test(start_paused = true)]
async fn tick_edits_while_playing_only() {
    let (chat, p, k) = setup(15_000);
    k.show_in("music").await;
    for _ in 0..3 {
        tokio::time::sleep(Duration::from_secs(15)).await;
        settle().await;
    }
    assert_eq!(chat.edits_of("m1").len(), 3);
    p.0.send_replace(np(0, false));
    settle().await;
    let paused = chat.edits_of("m1").len();
    tokio::time::sleep(Duration::from_secs(60)).await;
    settle().await;
    assert_eq!(chat.edits_of("m1").len(), paused);
}

#[tokio::test(start_paused = true)]
async fn stop_ends_it() {
    let (chat, p, k) = setup(60_000);
    k.show_in("music").await;
    k.stop().await;
    assert_eq!(chat.edits_of("m1"), vec![stopped_card(Some("Song 0"))]);
    assert!(!k.is_live("m1") && !k.live());
    p.0.send_replace(np(1, true));
    tokio::time::sleep(Duration::from_secs(120)).await;
    settle().await;
    assert_eq!(chat.edits.lock().unwrap().len(), 1);
    assert_eq!(chat.posts(), 1);
}

#[tokio::test(start_paused = true)]
async fn stop_wins_over_tick() {
    let (chat, _p, k) = setup(20);
    k.show_in("music").await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    settle().await;
    k.stop().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    settle().await;
    assert_eq!(chat.edits_of("m1").last().unwrap(), &stopped_card(Some("Song 0")));
}

#[tokio::test(start_paused = true)]
async fn deleted_card_is_reposted() {
    let (chat, p, k) = setup(60_000);
    k.show_in("music").await;
    chat.deleted.lock().unwrap().push("m1".into());
    p.0.send_replace(np(1, true));
    settle().await;
    assert!(!k.is_live("m1"));
    assert!(k.live());
    p.0.send_replace(np(2, true));
    settle().await;
    assert_eq!(chat.posts(), 2);
    assert_eq!(chat.posts.lock().unwrap()[1].0, "music");
    assert!(k.is_live("m2"));
    tokio::time::sleep(Duration::from_secs(1)).await;
    settle().await;
    assert_eq!(chat.posts(), 2); // no loop
}

#[tokio::test(start_paused = true)]
async fn is_live_only_for_current() {
    let (_c, _p, k) = setup(60_000);
    assert!(!k.is_live("m1") && !k.live());
    k.show_in("music").await;
    assert!(k.is_live("m1") && !k.is_live("other") && k.live());
}

#[tokio::test(start_paused = true)]
async fn is_live_does_not_wait_for_discord() {
    let (chat, _p, k) = setup(60_000);
    let gate = Arc::new(tokio::sync::Notify::new());
    *chat.gate.lock().unwrap() = Some(gate.clone());
    let k = Arc::new(k);
    let k2 = k.clone();
    let t = tokio::spawn(async move { k2.show_in("music").await });
    settle().await;
    assert!(!k.is_live("m1") && !k.live());
    gate.notify_one();
    assert!(t.await.unwrap());
    assert!(k.is_live("m1"));
}

#[tokio::test(start_paused = true)]
async fn failed_post_keeps_old_card() {
    let (chat, _p, k) = setup(60_000);
    chat.refuse.lock().unwrap().push("locked".into());
    assert!(k.show_in("music").await);
    assert!(!k.show_in("locked").await);
    assert!(k.is_live("m1"));
    assert!(chat.edits_of("m1").is_empty());
}
