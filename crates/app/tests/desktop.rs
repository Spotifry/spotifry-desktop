use app::testkit::{harness, song};
use app::{Dialog, Effect, Msg, WindowOp, desktop};
use desktop::player_command;
use model::{QueueSong, RepeatMode};
use platform::{DesktopEvent, MediaCommand};

fn event(e: DesktopEvent) -> Msg {
    Msg::Desktop(desktop::Msg::Event(e))
}

#[test]
fn raise_event_raises() {
    let got = harness()
        .send(event(DesktopEvent::Raise { activation_token: None }))
        .to_vec();
    assert_eq!(got, [Effect::Window(WindowOp::Raise)]);
}

#[test]
fn quit_event_quits() {
    assert_eq!(harness().send(event(DesktopEvent::Quit)), &[Effect::Quit]);
}

#[test]
fn media_key_reaches_player() {
    let got = harness().send(event(DesktopEvent::Player(MediaCommand::Next))).to_vec();
    assert_eq!(got, [Effect::Player(audio::Command::Next)]);
}

#[test]
fn every_media_command_maps() {
    use MediaCommand as M;
    use audio::Command as C;
    assert_eq!(player_command(M::Toggle), C::Toggle);
    assert_eq!(player_command(M::Pause), C::Pause);
    assert_eq!(player_command(M::Resume), C::Resume);
    assert_eq!(player_command(M::Next), C::Next);
    assert_eq!(player_command(M::Previous), C::Previous);
    assert_eq!(player_command(M::Seek(30_000)), C::Seek(30_000));
    assert_eq!(player_command(M::SetVolume(0.5)), C::SetVolume(0.5));
    assert_eq!(
        player_command(M::SetRepeat(RepeatMode::One)),
        C::SetRepeat(RepeatMode::One)
    );
    assert_eq!(player_command(M::SetShuffle(true)), C::SetShuffle(true));
    let q = vec![QueueSong::from(song("a"))];
    assert_eq!(player_command(M::PlayNext(vec![song("a")])), C::PlayNext(q.clone()));
    assert_eq!(player_command(M::AddToQueue(vec![song("a")])), C::AddToQueue(q));
}

#[test]
fn open_args_raise_and_open() {
    let mut h = harness();
    let got = h
        .send(event(DesktopEvent::Open(vec![
            "/m/a.flac".into(),
            "https://example.com/playlist".into(),
            "/m/notes.txt".into(),
        ])))
        .to_vec();
    assert_eq!(got.len(), 3);
    assert_eq!(got[0], Effect::Window(WindowOp::Raise));
    let Effect::Player(audio::Command::PlayList {
        songs,
        start: 0,
        from: None,
    }) = &got[1]
    else {
        panic!("not a play: {:?}", got[1])
    };
    assert_eq!(songs[0].song.id.0, "local:/m/a.flac");
    assert_eq!(songs[0].song.title, "a");
    assert_eq!(songs[0].song.artist, "");
    assert_eq!(got[2], Effect::Dialog(Dialog::Import));
    assert_eq!(
        h.state.desktop.pending_link.as_deref(),
        Some("https://example.com/playlist")
    );
}

fn queue(ids: &[&str]) -> Vec<model::Song> {
    ids.iter().map(|i| song(i)).collect()
}

#[test]
fn close_without_tray_quits() {
    let mut h = harness();
    h.state.data.settings.keep_in_tray = true;
    h.state.desktop.tray_on = false;
    assert!(!desktop::close_to_tray(&h.state));
}

#[test]
fn close_with_tray_hides() {
    let mut h = harness();
    h.state.data.settings.keep_in_tray = true;
    h.state.desktop.tray_on = true;
    assert!(desktop::close_to_tray(&h.state));
    h.state.data.settings.keep_in_tray = false;
    assert!(!desktop::close_to_tray(&h.state));
}

#[test]
fn now_playing_mapping() {
    let mut p = model::PlayerState {
        queue: queue(&["a", "b", "c", "d"]),
        index: 1,
        ..Default::default()
    };
    p.song = Some(p.queue[1].clone());
    let mut d = audio::PlayerDetail {
        wants_play: true,
        failed: true,
        ..Default::default()
    };
    let n = desktop::now_playing(&p, &d, 1234);
    assert_eq!(n.song.as_ref().map(|s| s.id.0.as_str()), Some("b"));
    let ids = |n: &platform::NowPlaying| n.up_next.iter().map(|s| s.id.0.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&n), ["c", "d"]);
    assert!((n.wants_play, n.failed, n.queue_len, n.position_ms) == (true, true, 4, 1234));
    d.order = Some(vec![1, 3, 0, 2]);
    assert_eq!(ids(&desktop::now_playing(&p, &d, 0)), ["d", "a", "c"]);
}

#[test]
fn tray_follows_setting() {
    let mut h = harness();
    assert!(!desktop::tray_wanted(&h.state, true));
    h.state.data.settings.keep_in_tray = true;
    assert!(desktop::tray_wanted(&h.state, true));
    assert!(!desktop::tray_wanted(&h.state, false));
    h.send(Msg::Desktop(desktop::Msg::TrayOn(true)));
    assert!(h.state.desktop.tray_on);
    h.state.data.settings.keep_in_tray = false;
    assert!(!desktop::tray_wanted(&h.state, true));
    h.send(Msg::Desktop(desktop::Msg::TrayOn(false)));
    assert!(!desktop::close_to_tray(&h.state));
}

mod bot {
    use super::*;
    use app::desktop::bot_wiring::{AppBotLibrary, BotHooks, spawn_bot_tasks};
    use platform::bot::{BotLibrary, BotStatus};
    use platform::fake::FakeBot;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::watch;

    fn status(s: BotStatus) -> Msg {
        Msg::Desktop(desktop::Msg::BotStatus(s))
    }

    async fn until(mut f: impl FnMut() -> bool) {
        for _ in 0..200 {
            if f() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("did not happen");
    }

    fn hooks(bot: &Arc<FakeBot>, store: &store::Store) -> BotHooks {
        let (b1, b2, s) = (bot.clone(), bot.clone(), store.settings.clone());
        BotHooks {
            start: Box::new(move || b1.start()),
            stop: Box::new(move || b2.stop()),
            failed: Box::new(move || s.set_discord_bot(false)),
            shown: Box::new(|_| {}),
        }
    }

    #[test]
    fn channel_shows_while_in_voice() {
        let mut h = harness();
        h.send(status(BotStatus::InVoice {
            name: "Bot".into(),
            channel: "Jam".into(),
            listeners: 2,
        }));
        assert_eq!(desktop::discord_channel(&h.state), Some("Jam".into()));
        h.send(status(BotStatus::Online { name: "Bot".into() }));
        assert_eq!(desktop::discord_channel(&h.state), None);
    }

    #[tokio::test]
    async fn switch_starts_and_stops() {
        let (bot, store) = (Arc::new(FakeBot::new()), store::Store::in_memory());
        let (tx, rx) = watch::channel(true);
        spawn_bot_tasks(
            &tokio::runtime::Handle::current(),
            rx,
            bot.status(),
            hooks(&bot, &store),
        );
        let st = bot.status();
        until(|| matches!(*st.borrow(), BotStatus::Online { .. })).await;
        tx.send_replace(false);
        until(|| *st.borrow() == BotStatus::Off).await;
    }

    #[tokio::test]
    async fn failed_start_turns_switch_off() {
        let (bot, store) = (Arc::new(FakeBot::new()), store::Store::in_memory());
        store.settings.set_discord_bot(true);
        let (tx, rx) = watch::channel(true);
        spawn_bot_tasks(
            &tokio::runtime::Handle::current(),
            rx,
            bot.status(),
            hooks(&bot, &store),
        );
        until(|| matches!(*bot.status().borrow(), BotStatus::Online { .. })).await;
        bot.set_status(BotStatus::Failed("The token is wrong, paste it again.".into()));
        until(|| !store.settings.discord_bot()).await;
        tx.send_replace(false);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(
            *bot.status().borrow(),
            BotStatus::Failed("The token is wrong, paste it again.".into())
        );
    }

    #[tokio::test]
    async fn library_for_the_bot() {
        let store = store::Store::in_memory();
        let lib = AppBotLibrary {
            catalog: Arc::new(sources::FakeSources::sample()),
            db: store.db.clone(),
        };
        for (id, at) in [("a", 1), ("b", 2)] {
            store.db.upsert_song(&song(id)).unwrap();
            store
                .db
                .mark_saved(id, std::path::Path::new("/m/x.mp3"), None, at)
                .unwrap();
        }
        let id = store.db.create_playlist("Road trip", 1).unwrap();
        store.db.add_to_playlist(id, "a", 1).unwrap();
        let saved = lib.playlist_songs("saved songs".into()).await.unwrap();
        assert_eq!(saved.iter().map(|s| s.id.0.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        assert_eq!(lib.playlists().await, ["Saved songs", "Road trip"]);
        let got = lib.playlist_songs("road trip".into()).await.unwrap();
        assert_eq!(got.len(), 1);
        assert!(lib.playlist_songs("nope".into()).await.is_none());
        assert!(!lib.search("frank".into()).await.is_empty());
    }

    #[test]
    fn in_discord_uses_speakers_set() {
        let mut h = harness();
        h.state.data.output = Some(audio::SoundOutput {
            headphones: true,
            name: "Buds".into(),
            bluetooth: true,
            spec: None,
            server: None,
        });
        assert_eq!(desktop::sound_set(&h.state, true), Some(audio::SoundSet::Headphones));
        h.send(status(BotStatus::InVoice {
            name: "Bot".into(),
            channel: "Jam".into(),
            listeners: 1,
        }));
        assert_eq!(desktop::sound_set(&h.state, true), Some(audio::SoundSet::Speaker));
        assert_eq!(desktop::sound_set(&h.state, false), None);
    }
}

mod updates {
    use super::*;
    use platform::updates::{Release, ReleaseList, UpdateAction, UpdateView};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    const DAY: i64 = 86_400_000;

    fn now() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64
    }

    /// Starts the updater with `checked` saved; answers how many times GitHub was asked, and the saved value after a wait.
    fn run(checked: i64) -> (usize, i64) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let (services, _inbox) = app::testkit::fake_services(rt.handle());
        services.store.settings.set_update_checked(checked);
        let asked = Arc::new(AtomicUsize::new(0));
        let a = asked.clone();
        let list: ReleaseList = Arc::new(move || {
            a.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Ok("[]".to_string()) })
        });
        let _u = desktop::start_updates(&services, list, now());
        std::thread::sleep(Duration::from_millis(400));
        (asked.load(Ordering::SeqCst), services.store.settings.update_checked())
    }

    #[test]
    fn two_days_old_asks_and_saves() {
        let before = now() - 2 * DAY;
        let (asked, saved) = run(before);
        assert_eq!(asked, 1);
        assert!(saved > before + DAY);
    }

    #[test]
    fn an_hour_old_does_not_ask() {
        let before = now() - 3_600_000;
        assert_eq!(run(before), (0, before));
    }

    fn release() -> Release {
        Release {
            version: "9.9.9".into(),
            page: "p".into(),
            file: "f".into(),
            size: 1,
            sha256: None,
        }
    }

    fn with(action: UpdateAction, line: &str, available: bool) -> app::AppState {
        let mut s = app::testkit::fake_state();
        s.desktop.update = Some(UpdateView {
            line: line.into(),
            action,
        });
        s.desktop.update_available = available.then(release);
        s
    }

    #[test]
    fn pill_words() {
        let label = |a, l, av| desktop::pill_label(&with(a, l, av));
        assert_eq!(
            label(UpdateAction::Update, "Version 1 · 9.9.9 is out", true).as_deref(),
            Some("Update")
        );
        assert_eq!(label(UpdateAction::Install, "x", true).as_deref(), Some("Install"));
        assert_eq!(label(UpdateAction::Restart, "x", true).as_deref(), Some("Restart"));
        assert_eq!(
            label(UpdateAction::Nothing, "Version 1 · Downloading 40%", true).as_deref(),
            Some("Downloading 40%")
        );
        assert_eq!(label(UpdateAction::Nothing, "Version 1 · Checking…", false), None);
        assert_eq!(
            label(UpdateAction::CheckNow, "Version 1 · Not checked yet", false),
            None
        );
        assert_eq!(desktop::pill_label(&app::testkit::fake_state()), None);
    }

    #[test]
    fn pressing() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let _g = rt.enter();
        let u = platform::fake::fake_updates(None);
        let press = |a, av| desktop::press_update(&with(a, "x", av), &u);
        // finish() has nothing ready here, so it starts nothing
        assert_eq!(press(UpdateAction::Restart, true), Some(Effect::Quit));
        assert_eq!(press(UpdateAction::Install, true), Some(Effect::Quit));
        assert_eq!(press(UpdateAction::Nothing, true), None);
        assert_eq!(press(UpdateAction::Update, true), None);
        assert_eq!(press(UpdateAction::Update, false), None);
    }

    #[test]
    fn update_message_lands_in_state() {
        let mut h = harness();
        let v = UpdateView {
            line: "l".into(),
            action: UpdateAction::Update,
        };
        h.send(Msg::Desktop(desktop::Msg::Update(v.clone(), Some(release()))));
        assert_eq!(h.state.desktop.update, Some(v));
        assert_eq!(h.state.desktop.update_available, Some(release()));
    }
}

#[test]
fn links_from_tests_are_only_recorded() {
    let url = "https://example.com/links-from-tests";
    app::testkit::with_fake_cx(|cx| cx.open_url(url));
    assert!(platform::fake::opened().iter().any(|u| u == url));
}
