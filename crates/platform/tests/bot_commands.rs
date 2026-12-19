use model::{Song, SongId};
use platform::bot::*;
use platform::{BoxFut, MediaCommand, NowPlaying};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

fn song(i: usize) -> Song {
    Song {
        id: SongId(format!("s{i}")),
        title: format!("Song {i}"),
        artist: format!("Artist {i}"),
        duration_sec: 200 + i as u32,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

fn found() -> Song {
    Song {
        id: SongId("f".into()),
        title: "Hujan Pagi".into(),
        artist: "Kala Biru".into(),
        duration_sec: 211,
        ..song(0)
    }
}

/// Keeps a queue like the audio player: PlayNext inserts after the playing song, Next plays it.
struct Player {
    tx: watch::Sender<NowPlaying>,
    queue: Mutex<(Vec<Song>, usize, bool, bool)>, // songs, index, playing, wants_play
    sent: Mutex<Vec<MediaCommand>>,
    nexts: Mutex<u32>,
}

impl Player {
    fn new() -> Arc<Self> {
        Arc::new(Player {
            tx: watch::channel(NowPlaying::default()).0,
            queue: Mutex::new((vec![], 0, false, false)),
            sent: Mutex::new(vec![]),
            nexts: Mutex::new(0),
        })
    }
    fn set(&self, queue: Vec<Song>, index: usize, playing: bool) {
        *self.queue.lock().unwrap() = (queue, index, playing, playing);
        self.publish();
    }
    fn publish(&self) {
        let (q, i, playing, wants) = self.queue.lock().unwrap().clone();
        self.tx.send_replace(NowPlaying {
            song: q.get(i).cloned(),
            wants_play: wants,
            playing,
            queue_len: q.len(),
            up_next: q.iter().skip(i + 1).cloned().collect(),
            ..NowPlaying::default()
        });
    }
}

impl BotPlayer for Player {
    fn now(&self) -> NowPlaying {
        self.tx.borrow().clone()
    }
    fn changes(&self) -> watch::Receiver<NowPlaying> {
        self.tx.subscribe()
    }
    fn send(&self, c: MediaCommand) {
        self.sent.lock().unwrap().push(c.clone());
        {
            let mut g = self.queue.lock().unwrap();
            match c {
                MediaCommand::AddToQueue(s) => g.0.extend(s),
                MediaCommand::PlayNext(s) => {
                    let at = g.1 + 1;
                    for (k, x) in s.into_iter().enumerate() {
                        g.0.insert(at + k, x);
                    }
                }
                MediaCommand::Next => {
                    *self.nexts.lock().unwrap() += 1;
                    if g.1 + 1 < g.0.len() {
                        g.1 += 1;
                    }
                    g.2 = true;
                    g.3 = true;
                }
                MediaCommand::Pause => (g.2, g.3) = (false, false),
                MediaCommand::Resume | MediaCommand::Toggle => (g.2, g.3) = (true, true),
                _ => {}
            }
        }
        self.publish();
    }
    fn play_list(&self, songs: Vec<Song>, start: usize, _from: &str) {
        self.set(songs, start, true);
    }
}

struct Lib {
    gym: Vec<Song>,
}

impl BotLibrary for Lib {
    fn search(&self, q: String) -> BoxFut<Vec<Song>> {
        Box::pin(async move {
            if q == "nothing" {
                vec![]
            } else {
                vec![found(), song(99)]
            }
        })
    }
    fn playlists(&self) -> BoxFut<Vec<String>> {
        Box::pin(async { vec!["Saved songs".into(), "Gym".into(), "Gym slow".into()] })
    }
    fn playlist_songs(&self, name: String) -> BoxFut<Option<Vec<Song>>> {
        let gym = self.gym.clone();
        Box::pin(async move {
            Some(match name.as_str() {
                "Saved songs" => vec![song(7)],
                "Gym" => gym,
                _ => vec![],
            })
        })
    }
}

struct Setup {
    cmd: Commands,
    player: Arc<Player>,
    rules: Arc<RulesStore>,
    place: Arc<Mutex<Option<BotPlace>>>,
    _dir: tempfile::TempDir,
}

fn named(id: &str, name: &str) -> Named {
    Named {
        id: id.into(),
        name: name.into(),
    }
}

fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let rules = Arc::new(RulesStore::open(dir.path().join("rules.json")));
    rules.set(
        "srv",
        ServerRules {
            dj_roles: vec![named("dj", "DJ")],
            dj_people: vec![named("budi", "Budi")],
            only_channels: None,
        },
    );
    let player = Player::new();
    let place = Arc::new(Mutex::new(Some(BotPlace {
        server_id: "srv".into(),
        server_name: "Spotifry Kitchen".into(),
        channel_id: "jam".into(),
        channel_name: "Jamming".into(),
    })));
    let p = place.clone();
    let cmd = Commands::new(
        player.clone(),
        Arc::new(Lib {
            gym: (1..=5).map(song).collect(),
        }),
        rules.clone(),
        Arc::new(|| HashSet::from(["owner".to_string()])),
        Arc::new(|_| ["music", "general", "jam", "lobby"].map(String::from).into()),
        Arc::new(|_, id| match id {
            "jam" => Some("Jamming".into()),
            "lobby" => Some("Lobby".into()),
            _ => None,
        }),
        Arc::new(move || p.lock().unwrap().clone()),
        Arc::new(|m| m == "live"),
    );
    Setup {
        cmd,
        player,
        rules,
        place,
        _dir: dir,
    }
}

fn caller(user: &str) -> Caller {
    Caller {
        server_id: "srv".into(),
        voice_channel_id: Some("jam".into()),
        voice_channel_name: Some("Jamming".into()),
        user_id: user.into(),
        channel_id: "general".into(),
        channel_name: "general".into(),
        ..Caller::default()
    }
}
fn friend() -> Caller {
    Caller {
        role_ids: ["member".to_string()].into(),
        ..caller("sari")
    }
}
fn dj(c: Caller) -> Caller {
    Caller {
        role_ids: ["dj".to_string()].into(),
        ..c
    }
}
fn lobby(c: Caller) -> Caller {
    Caller {
        voice_channel_id: Some("lobby".into()),
        voice_channel_name: Some("Lobby".into()),
        ..c
    }
}

fn words(r: &Reply) -> String {
    match r {
        Reply::Text { text, .. } => text.clone(),
        Reply::Card { card, .. } => card.lines.join("\n"),
        r => panic!("{r:?}"),
    }
}
fn priv_text(t: &str) -> Reply {
    Reply::Text {
        text: t.into(),
        private: true,
    }
}
fn plain(t: &str) -> Reply {
    Reply::Text {
        text: t.into(),
        private: false,
    }
}
fn card(c: Card) -> Reply {
    Reply::Card {
        card: c,
        private: false,
    }
}
fn only(s: &Setup, ids: &[(&str, &str)]) {
    let mut r = s.rules.get("srv");
    r.only_channels = Some(ids.iter().map(|(i, n)| named(i, n)).collect());
    s.rules.set("srv", r);
}

#[tokio::test]
async fn voice_refusals() {
    let s = setup();
    let nobody = Caller {
        voice_channel_id: None,
        voice_channel_name: None,
        ..caller("")
    };
    assert_eq!(words(&s.cmd.play(&nobody, "x").await), "Join a voice channel first.");
    assert_eq!(
        words(&s.cmd.play(&lobby(caller("sari")), "x").await),
        "Join Jamming first."
    );
    assert_eq!(words(&s.cmd.skip(&lobby(caller("owner")))), "Join Jamming first.");
    let other = Caller {
        server_id: "other".into(),
        ..caller("sari")
    };
    assert_eq!(
        words(&s.cmd.play(&other, "x").await),
        "Playing in Spotifry Kitchen right now."
    );
    assert!(matches!(
        s.cmd.queue(&lobby(friend()), 1),
        Reply::Text { private: true, .. }
    ));
}

#[tokio::test]
async fn play_brings_bot() {
    let s = setup();
    *s.place.lock().unwrap() = None;
    let r = s.cmd.play(&lobby(caller("")), "hujan pagi").await;
    assert_eq!(
        r,
        Reply::Join {
            server_id: "srv".into(),
            channel_id: "lobby".into(),
            then: Box::new(card(added_card(&found(), None, "")))
        }
    );
    assert_eq!(
        s.cmd.skip(&lobby(caller("owner"))),
        priv_text("I'm not in a voice channel. Use /play or /playlist.")
    );
}

#[tokio::test]
async fn a_private_answer_brings_nobody() {
    let s = setup();
    *s.place.lock().unwrap() = None;
    assert_eq!(
        s.cmd.play(&friend(), "nothing").await,
        priv_text("Nothing found for \"nothing\".")
    );
    assert_eq!(
        s.cmd.playlist(&caller("owner"), "Chill").await,
        priv_text("No playlist called \"Chill\".")
    );
}

#[tokio::test]
async fn play_while_playing_adds_to_queue() {
    let s = setup();
    s.player.set((0..12).map(song).collect(), 0, true);
    let r = s.cmd.play(&caller("owner"), "hujan pagi").await;
    assert_eq!(words(&r), "Added **Hujan Pagi** · Kala Biru\n12th in queue");
    assert_eq!(
        s.player.sent.lock().unwrap().clone(),
        vec![MediaCommand::AddToQueue(vec![found()])]
    );
}

#[tokio::test]
async fn play_when_stopped_with_queue_plays_next() {
    let s = setup();
    s.player.set((0..300).map(song).collect(), 40, false);
    let r = s.cmd.play(&caller("owner"), "hujan pagi").await;
    assert_eq!(r, card(added_card(&found(), None, "")));
    assert_eq!(
        s.player.sent.lock().unwrap().clone(),
        vec![MediaCommand::PlayNext(vec![found()]), MediaCommand::Next]
    );
    assert_eq!(s.player.now().song, Some(found()));
}

#[tokio::test]
async fn play_with_empty_queue_starts_list() {
    let s = setup();
    assert_eq!(
        words(&s.cmd.play(&caller("owner"), "hujan pagi").await),
        "Playing **Hujan Pagi** · Kala Biru"
    );
    assert_eq!(s.player.now().song, Some(found()));
    assert!(s.player.sent.lock().unwrap().is_empty());
}

#[tokio::test]
async fn playlists() {
    let s = setup();
    s.player.set((0..3).map(song).collect(), 0, true);
    let gym: Vec<Song> = (1..=5).map(song).collect();
    assert_eq!(
        s.cmd.playlist(&caller("owner"), " gym ").await,
        card(playlist_card("Gym", &gym))
    );
    assert_eq!(s.player.now().up_next.len(), 4);
    assert_eq!(
        s.cmd.playlist(&caller("owner"), "Gym slow").await,
        plain("Gym slow is empty.")
    );
    assert_eq!(
        s.cmd.playlist(&caller("owner"), "Chill").await,
        priv_text("No playlist called \"Chill\".")
    );
}

#[tokio::test]
async fn queue_and_now() {
    let s = setup();
    s.player.set((0..30).map(song).collect(), 5, true);
    let n = s.player.now();
    assert_eq!(s.cmd.queue(&caller("owner"), 1), card(queue_card(&n, 1)));
    assert_eq!(s.cmd.queue(&caller("owner"), 3), card(queue_card(&n, 3)));
    assert_eq!(s.cmd.now_playing(&caller("owner")), Reply::ShowPlayer);
    s.player.set(vec![], 0, false);
    assert_eq!(s.cmd.now_playing(&caller("owner")), plain("Nothing playing."));
    assert_eq!(s.cmd.queue(&friend(), 1), plain("Nothing in the queue."));
}

#[tokio::test]
async fn pause_resume_skip() {
    let s = setup();
    let me = caller("owner");
    s.player.set(vec![found(), song(1)], 0, true);
    assert_eq!(s.cmd.pause(&me), plain("Paused."));
    assert!(!s.player.now().playing);
    assert_eq!(s.cmd.resume(&me), plain("Playing."));
    assert!(s.player.now().playing);
    s.cmd.resume(&me);
    assert!(s.player.now().playing, "already playing: no toggle off");
    assert_eq!(s.cmd.skip(&me), plain("Skipped."));
    assert_eq!(*s.player.nexts.lock().unwrap(), 1);
    assert_eq!(s.cmd.leave(&me), plain("Bye."));
}

#[tokio::test]
async fn non_djs_are_refused() {
    let s = setup();
    s.player.set(vec![found(), song(1)], 0, true);
    let f = friend();
    for (r, w) in [
        (s.cmd.skip(&f), "skip"),
        (s.cmd.pause(&f), "pause"),
        (s.cmd.resume(&f), "resume"),
        (s.cmd.playlist(&f, "gym").await, "play a playlist"),
        (s.cmd.leave(&f), "make me leave"),
        (s.cmd.skip(&caller("")), "skip"),
    ] {
        assert_eq!(r, priv_text(&format!("You don't have permission to {w}.")));
    }
    assert_eq!(*s.player.nexts.lock().unwrap(), 0);
    assert!(s.player.now().playing);
    assert_eq!(s.cmd.skip(&dj(friend())), plain("Skipped."));
    assert_eq!(
        s.cmd.skip(&Caller {
            user_id: "budi".into(),
            ..friend()
        }),
        plain("Skipped.")
    );
}

#[tokio::test]
async fn everyone_can_play_and_queue() {
    let s = setup();
    assert_eq!(
        s.cmd.play(&friend(), "hujan pagi").await,
        card(added_card(&found(), None, ""))
    );
    let nobody = caller("");
    s.player.set(vec![], 0, false);
    assert_eq!(
        s.cmd.play(&nobody, "hujan pagi").await,
        card(added_card(&found(), None, ""))
    );
    assert_eq!(s.cmd.check(&friend(), Act::Play, true), None);
    assert_eq!(
        s.cmd.check(&friend(), Act::Skip, true),
        Some(priv_text("You don't have permission to skip."))
    );
    let out = Caller {
        voice_channel_id: None,
        voice_channel_name: None,
        ..friend()
    };
    assert_eq!(
        s.cmd.check(&out, Act::Queue, true),
        Some(priv_text("Join a voice channel first."))
    );
}

#[tokio::test]
async fn only_these_channels() {
    let s = setup();
    only(&s, &[("gone", "old"), ("music", "music")]);
    assert_eq!(s.cmd.queue(&friend(), 1), priv_text("I only answer in #music."));
    let in_music = Caller {
        channel_id: "music".into(),
        ..friend()
    };
    assert_eq!(s.cmd.queue(&in_music, 1), plain("Nothing in the queue."));
    assert_eq!(
        s.cmd.queue(&caller("owner"), 1),
        plain("Nothing in the queue."),
        "owners skip the rule"
    );
}

#[tokio::test]
async fn thread_answers_where_its_channel_does() {
    let s = setup();
    only(&s, &[("music", "music")]);
    let t = Caller {
        channel_id: "thread-1".into(),
        parent_channel_id: "music".into(),
        ..friend()
    };
    assert_eq!(s.cmd.queue(&t, 1), plain("Nothing in the queue."));
    let t = Caller {
        channel_id: "thread-2".into(),
        parent_channel_id: "general".into(),
        ..friend()
    };
    assert_eq!(s.cmd.queue(&t, 1), priv_text("I only answer in #music."));
}

#[tokio::test]
async fn unlisted_voice_channel() {
    let s = setup();
    only(&s, &[("general", "general"), ("lobby", "Lobby")]);
    *s.place.lock().unwrap() = None;
    let no = priv_text("I can't play in Jamming.");
    assert_eq!(s.cmd.play(&friend(), "hujan pagi").await, no);
    assert_eq!(s.cmd.playlist(&dj(friend()), "gym").await, no);
    assert!(matches!(
        s.cmd.play(&lobby(friend()), "hujan pagi").await,
        Reply::Join { .. }
    ));
    // next to the bot, anyone may add songs
    *s.place.lock().unwrap() = Some(BotPlace {
        server_id: "srv".into(),
        server_name: "K".into(),
        channel_id: "jam".into(),
        channel_name: "Jamming".into(),
    });
    assert!(matches!(s.cmd.play(&friend(), "hujan pagi").await, Reply::Card { .. }));
}

#[tokio::test]
async fn remembers_who_added() {
    let s = setup();
    s.player.set(vec![song(1)], 0, true);
    let c = Caller {
        user_name: "Sari".into(),
        ..friend()
    };
    let r = s.cmd.play(&c, "hujan pagi").await;
    assert_eq!(r, card(added_card(&found(), Some(1), "Sari")));
    assert_eq!(s.cmd.added_by(&SongId("f".into())), Some("Sari".into()));
    assert_eq!(
        words(&r),
        "Added **Hujan Pagi** · Kala Biru\n1st in queue · added by Sari"
    );
}

#[test]
fn buttons_skip_where_rule() {
    let s = setup();
    s.player.set((0..25).map(song).collect(), 0, true);
    only(&s, &[("music", "music")]);
    assert_eq!(s.cmd.button(&dj(friend()), "mb:skip", "live"), Reply::Done);
    assert_eq!(
        s.cmd.button(&friend(), "mb:page:2", "an-old-queue-card"),
        Reply::EditCard(queue_card(&s.player.now(), 2))
    );
    assert_eq!(
        s.cmd.button(&friend(), "mb:queue", "live"),
        Reply::Card {
            card: queue_card(&s.player.now(), 1),
            private: true
        }
    );
    assert_eq!(
        s.cmd.button(&caller("owner"), "mb:pause", "old"),
        priv_text("This player has stopped.")
    );
    assert_eq!(
        s.cmd.button(&caller("owner"), "mb:wat", "live"),
        priv_text("I don't know that one.")
    );
    assert_eq!(
        s.cmd.button(&friend(), "mb:skip", "live"),
        priv_text("You don't have permission to skip.")
    );
    assert_eq!(
        s.cmd.button(&friend(), "mb:leave", "live"),
        priv_text("You don't have permission to make me leave.")
    );
    assert_eq!(s.cmd.button(&caller("owner"), "mb:leave", "live"), Reply::Done);
}

#[test]
fn play_button_while_loading_keeps_playing() {
    let s = setup();
    s.player.set(vec![found(), song(1)], 0, true);
    s.player.queue.lock().unwrap().2 = false; // still loading: wants play, no sound yet
    s.player.publish();
    assert_eq!(s.cmd.button(&caller("owner"), "mb:play", "live"), Reply::Done);
    assert!(s.player.now().wants_play);
    assert!(s.player.sent.lock().unwrap().is_empty());
}

#[tokio::test]
async fn playlist_names_limit() {
    let s = setup();
    assert_eq!(s.cmd.playlist_names("gy").await, vec!["Gym", "Gym slow"]);
    assert_eq!(s.cmd.playlist_names("").await, vec!["Saved songs", "Gym", "Gym slow"]);
}
