use app::pages::music_bot::{joinable, names, remove_token, save_token, setup_step};
use platform::bot::{BotServer, Named, ServerRules, TokenStore};

fn s<const N: usize>(a: [&str; N]) -> Vec<String> {
    a.iter().map(|x| x.to_string()).collect()
}

fn n(id: &str) -> Named {
    Named {
        id: id.into(),
        name: id.into(),
    }
}

fn server() -> BotServer {
    BotServer {
        id: "g".into(),
        name: "G".into(),
        text: vec![n("t1")],
        voice: vec![n("v1"), n("v2")],
        roles: vec![],
    }
}

#[test]
fn listener_names() {
    assert_eq!(names(&[]), "Nobody listening");
    assert_eq!(names(&s(["Ali"])), "Ali");
    assert_eq!(names(&s(["Ali", "Rina"])), "Ali and Rina");
    assert_eq!(names(&s(["Ali", "Rina", "Dimas"])), "Ali, Rina and Dimas");
    assert_eq!(names(&s(["Ali", "Rina", "Dimas", "Eka", "Fe"])), "Ali, Rina and 3 more");
}

#[test]
fn joinable_channels() {
    let sv = server();
    let ids = |r: &ServerRules| joinable(&sv, r).into_iter().map(|c| c.id).collect::<Vec<_>>();
    assert_eq!(ids(&ServerRules::default()), ["v1", "v2"]);
    let only = |c: Vec<Named>| ServerRules {
        only_channels: Some(c),
        ..Default::default()
    };
    assert_eq!(ids(&only(vec![n("v2"), n("t1")])), ["v2"]);
    assert_eq!(ids(&only(vec![n("t1")])), ["v1", "v2"]);
    assert_eq!(ids(&only(vec![])), ["v1", "v2"]);
}

#[test]
fn setup_steps() {
    assert_eq!(setup_step(""), 1);
    assert_eq!(setup_step("abc"), 2);
}

fn tokens() -> (tempfile::TempDir, TokenStore) {
    let d = tempfile::tempdir().unwrap();
    let t = TokenStore::open(d.path().join("t"));
    (d, t)
}

#[test]
fn save_token_clears_paste() {
    let (_d, t) = tokens();
    let mut paste = "   ".to_string();
    assert!(!save_token(&t, &mut paste));
    assert_eq!(t.read(), None);
    paste = "abc.def".into();
    assert!(save_token(&t, &mut paste));
    assert_eq!(t.read().as_deref(), Some("abc.def"));
    assert!(paste.is_empty());
}

#[test]
fn remove_token_turns_bot_off() {
    let (_d, t) = tokens();
    let store = store::Store::in_memory();
    t.write("abc").unwrap();
    store.settings.set_discord_bot(true);
    remove_token(&t, &store.settings);
    assert_eq!(t.read(), None);
    assert!(!store.settings.discord_bot());
}
