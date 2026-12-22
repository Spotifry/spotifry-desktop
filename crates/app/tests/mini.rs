use app::testkit::fake_state;
use app::window::mini::size;
use app::{Effect, Msg, Pref, ShellMsg, WindowOp, update};

#[test]
fn mini_player_opens_switches_shape_and_closes() {
    let mut state = fake_state();
    let out = update(&mut state, Msg::Shell(ShellMsg::Mini(true)));
    assert!(matches!(out[..], [Effect::Window(WindowOp::Mini(Some(false)))]));
    let out = update(&mut state, Msg::Shell(ShellMsg::MiniShape));
    assert!(matches!(
        out[..],
        [Effect::Window(WindowOp::Mini(Some(true))), Effect::Pref(Pref::MiniWide(true))]
    ));
    let out = update(&mut state, Msg::Shell(ShellMsg::Mini(false)));
    assert!(matches!(out[..], [Effect::Window(WindowOp::Mini(None))]));
    assert!(!state.ui.mini);
    assert!(size(true).0 > size(true).1 && size(false).1 > size(false).0);
}
