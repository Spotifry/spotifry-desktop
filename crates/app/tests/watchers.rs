use app::testkit::{fake_services, fake_state, song};
use app::{DataMsg, Msg, UserEvent, spawn_watchers, update};
use std::collections::HashSet;
use std::time::Duration;

#[test]
fn watchers_mirror_the_other_lanes() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (s, mut inbox) = fake_services(rt.handle());
    let _in_rt = rt.enter();
    spawn_watchers(&s);

    let saved = song("saved-1");
    s.store.db.upsert_song(&saved).unwrap();
    s.store
        .db
        .mark_saved("saved-1", std::path::Path::new("/tmp/x.opus"), None, 1)
        .unwrap();
    s.bulk.start(vec![song("b1")], &HashSet::new(), false, true);

    let mut state = fake_state();
    let (mut player, mut detail, mut got_saved, mut batch) = (false, false, false, false);
    rt.block_on(async {
        let end = tokio::time::Instant::now() + Duration::from_secs(5);
        while !(player && detail && got_saved && batch) {
            let late = tokio::time::Instant::now() >= end;
            let got = tokio::time::timeout_at(end, inbox.recv()).await;
            let (false, Ok(Some(ev))) = (late, got) else {
                panic!(
                    "watchers did not deliver in time: player {player} detail {detail} saved {got_saved} batch {batch}"
                );
            };
            let UserEvent::Msg(m) = ev else { continue };
            if let Msg::Data(d) = &m {
                match d {
                    DataMsg::Player(p) => player |= !p.queue.is_empty(),
                    DataMsg::Detail(_) => detail = true,
                    DataMsg::Saved(v) => got_saved |= v.iter().any(|x| x.id == saved.id),
                    DataMsg::BatchDone(_) => batch = true,
                    _ => {}
                }
            }
            update(&mut state, m);
        }
    });
    assert!(!state.player.queue.is_empty());
    assert!(state.data.saved_ids.contains(&saved.id));
    assert!(state.data.batch_done.is_some());
    drop(s);
    rt.shutdown_background();
}

#[test]
fn shown_song_falls_back_to_the_last_played() {
    let mut state = fake_state();
    assert!(state.shown_song().is_none());
    state.data.recent = vec![song("r")];
    let (s, p) = state.shown_song().unwrap();
    assert_eq!(s.id.0, "r");
    assert!(!p.playing);
    assert_eq!(p.duration_ms, 180_000);
    match state.play_shown_cmd() {
        Some(audio::Command::PlayList { songs, from, .. }) => {
            assert_eq!(songs.len(), 1);
            assert_eq!(from.as_deref(), Some("Home"));
        }
        _ => panic!("expected PlayList"),
    }
}

#[test]
fn every_watch_posts_its_first_value_and_position_is_throttled() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (s, mut inbox) = fake_services(rt.handle());
    let _in_rt = rt.enter();
    spawn_watchers(&s);
    s.player.send(audio::Command::Toggle);

    let mut seen = HashSet::new();
    let mut positions = vec![];
    rt.block_on(async {
        let end = tokio::time::Instant::now() + Duration::from_millis(1500);
        while let Ok(Some(UserEvent::Msg(Msg::Data(d)))) = tokio::time::timeout_at(end, inbox.recv()).await {
            if let DataMsg::Position(_) = d {
                positions.push(std::time::Instant::now());
            }
            seen.insert(std::mem::discriminant(&d));
        }
    });
    let want = [
        DataMsg::Recent(vec![]),
        DataMsg::Playlists(vec![]),
        DataMsg::CoverRows(vec![]),
        DataMsg::Settings(Default::default()),
        DataMsg::Downloads(Default::default()),
        DataMsg::FolderSongs(vec![]),
        DataMsg::FolderReading(false),
        DataMsg::Output(None),
        DataMsg::ForYou(None),
        DataMsg::Restore(Default::default()),
        DataMsg::Folder(Default::default()),
        DataMsg::Position(0),
    ];
    for w in want {
        assert!(seen.contains(&std::mem::discriminant(&w)), "no {w:?} posted");
    }
    assert!(positions.len() >= 3, "position never moved: {}", positions.len());
    for pair in positions.windows(2) {
        assert!(
            pair[1] - pair[0] >= Duration::from_millis(90),
            "position posted too fast"
        );
    }
    drop(s);
    rt.shutdown_background();
}
