use app::pages::ShareTarget;
use app::pages::now_playing::{Msg as NpMsg, NpTab};
use app::testkit::{Harness, song};
use app::{Dialog, Effect, LibraryView, Msg, NavMsg, Route};
use engine::{Key, Mods};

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
