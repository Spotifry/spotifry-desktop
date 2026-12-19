use platform::bot::*;
use std::collections::HashSet;

fn set(ids: &[&str]) -> HashSet<String> {
    ids.iter().map(|s| s.to_string()).collect()
}
fn n(id: &str, name: &str) -> Named {
    Named {
        id: id.into(),
        name: name.into(),
    }
}
const TOKEN: &str = "MTU3NjI3NzIzNjk3MTk5OTM0Mw.x.y";

#[test]
fn tokens_cleaned() {
    assert_eq!(clean_token("  Bot MTU3.Gz.Qc \n"), "MTU3.Gz.Qc");
    assert_eq!(clean_token("bot MTU3.Gz\n.Qc"), "MTU3.Gz.Qc");
    assert_eq!(clean_token("botanical.x.y"), "botanical.x.y");
}

#[test]
fn bot_id() {
    assert_eq!(bot_id_of(TOKEN).as_deref(), Some("1576277236971999343"));
    assert_eq!(bot_id_of("garbage"), None);
    assert_eq!(bot_id_of(""), None);
}

#[test]
fn invite() {
    assert_eq!(
        invite_link(TOKEN).unwrap(),
        "https://discord.com/oauth2/authorize?client_id=1576277236971999343&permissions=3145728&integration_type=0&scope=bot+applications.commands"
    );
}

#[test]
fn token_file() {
    let d = tempfile::tempdir().unwrap();
    let d = d.path();
    let s = TokenStore::open(d.join("discord-bot.token"));
    assert_eq!(s.read(), None);
    s.write(" Bot a.b.c ").unwrap();
    assert_eq!(s.read().as_deref(), Some("a.b.c"));
    s.clear();
    assert!(!d.join("discord-bot.token").exists());
}

#[cfg(unix)]
#[test]
fn token_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("t");
    TokenStore::open(f.clone()).write("a.b.c").unwrap();
    assert_eq!(std::fs::metadata(f).unwrap().permissions().mode() & 0o777, 0o600);
}

fn rules() -> ServerRules {
    ServerRules {
        dj_roles: vec![n("r1", "DJ")],
        dj_people: vec![],
        only_channels: Some(vec![n("c1", "music")]),
    }
}

#[test]
fn rules_round_trip_and_defaults() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("rules.json");
    let s = RulesStore::open(f.clone());
    assert_eq!(s.changes(), 0);
    s.set("a", rules());
    assert_eq!(s.changes(), 1);
    assert_eq!(RulesStore::open(f.clone()).get("a"), rules());
    s.set("a", ServerRules::default());
    assert_eq!(s.changes(), 2);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "{}");
    std::fs::write(&f, "{broken").unwrap();
    assert_eq!(RulesStore::open(f).get("a"), ServerRules::default());
}

#[test]
fn file_format() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("rules.json");
    let s = RulesStore::open(f.clone());
    s.set("a", rules());
    assert_eq!(
        std::fs::read_to_string(&f).unwrap(),
        r#"{"a":{"roles":[{"id":"r1","name":"DJ"}],"people":[],"channels":[{"id":"c1","name":"music"}]}}"#
    );
    s.set(
        "a",
        ServerRules {
            only_channels: None,
            ..rules()
        },
    );
    assert_eq!(
        std::fs::read_to_string(&f).unwrap(),
        r#"{"a":{"roles":[{"id":"r1","name":"DJ"}],"people":[]}}"#
    );
}

#[test]
fn dj() {
    let r = ServerRules {
        dj_roles: vec![n("r1", "DJ")],
        dj_people: vec![n("u2", "Bo")],
        only_channels: None,
    };
    let owners = set(&["o"]);
    assert!(r.is_dj("o", &set(&[]), &owners));
    assert!(r.is_dj("u1", &set(&["r1"]), &owners));
    assert!(r.is_dj("u2", &set(&[]), &owners));
    assert!(!r.is_dj("u9", &set(&["r7"]), &owners));
    assert!(!r.is_dj("", &set(&["r1"]), &set(&[""])));
}

#[test]
fn answers_in() {
    let mut r = ServerRules::default();
    assert!(r.answers_in("x", &set(&["c1"])));
    r.only_channels = Some(vec![]);
    assert!(r.answers_in("x", &set(&["c1"])));
    r.only_channels = Some(vec![n("c1", "music")]);
    assert!(r.answers_in("x", &set(&[])));
    assert!(!r.answers_in("x", &set(&["c1"])));
    assert!(r.answers_in("c1", &set(&["c1"])));
}

#[test]
fn status_words() {
    assert_eq!(BotStatus::Starting.text(), "Starting…");
    assert_eq!(
        BotStatus::InVoice {
            name: "Fry".into(),
            channel: "Jam".into(),
            listeners: 2
        }
        .text(),
        "Online as Fry · in Jam · 2 listening"
    );
}

#[test]
fn failure_words() {
    assert_eq!(
        failure_text(&BotError::InvalidToken),
        "The token is wrong, paste it again."
    );
    assert_eq!(failure_text(&BotError::Network), "No internet.");
    assert_eq!(
        failure_text(&BotError::Voice("x".into())),
        "Discord refused the voice connection."
    );
    assert_eq!(failure_text(&BotError::Other("x".into())), "The bot couldn't start: x");
}
