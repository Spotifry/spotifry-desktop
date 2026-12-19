use model::{Song, SongId};
use platform::bot::guilds::{Channel, Guild, Overwrite, Person, RoleInfo};
use platform::bot::rest::Rest;
use platform::bot::*;
use platform::{BoxFut, MediaCommand, NowPlaying};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use twilight_gateway::Event;
use wiremock::matchers::{any, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const BOT: &str = "111";
const PRIVATE: u64 = 64;

fn fx(name: &str) -> Value {
    let p = format!(
        "{}/tests/fixtures/discord/gateway/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn ev(v: &Value) -> Event {
    parse_event(&v.to_string()).unwrap()
}

fn fev(name: &str) -> Event {
    ev(&fx(name))
}

// ---- rules

#[test]
fn rate_limit() {
    let mut r = RateLimit::new(5, 10_000);
    for t in 0..5 {
        assert!(r.allow("u", t));
    }
    assert!(!r.allow("u", 6));
    assert!(r.allow("v", 6));
    assert!(r.allow("u", 10_001));
}

fn set(ids: &[&str]) -> HashSet<String> {
    ids.iter().map(|s| s.to_string()).collect()
}

#[test]
fn owner_in_rules() {
    assert_eq!(owner_in(&set(&[]), |_| Some(true)), None);
    assert_eq!(
        owner_in(&set(&["a", "b"]), |id| if id == "a" { None } else { Some(false) }),
        None
    );
    assert_eq!(owner_in(&set(&["a", "b"]), |id| Some(id == "b")), Some(true));
    assert_eq!(owner_in(&set(&["a"]), |_| Some(false)), Some(false));
}

#[tokio::test]
async fn found_once_retries_every_30s() {
    let f = FoundOnce::<u32>::new(30_000);
    let asked = AtomicU32::new(0);
    let fail = || async {
        asked.fetch_add(1, Ordering::SeqCst);
        Err(BotError::Network)
    };
    assert_eq!(f.get(0, fail).await, None);
    assert_eq!(f.get(10_000, fail).await, None);
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert_eq!(f.get(31_000, || async { Ok(5) }).await, Some(5));
    assert_eq!(f.get(32_000, fail).await, Some(5));
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert_eq!(f.cached(), Some(5));
}

#[test]
fn refused_intent_close_code() {
    assert!(refused_intent(&BotError::RefusedIntent));
    assert!(refused_intent(&BotError::Other("closed with 4014".into())));
    assert!(refused_intent(&BotError::Other("Disallowed Intent(s)".into())));
    assert!(!refused_intent(&BotError::InvalidToken));
    assert!(!refused_intent(&BotError::Network));
}

// ---- the cache

fn cached() -> Guilds {
    let g = Guilds::new();
    assert!(g.apply(&fev("guild_create")));
    g
}

fn names(v: &[Named]) -> Vec<&str> {
    v.iter().map(|n| n.name.as_str()).collect()
}

#[test]
fn servers_from_guild_create() {
    let servers = cached().servers(BOT);
    assert_eq!(servers.len(), 1);
    let s = &servers[0];
    assert_eq!((s.id.as_str(), s.name.as_str()), ("100", "Kitchen"));
    // text = type 0 channels; the category is not one
    assert_eq!(names(&s.text), ["general", "requests"]);
    // Staff is closed to everyone but the bot's own role, Hidden has no VIEW_CHANNEL, Private no CONNECT
    assert_eq!(names(&s.voice), ["Music", "Staff"]);
    // @everyone (id == the server's) and managed roles are left out
    assert_eq!(names(&s.roles), ["DJ"]);
}

fn base_guild() -> (Guild, Person) {
    let role = |id: &str, perms: u64| RoleInfo {
        id: id.into(),
        name: id.into(),
        perms,
        managed: false,
        position: 0,
    };
    let g = Guild {
        id: "g".into(),
        roles: HashMap::from([
            ("g".into(), role("g", (1 << 10) | (1 << 20))),
            ("r".into(), role("r", 0)),
            ("adm".into(), role("adm", 1 << 3)),
        ]),
        ..Guild::default()
    };
    let me = Person {
        id: "me".into(),
        name: "me".into(),
        avatar: None,
        bot: true,
        roles: vec!["r".into()],
    };
    (g, me)
}

fn voice(over: Vec<Overwrite>) -> Channel {
    Channel {
        id: "v".into(),
        name: "v".into(),
        kind: 2,
        position: 0,
        over,
    }
}

fn over(id: &str, member: bool, allow: u64, deny: u64) -> Overwrite {
    Overwrite {
        id: id.into(),
        member,
        allow,
        deny,
    }
}

#[test]
fn connect_permission() {
    let (g, mut me) = base_guild();
    assert!(can_connect(&g, &voice(vec![]), &me));
    // @everyone denied CONNECT, the bot's role allows it again
    let both = vec![over("g", false, 0, 1 << 20), over("r", false, 1 << 20, 0)];
    assert!(can_connect(&g, &voice(both), &me));
    // a member overwrite wins over the role's
    let member = vec![over("r", false, 1 << 20, 0), over("me", true, 0, 1 << 20)];
    assert!(!can_connect(&g, &voice(member), &me));
    // no VIEW_CHANNEL
    assert!(!can_connect(&g, &voice(vec![over("g", false, 0, 1 << 10)]), &me));
    // an administrator passes every overwrite
    me.roles.push("adm".into());
    assert!(can_connect(
        &g,
        &voice(vec![over("g", false, 0, (1 << 10) | (1 << 20))]),
        &me
    ));
}

#[test]
fn listeners_skip_bots() {
    // the bot itself and Dewi are in Music; only Dewi listens
    let l = cached().listeners("100", "301");
    assert_eq!(l.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["Dewi"]);
    assert!(cached().listeners("100", "302").is_empty());
}

#[test]
fn members_without_intent_are_voice_people() {
    let g = cached();
    let name = |v: Vec<BotMember>| v.into_iter().map(|m| m.name).collect::<Vec<_>>();
    assert_eq!(name(g.seen_members("100", "", false)), ["Dewi"]);
    assert_eq!(name(g.seen_members("100", "DEW", false)), ["Dewi"]);
    assert!(g.seen_members("100", "budi", false).is_empty());
    // with the intent the members seen count too, each once
    assert_eq!(name(g.seen_members("100", "", true)), ["Dewi", "Budi"]);
    assert_eq!(name(g.seen_members("100", "bud", true)), ["Budi"]);
}

// ---- the handler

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

struct Player(watch::Sender<NowPlaying>, Mutex<Vec<MediaCommand>>);
impl BotPlayer for Player {
    fn now(&self) -> NowPlaying {
        self.0.borrow().clone()
    }
    fn changes(&self) -> watch::Receiver<NowPlaying> {
        self.0.subscribe()
    }
    fn send(&self, c: MediaCommand) {
        self.1.lock().unwrap().push(c);
    }
    fn play_list(&self, _: Vec<Song>, _: usize, _: &str) {}
}

struct Lib;
impl BotLibrary for Lib {
    fn search(&self, q: String) -> BoxFut<Vec<Song>> {
        Box::pin(async move {
            if q == "boom" {
                panic!("boom");
            }
            vec![song(1)]
        })
    }
    fn playlists(&self) -> BoxFut<Vec<String>> {
        Box::pin(async { vec!["Saved songs".into(), "Gym".into(), "x".repeat(150)] })
    }
    fn playlist_songs(&self, _: String) -> BoxFut<Option<Vec<Song>>> {
        Box::pin(async { Some(vec![]) })
    }
}

#[derive(Default)]
struct Host {
    place: Mutex<Option<BotPlace>>,
    log: Mutex<Vec<String>>,
    join_error: Mutex<Option<String>>,
}

impl Host {
    fn at(&self, channel: &str, name: &str) {
        *self.place.lock().unwrap() = Some(BotPlace {
            server_id: "100".into(),
            server_name: "Kitchen".into(),
            channel_id: channel.into(),
            channel_name: name.into(),
        });
    }
    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
    fn note(&self, s: String) {
        self.log.lock().unwrap().push(s);
    }
}

impl VoiceHost for Host {
    fn place(&self) -> Option<BotPlace> {
        self.place.lock().unwrap().clone()
    }
    fn command_in(&self, channel: &str) {
        self.note(format!("command_in {channel}"));
    }
    fn join(&self, server: &str, channel: &str) -> BoxFut<Result<(), String>> {
        self.note(format!("join {server} {channel}"));
        let err = self.join_error.lock().unwrap().clone();
        if err.is_none() {
            self.at(channel, "Music");
        }
        Box::pin(async move { err.map_or(Ok(()), Err) })
    }
    fn leave(&self) -> BoxFut<()> {
        self.note("leave".into());
        *self.place.lock().unwrap() = None;
        Box::pin(async {})
    }
    fn left(&self) {
        self.note("left".into());
        *self.place.lock().unwrap() = None;
    }
    fn moved(&self, server: &str, channel: &str, name: &str) {
        self.note(format!("moved {server} {channel} {name}"));
        self.at(channel, name);
    }
    fn listeners(&self, n: u32) {
        self.note(format!("listeners {n}"));
    }
    fn reconnecting(&self, on: bool) {
        self.note(format!("reconnecting {on}"));
    }
    fn failed(&self, e: BotError) {
        self.note(format!("failed {e}"));
    }
}

struct World {
    gw: Arc<Gateway>,
    server: MockServer,
    host: Arc<Host>,
    rules: Arc<RulesStore>,
    player: Arc<Player>,
    _dir: tempfile::TempDir,
}

#[derive(Debug, Clone)]
struct Call {
    method: String,
    path: String,
    body: Value,
}

impl World {
    async fn calls(&self) -> Vec<Call> {
        self.server
            .received_requests()
            .await
            .unwrap()
            .into_iter()
            .map(|r| Call {
                method: r.method.to_string(),
                path: r.url.path().to_string(),
                body: serde_json::from_slice(&r.body).unwrap_or(Value::Null),
            })
            .collect()
    }

    /// Calls made after the setup, in order.
    async fn since(&self, n: usize) -> Vec<Call> {
        self.calls().await.split_off(n)
    }

    async fn run(&self, e: Event) -> Vec<Call> {
        let n = self.calls().await.len();
        self.gw.handle(e).await;
        self.since(n).await
    }
}

async fn world_with(owners_first: Option<u16>, every_ms: i64, stranger_too: bool) -> World {
    let server = MockServer::start().await;
    if let Some(code) = owners_first {
        Mock::given(path("/oauth2/applications/@me"))
            .respond_with(ResponseTemplate::new(code))
            .up_to_n_times(1)
            .mount(&server)
            .await;
    }
    Mock::given(path("/oauth2/applications/@me"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"owner": {"id": "900"}})))
        .mount(&server)
        .await;
    Mock::given(path("/guilds/200200/members/900"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({"code": 10007})))
        .mount(&server)
        .await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m1"})))
        .mount(&server)
        .await;
    let rest = Rest::new(reqwest::Client::new(), "tok", &server.uri());
    let dir = tempfile::tempdir().unwrap();
    let rules = Arc::new(RulesStore::open(dir.path().join("rules.json")));
    let player = Arc::new(Player(watch::channel(NowPlaying::default()).0, Mutex::new(vec![])));
    let host = Arc::new(Host::default());
    let guilds = Guilds::new();
    let owners = Arc::new(FoundOnce::new(every_ms));
    let (g1, g2, g3, h) = (guilds.clone(), guilds.clone(), owners.clone(), host.clone());
    let commands = Arc::new(Commands::new(
        player.clone(),
        Arc::new(Lib),
        rules.clone(),
        Arc::new(move || g3.cached().unwrap_or_default()),
        Arc::new(move |s| g1.channel_ids(s)),
        Arc::new(move |s, c| g2.voice_name(s, c)),
        Arc::new(move || h.place()),
        Arc::new(|m| m == "9001"),
    ));
    let keeper = Arc::new(CardKeeper::new(
        Arc::new(rest.clone()),
        player.clone(),
        Arc::new(|| None),
        Arc::new(|_| None),
        Duration::from_secs(60),
    ));
    let gw = Gateway::new(rest, commands, keeper, host.clone(), guilds, owners);
    let w = World {
        gw,
        server,
        host,
        rules,
        player,
        _dir: dir,
    };
    w.gw.handle(fev("ready")).await;
    if stranger_too {
        w.gw.handle(fev("guild_create_stranger")).await;
    }
    w.gw.handle(fev("guild_create")).await;
    w
}

async fn world() -> World {
    world_with(None, 30_000, false).await
}

fn dj(w: &World) {
    w.rules.set(
        "100",
        ServerRules {
            dj_roles: vec![Named {
                id: "401".into(),
                name: "DJ".into(),
            }],
            ..ServerRules::default()
        },
    );
}

fn command(name: &str, option: Option<&str>) -> Event {
    let mut v = fx("interaction_command");
    v["d"]["data"]["name"] = json!(name);
    v["d"]["data"]["options"] = option.map_or(json!([]), |o| json!([{"name": "song", "type": 3, "value": o}]));
    ev(&v)
}

fn button(id: &str) -> Event {
    let mut v = fx("interaction_button");
    v["d"]["data"]["custom_id"] = json!(id);
    ev(&v)
}

fn callbacks(c: &[Call]) -> Vec<&Call> {
    c.iter().filter(|c| c.path.ends_with("/callback")).collect()
}

fn kind(c: &Call) -> u64 {
    c.body["type"].as_u64().unwrap()
}

fn is_private(v: &Value) -> bool {
    v["flags"].as_u64().unwrap_or(0) & PRIVATE != 0
}

fn followups(c: &[Call]) -> Vec<&Call> {
    c.iter()
        .filter(|c| c.method == "POST" && c.path == "/webhooks/555/tok1")
        .collect()
}

fn deleted(c: &[Call]) -> bool {
    c.iter()
        .any(|c| c.method == "DELETE" && c.path == "/webhooks/555/tok1/messages/@original")
}

#[tokio::test]
async fn stranger_server_is_left() {
    let w = world_with(None, 30_000, true).await;
    let c = w.calls().await;
    assert!(
        c.iter()
            .any(|c| c.method == "DELETE" && c.path == "/users/@me/guilds/200200")
    );
    assert!(!w.gw.is_allowed("200200"));
    assert!(!c.iter().any(|c| c.path.contains("/guilds/200200/commands")));
}

#[tokio::test]
async fn owner_server_gets_commands() {
    let w = world().await;
    let c = w.calls().await;
    let puts = c
        .iter()
        .filter(|c| c.method == "PUT" && c.path == "/applications/555/guilds/100/commands")
        .count();
    assert_eq!(puts, 1);
    assert!(w.gw.is_allowed("100"));
    // the owner is the server's owner: no member lookup, and the bot stays
    assert!(!c.iter().any(|c| c.method == "DELETE"));
    // the page's server list is filled from the same event
    assert_eq!(w.gw.servers().borrow()[0].name, "Kitchen");
}

#[tokio::test]
async fn flood_is_refused_privately() {
    let w = world().await;
    for _ in 0..5 {
        w.run(command("skip", None)).await;
    }
    let c = w.run(command("skip", None)).await;
    let cb = callbacks(&c);
    assert_eq!(cb.len(), 1);
    assert_eq!(kind(cb[0]), 4);
    assert_eq!(cb[0].body["data"]["content"], "Slow down a little, then try again.");
    assert!(is_private(&cb[0].body["data"]));
}

#[tokio::test]
async fn unvetted_server_answer() {
    // the first owner lookup fails, so the server is not known yet; the next one works
    let w = world_with(Some(500), 0, false).await;
    assert!(!w.gw.is_allowed("100"));
    let c = w.run(command("play", Some("hujan"))).await;
    let cb = callbacks(&c);
    assert_eq!(cb[0].body["data"]["content"], "I only play in my owner's servers.");
    assert!(is_private(&cb[0].body["data"]));
    for _ in 0..50 {
        if w.gw.is_allowed("100") {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("a re-vet did not start");
}

#[tokio::test]
async fn command_flow_refusal() {
    let w = world().await;
    let c = w.run(command("skip", None)).await;
    let cb = callbacks(&c);
    assert_eq!((cb.len(), kind(cb[0])), (1, 4));
    assert_eq!(cb[0].body["data"]["content"], "You don't have permission to skip.");
    assert!(is_private(&cb[0].body["data"]));
    // a refused command doesn't move the card
    assert!(w.host.log().is_empty());
}

#[tokio::test]
async fn command_flow_text_and_join() {
    let w = world().await;
    // the bot isn't in voice: it joins Dewi's channel first, then the card is the public answer
    let c = w.run(command("play", Some("hujan"))).await;
    assert_eq!(w.host.log(), ["command_in 201", "join 100 301"]);
    assert_eq!(kind(callbacks(&c)[0]), 5);
    let f = followups(&c);
    assert_eq!(f.len(), 1);
    assert!(f[0].body["components"].is_array());
    assert!(!is_private(&f[0].body));

    // a plain public text
    let c = w.run(command("queue", None)).await;
    assert_eq!(followups(&c)[0].body["content"], "Nothing in the queue.");
    assert!(!deleted(&c));
}

#[tokio::test]
async fn command_flow_private_text_replaces_the_thinking_message() {
    let w = world().await;
    dj(&w);
    w.host.at("301", "Music");
    let c = w.run(command("playlist", Some("nope"))).await;
    // the command's option is called "name" for /playlist, "song" for /play; either way the first string counts
    let order = c.iter().map(|c| c.method.as_str()).collect::<Vec<_>>();
    assert_eq!(order, ["POST", "DELETE", "POST"]);
    let f = followups(&c);
    assert_eq!(f[0].body["content"], "No playlist called \"nope\".");
    assert!(is_private(&f[0].body));
}

#[tokio::test]
async fn command_flow_show_player() {
    let w = world().await;
    w.host.at("301", "Music");
    w.player.0.send_replace(NowPlaying {
        song: Some(song(1)),
        playing: true,
        wants_play: true,
        queue_len: 1,
        ..NowPlaying::default()
    });
    let c = w.run(command("nowplaying", None)).await;
    assert!(
        c.iter()
            .any(|c| c.method == "POST" && c.path == "/channels/201/messages")
    );
    assert!(deleted(&c));
    assert!(followups(&c).is_empty());
}

#[tokio::test]
async fn command_flow_cant_post() {
    let w = world().await;
    w.host.at("301", "Music");
    w.player.0.send_replace(NowPlaying {
        song: Some(song(1)),
        ..NowPlaying::default()
    });
    Mock::given(method("POST"))
        .and(path("/channels/201/messages"))
        .respond_with(ResponseTemplate::new(403))
        .with_priority(1)
        .mount(&w.server)
        .await;
    let c = w.run(command("nowplaying", None)).await;
    let f = followups(&c);
    assert_eq!(f[0].body["content"], "I can't post in this channel.");
    assert!(is_private(&f[0].body));
}

#[tokio::test]
async fn command_flow_join_failure_and_errors() {
    let w = world().await;
    *w.host.join_error.lock().unwrap() = Some(String::new());
    let c = w.run(command("play", Some("hujan"))).await;
    let f = followups(&c);
    assert_eq!(
        f[0].body["content"],
        "I couldn't join the voice channel: Discord refused."
    );
    assert!(is_private(&f[0].body));
    *w.host.join_error.lock().unwrap() = Some("Missing access.".into());
    let c = w.run(command("play", Some("hujan"))).await;
    assert_eq!(
        followups(&c)[0].body["content"],
        "I couldn't join the voice channel: Missing access."
    );

    // something inside the command broke
    let c = w.run(command("play", Some("boom"))).await;
    let f = followups(&c);
    assert_eq!(f[0].body["content"], "Something went wrong: boom");
    assert!(is_private(&f[0].body));
}

#[tokio::test]
async fn command_flow_bye_leaves_voice() {
    let w = world().await;
    dj(&w);
    w.host.at("301", "Music");
    let c = w.run(command("leave", None)).await;
    assert_eq!(w.host.log(), ["command_in 201", "leave"]);
    assert_eq!(followups(&c)[0].body["content"], "Bye.");
}

#[tokio::test]
async fn button_flow() {
    let w = world().await;
    dj(&w);
    w.host.at("301", "Music");

    // not ours
    assert!(w.run(button("other:x")).await.is_empty());

    // a private card
    let c = w.run(button("mb:queue")).await;
    let cb = callbacks(&c);
    assert_eq!(kind(cb[0]), 4);
    assert!(is_private(&cb[0].body["data"]));
    assert!(cb[0].body["data"]["components"].is_array());

    // a queue page edits the pressed message
    let c = w.run(button("mb:page:2")).await;
    assert_eq!(kind(callbacks(&c)[0]), 7);

    // pressed by a DJ: nothing to say, the player card shows it
    let c = w.run(button("mb:skip")).await;
    assert_eq!(kind(callbacks(&c)[0]), 6);
    assert_eq!(*w.player.1.lock().unwrap(), [MediaCommand::Next]);

    // text answers, private when it says why not
    let c = w.run(button("mb:nope")).await;
    let d = &callbacks(&c)[0].body["data"];
    assert_eq!(
        (kind(callbacks(&c)[0]), d["content"].as_str()),
        (4, Some("I don't know that one."))
    );
    assert!(is_private(d));

    // leaving
    let c = w.run(button("mb:leave")).await;
    assert_eq!(kind(callbacks(&c)[0]), 6);
    assert_eq!(w.host.log(), ["leave"]);
}

#[tokio::test]
async fn button_on_a_dead_card_is_private_text() {
    let w = world().await;
    let mut v = fx("interaction_button");
    v["d"]["message"]["id"] = json!("1");
    let c = w.run(ev(&v)).await;
    let d = &callbacks(&c)[0].body["data"];
    assert_eq!(d["content"], "This player has stopped.");
    assert!(is_private(d));
}

fn autocomplete(typed: &str) -> Event {
    let mut v = fx("interaction_autocomplete");
    v["d"]["data"]["options"][0]["value"] = json!(typed);
    ev(&v)
}

#[tokio::test]
async fn autocomplete_answers() {
    let w = world().await;
    // not a DJ: no suggestions
    let c = w.run(autocomplete("gy")).await;
    assert_eq!(kind(callbacks(&c)[0]), 8);
    assert_eq!(callbacks(&c)[0].body["data"]["choices"], json!([]));

    dj(&w);
    let c = w.run(autocomplete("gy")).await;
    assert_eq!(
        callbacks(&c)[0].body["data"]["choices"],
        json!([{"name": "Gym", "value": "Gym"}])
    );
    let c = w.run(autocomplete("xx")).await;
    let choices = &callbacks(&c)[0].body["data"]["choices"];
    assert_eq!(choices[0]["name"].as_str().unwrap().len(), 100);
    assert_eq!(choices[0]["value"].as_str().unwrap().len(), 100);

    // only /playlist has suggestions
    let mut v = fx("interaction_autocomplete");
    v["d"]["data"]["name"] = json!("play");
    assert!(w.run(ev(&v)).await.is_empty());
}

fn voice_state(user: &str, channel: Option<&str>) -> Event {
    let mut v = fx("voice_state_update");
    v["d"]["user_id"] = json!(user);
    v["d"]["channel_id"] = json!(channel);
    ev(&v)
}

#[tokio::test(start_paused = true)]
async fn voice_updates() {
    let w = world().await;
    w.host.at("301", "Music");

    // the bot was disconnected
    w.gw.handle(voice_state(BOT, None)).await;
    assert_eq!(w.host.log(), ["left"]);

    // dragged to Staff: moved; nobody is there, so the 30 s clock starts
    w.host.at("301", "Music");
    w.gw.handle(voice_state(BOT, Some("302"))).await;
    assert_eq!(w.host.log()[1..], ["moved 100 302 Staff", "listeners 0"]);
    w.gw.handle(voice_state("901", Some("302"))).await;
    assert_eq!(w.host.log().last().unwrap(), "listeners 1");
    tokio::time::sleep(Duration::from_secs(40)).await;
    assert!(!w.host.log().contains(&"leave".to_string()));

    // the last listener goes: gone after 30 s, not before
    w.gw.handle(voice_state("901", None)).await;
    assert_eq!(w.host.log().last().unwrap(), "listeners 0");
    tokio::time::sleep(Duration::from_secs(29)).await;
    assert!(!w.host.log().contains(&"leave".to_string()));
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(w.host.log().last().unwrap(), "leave");
}

#[tokio::test(start_paused = true)]
async fn someone_coming_back_cancels_the_leave() {
    let w = world().await;
    w.host.at("301", "Music");
    w.gw.handle(voice_state("901", None)).await;
    tokio::time::sleep(Duration::from_secs(20)).await;
    w.gw.handle(voice_state("901", Some("301"))).await;
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(w.host.log(), ["listeners 0", "listeners 1"]);
}

#[tokio::test]
async fn other_servers_voice_is_not_ours() {
    let w = world().await;
    w.host.at("301", "Music");
    let mut v = fx("voice_state_update");
    v["d"]["guild_id"] = json!("999");
    w.gw.handle(ev(&v)).await;
    assert!(w.host.log().is_empty());
}

#[tokio::test]
async fn session_events_tell_the_host() {
    let w = world().await;
    w.gw.handle(Event::GatewayClose(None)).await;
    w.gw.handle(Event::Resumed).await;
    assert_eq!(w.host.log(), ["reconnecting true", "reconnecting false"]);
}

#[tokio::test]
async fn members_without_the_intent_search_the_cache() {
    let w = world().await;
    let found = w.gw.members("100", "dew").await;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "Dewi");
    // the server was created when nobody was calling a search endpoint
    assert!(!w.calls().await.iter().any(|c| c.path.contains("/members/search")));
}
