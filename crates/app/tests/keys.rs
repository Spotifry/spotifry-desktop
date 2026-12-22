use app::{Action, KeyCtx, KeyPress, Tab, Volume, shortcut};
use engine::Key;

fn kp(key: Key) -> KeyPress {
    KeyPress {
        key,
        ctrl: false,
        alt: false,
        shift: false,
        meta: false,
        text: None,
    }
}
fn plain(k: Key) -> KeyPress {
    kp(k)
}
fn ctrl(k: Key) -> KeyPress {
    KeyPress { ctrl: true, ..kp(k) }
}
fn meta(k: Key) -> KeyPress {
    KeyPress { meta: true, ..kp(k) }
}
fn alt(k: Key) -> KeyPress {
    KeyPress { alt: true, ..kp(k) }
}
fn shift(k: Key) -> KeyPress {
    KeyPress { shift: true, ..kp(k) }
}
fn text(c: char) -> KeyPress {
    KeyPress {
        text: Some(c),
        shift: true,
        ..kp(Key::Char(c))
    }
}
fn ctx() -> KeyCtx {
    KeyCtx::default()
}
fn mac() -> KeyCtx {
    KeyCtx { mac: true, ..ctx() }
}
const K: Key = Key::Char('k');
const M: Key = Key::Char('m');
const S: Key = Key::Char('s');
const R: Key = Key::Char('r');
const L: Key = Key::Char('l');

#[test]
fn ctrl_k_jumps() {
    assert_eq!(shortcut(&ctrl(K), &ctx()), Some(Action::JumpToSearch));
}
#[test]
fn mac_uses_cmd() {
    assert_eq!(shortcut(&meta(Key::Char('1')), &mac()), Some(Action::Tab(Tab::Home)));
    assert_eq!(shortcut(&ctrl(Key::Char('1')), &mac()), None);
}
#[test]
fn ctrl_4_is_now_playing() {
    assert_eq!(
        shortcut(&ctrl(Key::Char('4')), &ctx()),
        Some(Action::Tab(Tab::NowPlaying))
    );
}
#[test]
fn back_keys() {
    assert_eq!(shortcut(&alt(Key::Left), &ctx()), Some(Action::Back));
    assert_eq!(shortcut(&alt(Key::Left), &mac()), None);
    assert_eq!(shortcut(&meta(Key::Char('[')), &mac()), Some(Action::Back));
}
#[test]
fn typing_keeps_single_keys() {
    let t = KeyCtx { typing: true, ..ctx() };
    for k in [Key::Space, M, S, R, L] {
        assert_eq!(shortcut(&plain(k), &t), None);
    }
    assert_eq!(shortcut(&ctrl(K), &t), Some(Action::JumpToSearch));
}
#[test]
fn space_on_focused_button_is_the_buttons() {
    assert_eq!(
        shortcut(
            &plain(Key::Space),
            &KeyCtx {
                button_focused: true,
                ..ctx()
            }
        ),
        None
    );
    assert_eq!(shortcut(&plain(Key::Space), &ctx()), Some(Action::Toggle));
}
#[test]
fn radio_ignores_seek_and_modes() {
    let r = KeyCtx { radio: true, ..ctx() };
    for k in [S, R, L] {
        assert_eq!(shortcut(&plain(k), &r), None);
    }
    assert_eq!(shortcut(&shift(Key::Right), &r), None);
    assert_eq!(shortcut(&ctrl(Key::Right), &r), None);
}
#[test]
fn local_cannot_save() {
    assert_eq!(shortcut(&plain(L), &KeyCtx { local: true, ..ctx() }), None);
}
#[test]
fn seek_keys() {
    assert_eq!(shortcut(&shift(Key::Right), &ctx()), Some(Action::Seek(10_000)));
    assert_eq!(shortcut(&shift(Key::Left), &ctx()), Some(Action::Seek(-10_000)));
}
#[test]
fn question_mark_opens_list() {
    assert_eq!(shortcut(&text('?'), &ctx()), Some(Action::OpenKeys));
}
#[test]
fn list_open_swallows_all_but_esc() {
    let k = KeyCtx {
        keys_open: true,
        ..ctx()
    };
    assert_eq!(shortcut(&plain(Key::Space), &k), None);
    assert_eq!(shortcut(&ctrl(K), &k), None);
    assert_eq!(shortcut(&plain(Key::Escape), &k), Some(Action::CloseKeys));
}
#[test]
fn volume() {
    let mut v = Volume::new(100.0);
    assert_eq!(v.step(10.0), 100.0);
    assert_eq!(v.step(-30.0), 70.0);
    assert_eq!(v.toggle_mute(), 0.0);
    assert_eq!(v.toggle_mute(), 70.0);
    v.toggle_mute();
    assert_eq!(v.change(40.0), 40.0);
    assert!(!v.muted);
}

mod shell {
    use app::testkit::fake_state;
    use app::{Effect, Msg, NavMsg, Pref, ShellMsg, escape, update};

    fn shell(m: ShellMsg) -> Msg {
        Msg::Shell(m)
    }

    #[test]
    fn volume_keys_send_the_player_and_the_pref() {
        let mut st = fake_state();
        let fx = update(&mut st, shell(ShellMsg::VolumeStep(-30.0)));
        assert_eq!(
            fx,
            vec![
                Effect::Player(audio::Command::SetVolume(0.7)),
                Effect::Pref(Pref::Volume(70))
            ]
        );
        // mute sends the player only
        assert_eq!(
            update(&mut st, shell(ShellMsg::ToggleMute)),
            vec![Effect::Player(audio::Command::SetVolume(0.0))]
        );
    }

    #[test]
    fn space_tip_shows_once_ever() {
        let mut st = fake_state();
        let fx = update(&mut st, shell(ShellMsg::PlayClicked));
        assert!(st.ui.space_tip && fx.contains(&Effect::Pref(Pref::SpaceTipShown)));
        assert!(fx.contains(&Effect::Player(audio::Command::Toggle)));
        update(&mut st, shell(ShellMsg::CloseTip));
        // later clicks only toggle
        assert_eq!(
            update(&mut st, shell(ShellMsg::PlayClicked)),
            vec![Effect::Player(audio::Command::Toggle)]
        );
        assert!(!st.ui.space_tip);
    }

    #[test]
    fn esc_order() {
        let mut st = fake_state();
        assert_eq!(escape(&st), None);
        st.ui.space_tip = true;
        st.ui.keys_shown = true;
        assert_eq!(escape(&st), Some(shell(ShellMsg::ShowKeys(false))));
        st.ui.keys_shown = false;
        assert_eq!(escape(&st), Some(shell(ShellMsg::CloseTip)));
        st.ui.space_tip = false;
        update(&mut st, Msg::Nav(NavMsg::Go(app::Route::NowPlaying)));
        assert_eq!(escape(&st), Some(Msg::Nav(NavMsg::Back)));
    }
}

#[test]
fn mini_player_keys() {
    let toggle = KeyPress { shift: true, ..ctrl(M) };
    let mini = KeyCtx { mini: true, ..ctx() };
    assert_eq!(shortcut(&toggle, &ctx()), Some(Action::ToggleMini));
    assert_eq!(shortcut(&toggle, &mini), Some(Action::ToggleMini));
    assert_eq!(shortcut(&plain(Key::Char('w')), &mini), Some(Action::MiniShape));
    assert_eq!(shortcut(&plain(Key::Char('w')), &ctx()), None);
}
