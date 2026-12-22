use app::testkit::Harness;
use app::{LibraryView, Msg, NavMsg, Route};

/// 07.40: every route the lanes added draws at both window widths without a panic.
#[test]
fn every_route_draws_at_both_widths() {
    for (w, h) in [(1280, 800), (900, 700)] {
        let mut hn = Harness::start(w, h);
        for route in [
            Route::Home,
            Route::Settings,
            Route::Equalizer,
            Route::Skins,
            Route::Radio,
            Route::Rotation,
            Route::Saving,
            Route::Artists,
            Route::Library(LibraryView::Songs),
            Route::NowPlaying,
        ] {
            hn.send(Msg::Nav(NavMsg::Go(route.clone())));
            hn.frame();
            hn.frame();
            assert_eq!(hn.state.nav.current(), &route, "{route:?} at {w}");
        }
    }
}

/// Now playing's Equalizer tab: its "Tuning" tab opens Tuning right there, without leaving Now playing.
#[test]
fn now_playing_equalizer_tabs_stay_in_now_playing() {
    use app::pages::now_playing::{Msg as NpMsg, NpTab};
    use engine::{id, sub};
    let mut hn = Harness::start(1280, 800);
    hn.send(Msg::Nav(NavMsg::Tab(Route::NowPlaying)));
    hn.send(Msg::NowPlaying(NpMsg::Tab(NpTab::Equalizer)));
    hn.click(sub(id("eqp"), 203));
    hn.wait_until("the Tuning tab", |h| h.shows(sub(id("equalizer.tuning"), 1)));
    assert_eq!(hn.state.nav.current(), &Route::NowPlaying);
}
