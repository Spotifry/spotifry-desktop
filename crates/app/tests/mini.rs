use app::testkit::fake_state;
use app::window::mini::{MiniLook, fitted, size};
use app::window::skin::{Sheet, Skin};
use app::{Effect, Msg, Pref, ShellMsg, WindowOp, update};

const BARE: MiniLook = MiniLook::Skin { eq: false, pl: false };

#[test]
fn mini_player_opens_switches_shape_and_closes() {
    let mut state = fake_state();
    let out = update(&mut state, Msg::Shell(ShellMsg::Mini(true)));
    assert!(matches!(
        out[..],
        [Effect::Window(WindowOp::Mini(Some(MiniLook::Tall)))]
    ));
    let out = update(&mut state, Msg::Shell(ShellMsg::MiniShape));
    assert!(matches!(
        out[..],
        [
            Effect::Window(WindowOp::Mini(Some(MiniLook::Wide))),
            Effect::Pref(Pref::MiniWide(true))
        ]
    ));
    let out = update(&mut state, Msg::Shell(ShellMsg::Mini(false)));
    assert!(matches!(out[..], [Effect::Window(WindowOp::Mini(None))]));
    assert!(!state.ui.mini);
    let (wide, tall) = (size(MiniLook::Wide, 1.0), size(MiniLook::Tall, 1.0));
    assert!(wide.0 > wide.1 && tall.1 > tall.0);
}

#[test]
fn shape_cycles_through_a_loaded_skin() {
    let mut state = fake_state();
    let shape = |state: &mut _| {
        update(state, Msg::Shell(ShellMsg::MiniShape));
    };
    // the pref alone, with no skin file, stays tall
    state.ui.mini_skin = true;
    assert_eq!(state.ui.look(), MiniLook::Tall);
    state.ui.mini_skin = false;
    let skin = std::sync::Arc::new(Skin {
        sheets: Default::default(),
        stamp: 1,
        colors: Default::default(),
    });
    update(&mut state, Msg::Shell(ShellMsg::WearSkin(Some(("A".into(), skin)))));
    assert_eq!(state.ui.look(), BARE);
    update(&mut state, Msg::Shell(ShellMsg::Mini(false)));
    for want in [MiniLook::Tall, MiniLook::Wide, BARE] {
        shape(&mut state);
        assert_eq!(state.ui.look(), want);
    }
    update(&mut state, Msg::Shell(ShellMsg::SkinRemoved("B".into())));
    assert_eq!(state.ui.look(), BARE);
    update(&mut state, Msg::Shell(ShellMsg::SkinRemoved("A".into())));
    assert_eq!(state.ui.look(), MiniLook::Tall);
}

#[test]
fn skin_size_is_whole_screen_pixels_and_grows_with_each_window() {
    assert_eq!(size(BARE, 1.25), (440.0, 185.6));
    assert_eq!(size(BARE, 1.0), (550.0, 232.0));
    assert_eq!(size(MiniLook::Skin { eq: true, pl: false }, 1.0).1, 232.0 * 2.0);
    assert_eq!(size(MiniLook::Skin { eq: true, pl: true }, 1.0).1, 232.0 * 2.0 + 348.0);
}

#[test]
fn skin_windows_open_and_close() {
    let mut state = fake_state();
    let sheet = || std::sync::Arc::new(image::RgbaImage::new(1, 1));
    let skin = std::sync::Arc::new(Skin {
        sheets: [(Sheet::Eqmain, sheet())].into(),
        stamp: 1,
        colors: Default::default(),
    });
    update(&mut state, Msg::Shell(ShellMsg::WearSkin(Some(("A".into(), skin)))));
    update(&mut state, Msg::Shell(ShellMsg::Mini(false)));
    let out = update(&mut state, Msg::Shell(ShellMsg::MiniEq));
    assert!(matches!(out[..], [Effect::Pref(Pref::MiniEq(true))]));
    update(&mut state, Msg::Shell(ShellMsg::Mini(true)));
    let out = update(&mut state, Msg::Shell(ShellMsg::MiniEq));
    assert!(matches!(
        out[..],
        [
            Effect::Pref(Pref::MiniEq(false)),
            Effect::Window(WindowOp::Mini(Some(BARE)))
        ]
    ));
    // this skin has no playlist art, so there is no window to open
    update(&mut state, Msg::Shell(ShellMsg::MiniPl));
    assert_eq!(state.ui.look(), BARE);
}

#[test]
fn a_short_screen_gets_a_smaller_skin() {
    let all = MiniLook::Skin { eq: true, pl: true };
    // 406 skin pixels tall: 3x is over a 1080 screen, 2x fits, with or without the windows open
    let (w, h) = fitted(all, 1.5, Some(1080));
    assert_eq!(((w * 1.5).round(), (h * 1.5).round()), (550.0, 812.0));
    assert_eq!((fitted(BARE, 1.5, Some(1080)).0 * 1.5).round(), 550.0);
    assert_eq!(fitted(all, 1.5, Some(1440)), size(all, 1.5));
    assert_eq!(fitted(all, 1.0, None), size(all, 1.0));
    assert_eq!(fitted(MiniLook::Tall, 1.5, Some(600)), size(MiniLook::Tall, 1.5));
}
