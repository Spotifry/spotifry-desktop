use platform::bot::rest::{Rest, commands_json};
use platform::bot::{Card, ChatOut};
use serde_json::{Value, json};
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn fx(name: &str) -> Value {
    let p = format!("{}/tests/fixtures/discord/{name}.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn card() -> Card {
    Card {
        thumbnail: None,
        lines: vec!["hi".into()],
        buttons: vec![],
    }
}

fn reply(status: u16, body: Value) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(body)
}

async fn setup() -> (MockServer, Rest) {
    let s = MockServer::start().await;
    let r = Rest::new(reqwest::Client::new(), "tok", &s.uri());
    (s, r)
}

#[tokio::test]
async fn me_reads_the_bot() {
    let (s, r) = setup().await;
    Mock::given(path("/users/@me"))
        .respond_with(reply(200, fx("me")))
        .mount(&s)
        .await;
    assert_eq!(r.me().await.unwrap().name, "spotifry-test");
}

#[tokio::test]
async fn owners_from_team_or_owner() {
    let (s, r) = setup().await;
    let team = Mock::given(path("/oauth2/applications/@me"))
        .respond_with(reply(200, fx("app_team")))
        .mount_as_scoped(&s)
        .await;
    assert_eq!(r.owners().await.unwrap(), ["u1", "u2"].map(String::from).into());
    drop(team);
    Mock::given(path("/oauth2/applications/@me"))
        .respond_with(reply(200, fx("app_owner")))
        .mount(&s)
        .await;
    assert_eq!(r.owners().await.unwrap(), ["o1"].map(String::from).into());
}

#[tokio::test]
async fn member_answers() {
    let (s, r) = setup().await;
    Mock::given(path("/guilds/g/members/in"))
        .respond_with(reply(200, json!({})))
        .mount(&s)
        .await;
    Mock::given(path("/guilds/g/members/gone"))
        .respond_with(reply(404, fx("member_404_unknown_member")))
        .mount(&s)
        .await;
    Mock::given(path("/guilds/g/members/user_gone"))
        .respond_with(reply(404, json!({"code": 10013})))
        .mount(&s)
        .await;
    Mock::given(path("/guilds/g/members/broken"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&s)
        .await;
    assert_eq!(r.member("g", "in").await.unwrap(), Some(true));
    assert_eq!(r.member("g", "gone").await.unwrap(), Some(false));
    assert_eq!(r.member("g", "user_gone").await.unwrap(), Some(false));
    assert_eq!(r.member("g", "broken").await.unwrap(), None);
}

#[tokio::test]
async fn post_returns_the_message_id() {
    let (s, r) = setup().await;
    Mock::given(method("POST"))
        .and(path("/channels/c/messages"))
        .respond_with(reply(200, fx("message_created")))
        .mount(&s)
        .await;
    let out: &dyn ChatOut = &r;
    assert_eq!(out.post("c", &card()).await.unwrap(), "222222222222222222");
}

#[tokio::test]
async fn edit_of_a_deleted_message_is_false() {
    let (s, r) = setup().await;
    Mock::given(path("/channels/c/messages/m1"))
        .respond_with(reply(404, json!({"code": 10008})))
        .mount(&s)
        .await;
    Mock::given(path("/channels/c/messages/m2"))
        .respond_with(reply(404, json!({"code": 10003})))
        .mount(&s)
        .await;
    Mock::given(path("/channels/c/messages/m3"))
        .respond_with(reply(200, json!({})))
        .mount(&s)
        .await;
    assert!(!r.edit("c", "m1", &card()).await.unwrap());
    assert!(!r.edit("c", "m2", &card()).await.unwrap());
    assert!(r.edit("c", "m3", &card()).await.unwrap());
}

#[tokio::test]
async fn waits_on_429_then_retries() {
    let (s, r) = setup().await;
    Mock::given(path("/users/@me"))
        .respond_with(reply(429, fx("rate_limited")))
        .up_to_n_times(1)
        .mount(&s)
        .await;
    Mock::given(path("/users/@me"))
        .respond_with(reply(200, fx("me")))
        .mount(&s)
        .await;
    assert!(r.me().await.is_ok());
}

#[tokio::test]
async fn commands_body() {
    let (s, r) = setup().await;
    Mock::given(method("PUT"))
        .and(path("/applications/a/guilds/g/commands"))
        .and(body_json(commands_json()))
        .respond_with(reply(200, json!([])))
        .expect(1)
        .mount(&s)
        .await;
    r.register_commands("a", "g").await.unwrap();
    let c = commands_json();
    assert_eq!(c.as_array().unwrap().len(), 8);
    assert_eq!(c[1]["options"][0]["autocomplete"], true);
}

#[tokio::test]
async fn every_request_carries_bot_auth() {
    let (s, r) = setup().await;
    let ua = format!(
        "DiscordBot ({}, {})",
        platform::links::REPO_PAGE,
        env!("CARGO_PKG_VERSION")
    );
    Mock::given(path("/users/@me"))
        .and(header("Authorization", "Bot tok"))
        // `header` splits values on commas, and the agent has one
        .and(move |req: &wiremock::Request| req.headers.get("user-agent").is_some_and(|v| v.to_str().unwrap() == ua))
        .respond_with(reply(200, fx("me")))
        .expect(1)
        .mount(&s)
        .await;
    r.me().await.unwrap();
}

#[tokio::test]
async fn interactions_and_members() {
    let (s, r) = setup().await;
    Mock::given(method("POST"))
        .and(path("/interactions/i/t/callback"))
        .and(body_json(
            json!({"type": 4, "data": {"content": "x", "allowed_mentions": {"parse": []}}}),
        ))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/webhooks/a/t/messages/@original"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(path("/guilds/g/members/search"))
        .respond_with(reply(
            200,
            json!([{"nick": "Nick", "user": {"id": "7", "username": "u", "avatar": "h"}}]),
        ))
        .mount(&s)
        .await;
    r.interaction_reply("i", "t", json!({"type": 4, "data": {"content": "x"}}))
        .await
        .unwrap();
    r.delete_original("a", "t").await.unwrap();
    let m = r.search_members("g", "ni ck", 25).await.unwrap();
    assert_eq!((m[0].id.as_str(), m[0].name.as_str()), ("7", "Nick"));
}
