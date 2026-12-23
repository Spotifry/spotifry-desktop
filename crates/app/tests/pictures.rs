use app::pages::ShareTarget;
use app::pages::now_playing::{Msg as NpMsg, NpTab};
use app::testkit::{Harness, song};
use app::{Dialog, Effect, FakeSync, LibraryView, Msg, NavMsg, PairProblem, Route, SyncStatus, SyncView};
use engine::{Key, Mods, id, sub};
use platform::sync::PairingState;
use std::time::{Duration, Instant};

/// 07.40: the lane's pages and dialogs drawn at 1280x800 and 900x700 into target/tmp/pictures, to set beside
/// their mockups. Run by hand: `cargo test -p app --test pictures -- --ignored`.
#[test]
#[ignore = "writes pictures for a look by eye"]
fn draw_every_route() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("pictures");
    std::fs::create_dir_all(&dir).unwrap();
    let s = song("a");
    for (w, h) in [(1280, 800), (900, 700)] {
        let mut hn = Harness::start(w, h);
        let shot = |hn: &mut Harness, name: &str| {
            for _ in 0..40 {
                hn.frame();
            }
            let img = hn.picture().expect("a graphics adapter");
            img.save(dir.join(format!("{name}-{w}.png"))).unwrap();
        };
        for (name, route) in [
            ("home", Route::Home),
            ("settings", Route::Settings),
            ("radio", Route::Radio),
            ("library", Route::Library(LibraryView::Songs)),
            ("now-playing", Route::NowPlaying),
        ] {
            hn.send(Msg::Nav(NavMsg::Tab(route)));
            shot(&mut hn, name);
        }
        for (name, m) in [
            ("np-equalizer", NpMsg::Tab(NpTab::Equalizer)),
            ("np-sound-path", NpMsg::SoundPath(true)),
        ] {
            hn.send(Msg::NowPlaying(m));
            shot(&mut hn, name);
        }
        hn.send(Msg::NowPlaying(NpMsg::SoundPath(false)));
        for (name, route) in [
            ("equalizer", Route::Equalizer),
            ("rotation", Route::Rotation),
            ("saving", Route::Saving),
            ("artists", Route::Artists),
            ("picture", Route::Picture(ShareTarget::song(&s))),
        ] {
            hn.send(Msg::Nav(NavMsg::Go(route)));
            shot(&mut hn, name);
        }
        hn.send(Msg::Nav(NavMsg::Tab(Route::Home)));
        for (name, d) in [
            (
                "song-menu",
                Dialog::SongMenu {
                    song: s.clone(),
                    extra: vec![],
                    at: (w as f32 / 2.0, 200.0),
                },
            ),
            (
                "new-playlist",
                Dialog::NewPlaylist {
                    open_after: false,
                    then_add: None,
                },
            ),
            ("import", Dialog::Import),
            ("share", Dialog::Share(ShareTarget::song(&s))),
            ("note", Dialog::Note(s.clone())),
        ] {
            hn.post(Msg::Run(Box::new(Effect::Dialog(d))));
            shot(&mut hn, name);
            hn.key(Key::Escape, Mods::default());
        }
    }
    eprintln!("pictures in {}", dir.display());
}

/// Settings > Sync in each state, at the mockup's size and in the smallest window, by hand like the one above.
#[test]
#[ignore = "writes pictures for a look by eye"]
fn draw_sync() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("pictures");
    std::fs::create_dir_all(&dir).unwrap();
    let code = include_str!("fixtures/qr_v6.txt").lines().next().unwrap();
    let many = include_str!("fixtures/qr_v14.txt").lines().next().unwrap();
    let none = SyncView::default;
    let phones = |names: &[&str]| SyncView {
        status: SyncStatus::Listening,
        phones: (names.iter().zip(1u8..))
            .map(|(n, i)| ([i; 32], n.to_string(), (i == 1).then_some(1_766_475_120_000)))
            .collect(),
        ..Default::default()
    };
    let showing = |code: &str| SyncView {
        pairing: PairingState::Showing {
            until: Instant::now() + Duration::from_secs(108),
        },
        code: Some(code.into()),
        ..Default::default()
    };
    let pairing = |pairing| SyncView {
        pairing,
        ..Default::default()
    };
    let confirm = |name: &str| {
        pairing(PairingState::Confirm {
            phone: [1; 32],
            name: name.into(),
            digits: "482913".into(),
        })
    };
    let problem = |problem, status| SyncView {
        problem: Some(problem),
        status,
        ..Default::default()
    };
    let long = "Long name ".repeat(20);
    let piled = format!("Z{}", "\u{0301}\u{0302}".repeat(50));
    let arabic = "هاتف آنا الجديد";
    let (pair, matches, help) = (id("sync.pair"), id("sync.match"), id("sync.help"));
    let phone = sub(id("sync.phone"), 0);
    let start = |w, h, accent, add_on: bool| {
        let mut fake = None;
        let mut hn = Harness::start_with(w, h, |s| {
            let (sync, f) = FakeSync::start(app::testkit::sync_options());
            s.sync = sync;
            s.store.settings.set_settings_group("Sync");
            s.store.settings.set_accent(accent, 0);
            if add_on {
                let new = serde_json::json!({"key": "one", "base": "https://a.example", "name": "Harbor", "on": false,
                                             "from": "Pixel 8"});
                s.store.settings.change_add_ons(|l| l.push(new));
            }
            fake = Some(f);
        });
        hn.post(Msg::Nav(NavMsg::Go(Route::Settings)));
        (hn, fake.unwrap())
    };
    let wait = |hn: &mut Harness| {
        for _ in 0..40 {
            hn.frame();
        }
    };
    let failed = || SyncStatus::Failed("The last sync didn't finish.".into());
    let cannot = || SyncStatus::Failed("Sync couldn't start: Permission denied (os error 13)".into());
    let asking = |name: &str| SyncView {
        asking: Some((
            [1; 32],
            store::Loss {
                songs: 334,
                playlists: 4,
                notes: 21,
            },
        )),
        ..phones(&[name])
    };
    let taken = SyncView {
        status: SyncStatus::PortTaken,
        ..phones(&["Pixel 8"])
    };
    let trouble = SyncView {
        status: failed(),
        ..phones(&["Pixel 8"])
    };
    let scenes: Vec<(&str, Option<engine::Id>, SyncView, Option<engine::Id>)> = vec![
        ("1-none", None, none(), None),
        ("2-qr", Some(pair), showing(code), None),
        ("2-qr-many-addresses", Some(pair), showing(many), None),
        ("2-making", Some(pair), none(), None),
        ("3-digits", Some(pair), confirm("Pixel 8"), None),
        ("3-digits-long", Some(pair), confirm(&long), None),
        ("3-digits-rtl", Some(pair), confirm(arabic), None),
        ("3-saving", Some(pair), confirm("Pixel 8"), Some(matches)),
        ("4-paired", None, phones(&["Pixel 8"]), None),
        (
            "4-paired-several",
            None,
            phones(&["Pixel 8", &long, arabic, &piled]),
            None,
        ),
        ("4-paired-add-on", None, phones(&["Pixel 8"]), None),
        ("5-unpair", None, phones(&["Pixel 8"]), Some(phone)),
        ("5-unpair-long", None, phones(&[&long]), Some(phone)),
        ("5-unpair-rtl", None, phones(&[arabic]), Some(phone)),
        ("6-removal", None, asking("Pixel 8"), None),
        ("6-removal-rtl", None, asking(arabic), None),
        (
            "7a-port",
            Some(pair),
            problem(PairProblem::NoPort, SyncStatus::PortTaken),
            None,
        ),
        (
            "7a-cannot-start",
            Some(pair),
            problem(PairProblem::NoPort, cannot()),
            None,
        ),
        ("7b-port-paired", None, taken.clone(), None),
        ("7b-trying", None, taken, Some(id("sync.retry"))),
        ("7b-failed-paired", None, trouble, None),
        ("7c-help", Some(pair), pairing(PairingState::Expired), Some(help)),
        ("8-expired", Some(pair), pairing(PairingState::Expired), None),
        (
            "9-no-address",
            Some(pair),
            problem(PairProblem::NoAddress, SyncStatus::Off),
            None,
        ),
        (
            "9-no-backup",
            Some(pair),
            problem(PairProblem::NoBackup, SyncStatus::Off),
            None,
        ),
        (
            "9-not-saved",
            Some(pair),
            problem(PairProblem::NotSaved, SyncStatus::Off),
            None,
        ),
    ];
    let shoot = |w, h, accent, name: &str, only: &str| {
        for (scene, before, view, after) in scenes.iter().filter(|(s, ..)| s.contains(only)) {
            let (mut hn, fake) = start(w, h, accent, scene.contains("add-on"));
            hn.system_fonts();
            wait(&mut hn);
            before.iter().for_each(|b| hn.click(*b));
            let mut view = view.clone();
            if let PairingState::Showing { until } = &mut view.pairing {
                *until = Instant::now() + Duration::from_secs(108);
            }
            view.attempt = fake.attempt();
            fake.view.send_replace(view.clone());
            hn.wait_until("the state", |h| h.state.data.sync == view);
            wait(&mut hn);
            after.iter().for_each(|b| hn.click(*b));
            wait(&mut hn);
            let img = hn.picture().expect("a graphics adapter");
            img.save(dir.join(format!("sync-{scene}{name}.png"))).unwrap();
        }
    };
    shoot(1280, 840, store::Accent::Ember, "", "");
    shoot(720, 480, store::Accent::Ember, "-small", "");
    for (accent, name) in [
        (store::Accent::Blue, "-blue"),
        (store::Accent::Golden, "-golden"),
        (store::Accent::Chili, "-chili"),
    ] {
        shoot(1280, 840, accent, name, "3-digits-long");
        shoot(1280, 840, accent, name, "2-qr-many");
        shoot(1280, 840, accent, name, "4-paired-several");
    }
}
