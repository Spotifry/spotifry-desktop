#![cfg(feature = "fake")]
use platform::bot::{BotServer, BotStatus, Named};
use platform::fake::{FakeBot, FakeDesktop, fake_updates};
use platform::updates::{Release, UpdateAction};
use platform::{DesktopEvent, MediaCommand, NowPlaying};

#[tokio::test]
async fn desktop_delivers_pressed_events_and_records_published() {
    let (fake, mut rx) = FakeDesktop::new();
    fake.press(DesktopEvent::Player(MediaCommand::Next));
    assert_eq!(rx.recv().await, Some(DesktopEvent::Player(MediaCommand::Next)));
    fake.publish(&NowPlaying::default());
    assert_eq!(fake.published().len(), 1);
}

#[tokio::test]
async fn bot_start_goes_online_and_joins_a_known_channel() {
    let bot = FakeBot::new();
    assert_eq!(*bot.status().borrow(), BotStatus::Off);
    bot.start();
    assert_eq!(
        *bot.status().borrow(),
        BotStatus::Online {
            name: "Test bot".into()
        }
    );
    let n = |id: &str| Named {
        id: id.into(),
        name: id.into(),
    };
    bot.set_servers(vec![BotServer {
        id: "s".into(),
        name: "S".into(),
        text: vec![],
        voice: vec![n("v")],
        roles: vec![],
    }]);
    assert!(bot.join_quietly("s", "v").await.is_none());
    assert!(*bot.in_voice().borrow());
    assert!(bot.join_quietly("s", "nope").await.is_some());
    bot.leave_voice().await;
    assert!(!*bot.in_voice().borrow());
    bot.tokens().write("abc").unwrap();
    assert_eq!(bot.tokens().read().as_deref(), Some("abc"));
    bot.stop();
    assert_eq!(*bot.status().borrow(), BotStatus::Off);
}

#[tokio::test]
async fn fake_updates_find_the_release() {
    let r = Release {
        version: "9.9.9".into(),
        page: "p".into(),
        file: "f".into(),
        size: 1,
        sha256: None,
    };
    let u = fake_updates(Some(r.clone()));
    assert_eq!(u.view().action, UpdateAction::CheckNow);
    u.check();
    let mut rx = u.available();
    rx.wait_for(|a| a.is_some()).await.unwrap();
    assert_eq!(u.view().action, UpdateAction::Update);
    assert_eq!(rx.borrow().as_ref(), Some(&r));
}
