use app::testkit::{harness, host_draw_overlays, song, with_fake_cx};
use app::{AppCx, DataMsg, Effect, Msg, Overlay, Overlays, Route, desktop};
use std::time::Duration;

struct ClosedOverlay;

impl Overlay for ClosedOverlay {
    fn view(&mut self, _ui: &mut engine::Ui, _cx: &mut AppCx) -> Option<engine::Overlay> {
        None
    }
}

#[test]
fn quit_is_an_effect() {
    let mut h = harness();
    assert_eq!(h.send(Msg::Quit), &[Effect::Quit]);
}

#[test]
fn data_updates_mirror() {
    let mut h = harness();
    let s = song("a");
    h.send(Msg::Data(DataMsg::Saved(vec![s.clone()])));
    assert!(h.state.data.saved_ids.contains(&s.id));
}

#[test]
fn tick_moves_clock_only() {
    let mut h = harness();
    let before = h.state.now;
    assert!(h.send(Msg::Tick(0.016)).is_empty());
    assert!(h.state.now > before);
}

#[test]
fn fake_cx_queues_nav_and_msgs() {
    with_fake_cx(|cx| {
        cx.nav.go(Route::Radio);
        cx.msg(Msg::Quit);
        assert_eq!(cx.nav.current(), &Route::Home);
    });
}

#[test]
fn fake_cx_sends_to_the_player() {
    with_fake_cx(|cx| {
        cx.send(audio::Command::Toggle);
        // the fake player answers on the runtime, so wait for its answer
        let mut detail = cx.player.detail.clone();
        let got = cx
            .rt
            .block_on(async { tokio::time::timeout(Duration::from_secs(5), detail.wait_for(|d| d.wants_play)).await });
        assert!(got.is_ok());
        assert!(cx.player.detail.borrow().wants_play);
    });
}

#[test]
fn overlays_drop_when_closed() {
    let mut o = Overlays::default();
    o.open(Box::new(ClosedOverlay));
    with_fake_cx(|cx| host_draw_overlays(&mut o, cx));
    assert!(!o.is_open());
}

#[test]
fn desktop_stub_is_quiet() {
    let h = harness();
    assert!(!desktop::close_to_tray(&h.state));
    assert_eq!(desktop::discord_channel(&h.state), None);
}

#[test]
fn fake_cx_has_sources_import_and_for_you() {
    with_fake_cx(|cx| {
        assert!(cx.for_you().is_empty());
        assert!(cx.sources.artist_songs.known(&[]).is_empty());
        let _state = cx.import.state();
    });
}

#[test]
fn set_sound_saves_through_the_prefs() {
    with_fake_cx(|cx| {
        let mut s = cx.sound().clone();
        s.mono = !s.mono;
        s.speed = 1.25;
        cx.set_sound(s.clone(), true);
        assert_eq!(audio::SoundSettings::read(&cx.prefs()), s);
        let mut unsaved = s.clone();
        unsaved.mono = !s.mono;
        cx.set_sound(unsaved, false);
        assert_eq!(audio::SoundSettings::read(&cx.prefs()), s);
    });
}

#[test]
fn sound_msg_updates_the_state() {
    let mut h = harness();
    let mut s = h.state.sound.clone();
    s.mono = !s.mono;
    assert!(h.send(Msg::Sound(s.clone())).is_empty());
    assert_eq!(h.state.sound, s);
}

#[test]
fn loaded_answers_are_kept() {
    let mut h = harness();
    let key = app::LoadKey::Suggest("a".into());
    assert!(h.state.loaded.start(&key));
    h.send(Msg::Loaded(key.clone(), Ok(app::LoadValue::Songs(vec![song("x")]))));
    assert_eq!(
        h.state.loaded.get(&key),
        app::Load::Ready(&app::LoadValue::Songs(vec![song("x")]))
    );
}
