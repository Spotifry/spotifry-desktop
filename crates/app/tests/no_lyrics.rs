use app::testkit::{Harness, song};
use app::{Msg, Route};

/// A song without lyrics shows the note alone, then the next song fades in; Full lyrics has nothing to open.
#[test]
fn note_first_then_the_next_song() {
    let mut h = Harness::start(1280, 800);
    let queue: Vec<_> = ["q0", "q1", "q2"].iter().map(|i| song(i)).collect();
    h.post(Msg::Run(Box::new(app::Effect::Player(audio::Command::PlayList {
        songs: queue.into_iter().map(Into::into).collect(),
        start: 0,
        from: None,
    }))));
    h.wait_until("q0 playing", |h| {
        h.state.player.current().is_some_and(|s| s.id.0 == "q0")
    });
    h.state.nav.go(Route::NowPlaying);
    h.wait_until("the note", |h| h.has_text("No lyrics for this song"));
    assert!(!h.has_text("Plays next"));
    assert!(!h.has_text("Full lyrics"));
    for _ in 0..240 {
        h.frame();
    }
    assert!(h.has_text("Plays next"));
    assert!(h.has_text("Song q1"));
}
