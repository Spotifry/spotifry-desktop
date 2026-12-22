//! Keyboard shortcuts, the shortcut list's wording, the volume and what Esc closes.

use crate::{AppCx, AppState, Effect, Msg, NavMsg, NavStack, Route, ShellMsg, Tab};
use engine::widgets::{icon_button, kbd};
use engine::{El, Key, TextStyle, col, div, id, row, sub, text};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeyPress {
    pub key: Key,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
    /// The character typed, if any ("?" has no fixed key).
    pub text: Option<char>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct KeyCtx {
    pub mac: bool,
    /// A text box has focus.
    pub typing: bool,
    pub button_focused: bool,
    pub keys_open: bool,
    /// A station is playing: no seek, shuffle, repeat or save.
    pub radio: bool,
    /// The song is a local file: it cannot be saved.
    pub local: bool,
    /// The mini player is showing.
    pub mini: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    OpenKeys,
    CloseKeys,
    Toggle,
    Next,
    Previous,
    VolumeStep(f32),
    Seek(i64),
    Mute,
    Shuffle,
    Repeat,
    Save,
    JumpToSearch,
    Tab(Tab),
    Settings,
    Back,
    Escape,
    ToggleMini,
    MiniShape,
}

pub fn shortcut(p: &KeyPress, c: &KeyCtx) -> Option<Action> {
    if c.keys_open {
        return (p.key == Key::Escape).then_some(Action::CloseKeys);
    }
    let cmd = if c.mac { p.meta } else { p.ctrl };
    let bare = !p.ctrl && !p.alt && !p.meta;
    let cmd_only = cmd && !p.alt && !p.shift;
    let ch = |x| p.key == Key::Char(x);
    // anywhere, typing or not
    if cmd_only {
        let tab = match p.key {
            Key::Char('k') => return Some(Action::JumpToSearch),
            Key::Char(',') => return Some(Action::Settings),
            Key::Char('1') => Tab::Home,
            Key::Char('2') => Tab::Search,
            Key::Char('3') => Tab::Library,
            Key::Char('4') => Tab::NowPlaying,
            _ => Tab::Radio,
        };
        if tab != Tab::Radio {
            return Some(Action::Tab(tab));
        }
    }
    // with Shift, since ⌘ M alone minimises on a Mac
    if cmd && p.shift && !p.alt && ch('m') {
        return Some(Action::ToggleMini);
    }
    let back = if c.mac {
        p.meta && !p.ctrl && !p.alt && ch('[')
    } else {
        p.alt && !p.ctrl && !p.meta && p.key == Key::Left
    };
    if back {
        return Some(Action::Back);
    }
    if p.key == Key::Escape {
        return Some(Action::Escape);
    }
    if c.typing {
        return None;
    }
    if p.text == Some('?') || ch('?') || (p.shift && bare && ch('/')) {
        // the list does not fit the mini player
        return (!c.mini).then_some(Action::OpenKeys);
    }
    if cmd_only {
        match p.key {
            Key::Right if !c.radio => return Some(Action::Next),
            Key::Left if !c.radio => return Some(Action::Previous),
            Key::Up => return Some(Action::VolumeStep(10.0)),
            Key::Down => return Some(Action::VolumeStep(-10.0)),
            _ => {}
        }
    }
    if !bare {
        return None;
    }
    if p.shift {
        return match p.key {
            Key::Right if !c.radio => Some(Action::Seek(10_000)),
            Key::Left if !c.radio => Some(Action::Seek(-10_000)),
            _ => None,
        };
    }
    match p.key {
        Key::Space if !c.button_focused => Some(Action::Toggle),
        Key::Char('m') => Some(Action::Mute),
        Key::Char('w') if c.mini => Some(Action::MiniShape),
        Key::Char('s') if !c.radio => Some(Action::Shuffle),
        Key::Char('r') if !c.radio => Some(Action::Repeat),
        Key::Char('l') if !c.radio && !c.local => Some(Action::Save),
        _ => None,
    }
}

/// A row of the list: the label and its keys (`C` is Ctrl, or the command key on a Mac; see `engine::key_caps`).
pub struct Shortcut {
    pub label: &'static str,
    pub keys: &'static str,
    /// What a Mac shows instead, when it differs.
    pub mac: Option<&'static str>,
}

const fn s(label: &'static str, keys: &'static str) -> Shortcut {
    Shortcut { label, keys, mac: None }
}

pub const SHORTCUTS: [(&str, &[Shortcut]); 3] = [
    (
        "Playing",
        &[
            s("Play or pause", "Space"),
            s("Next song", "C →"),
            s("Previous song", "C ←"),
            s("Forward 10 seconds", "Shift →"),
            s("Back 10 seconds", "Shift ←"),
            s("Volume up", "C ↑"),
            s("Volume down", "C ↓"),
            s("Mute", "M"),
            s("Shuffle", "S"),
            s("Repeat", "R"),
            s("Save", "L"),
        ],
    ),
    (
        "Moving around",
        &[
            s("Jump to anything", "C K"),
            s("Home, Search, Library, Now playing", "C 1–4"),
            s("Settings", "C ,"),
            Shortcut {
                label: "Back",
                keys: "Alt ←",
                mac: Some("⌘ ["),
            },
            s("Close what is open", "Esc"),
        ],
    ),
    (
        "Window",
        &[
            Shortcut {
                label: "Full screen",
                keys: "F11",
                mac: Some("⌃ ⌘ F"),
            },
            s("Mini player and back", "C Shift M"),
            s("Wide or tall mini player", "W"),
            s("This list", "?"),
        ],
    ),
];

/// The volume as the slider and the keys see it; a method returns the level to send to the player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volume {
    /// 0..100
    pub level: f32,
    pub muted: bool,
}

impl Volume {
    pub fn new(level: f32) -> Self {
        Self {
            level: level.clamp(0.0, 100.0),
            muted: false,
        }
    }

    /// Sets the level and unmutes.
    pub fn change(&mut self, level: f32) -> f32 {
        self.level = level.clamp(0.0, 100.0);
        self.muted = false;
        self.level
    }

    pub fn step(&mut self, by: f32) -> f32 {
        self.change(self.level + by)
    }

    pub fn toggle_mute(&mut self) -> f32 {
        self.muted = !self.muted;
        if self.muted { 0.0 } else { self.level }
    }
}

/// What Esc closes, in order: the list, Space tip, select mode, then on Now playing Sound path, Full lyrics and the
/// page itself. Still to join when they exist: the side panel, queue panel, menus and dialogs (an open overlay takes Esc itself) and full screen (the title bar's keys).
pub fn escape(state: &AppState) -> Option<Msg> {
    let ui = &state.ui;
    if ui.keys_shown {
        Some(Msg::Shell(ShellMsg::ShowKeys(false)))
    } else if ui.space_tip {
        Some(Msg::Shell(ShellMsg::CloseTip))
    } else if ui.picks.active {
        Some(Msg::Picks(crate::PicksMsg::Leave))
    } else if ui.panel_over {
        Some(Msg::Shell(ShellMsg::CloseOver))
    } else if ui.panel_queue && state.nav.current() != &Route::NowPlaying {
        Some(Msg::Queue(crate::pages::queue::Msg::Close))
    } else if state.nav.current() == &Route::Search && state.pages.search.open_list {
        Some(Msg::Search(crate::pages::search::Msg::CloseList))
    } else if state.nav.current() == &Route::Search
        && !(state.pages.search.field.is_empty() && state.pages.search.term.is_empty())
    {
        Some(Msg::Search(crate::pages::search::Msg::Clear))
    } else if state.nav.current() == &Route::NowPlaying {
        Some(crate::pages::now_playing::escape(state))
    } else {
        None
    }
}

// every key the table can bind, tried with each modifier mix
const KEYS: &[Key] = &[
    Key::Space,
    Key::Left,
    Key::Right,
    Key::Up,
    Key::Down,
    Key::Escape,
    Key::Char('k'),
    Key::Char(','),
    Key::Char('1'),
    Key::Char('2'),
    Key::Char('3'),
    Key::Char('4'),
    Key::Char('['),
    Key::Char('?'),
    Key::Char('m'),
    Key::Char('s'),
    Key::Char('r'),
    Key::Char('l'),
    Key::Char('w'),
];

/// The first shortcut pressed this frame; the press is used up. An open dialog or the list swallows the rest.
pub fn read(ui: &mut engine::Ui, c: &KeyCtx) -> Option<Action> {
    let mac = c.mac;
    for &key in KEYS {
        for mix in 0..8u8 {
            let (cmd, alt, shift) = (mix & 1 != 0, mix & 2 != 0, mix & 4 != 0);
            let mods = engine::Mods {
                ctrl: cmd && !mac,
                logo: cmd && mac,
                alt,
                shift,
            };
            let p = KeyPress {
                key,
                ctrl: mods.ctrl,
                alt,
                shift,
                meta: mods.logo,
                text: None,
            };
            if let Some(a) = shortcut(&p, c)
                && ui.shortcut(&engine::Shortcut { key, mods })
            {
                return Some(a);
            }
        }
    }
    None
}

/// Reads the keys and does what they mean. Called last in the frame so a focused button or text box took its keys first
/// (the engine turns Space on a focused button into its click, so `button_focused` is never needed here).
pub fn handle(ui: &mut engine::Ui, cx: &mut AppCx) {
    if cx.overlays.is_open() {
        return;
    }
    // TEMPORARY (request 06 to 05: Space/Enter click only keys-moved focus): a box clicked with the pointer keeps no focus,
    // so Space after clicking a song plays or pauses instead of clicking it again. Tab still focuses (kbd mode); see e2e `tab_focus_survives_a_click`.
    if !ui.keyboard_mode() && !ui.typing() {
        ui.blur();
    }
    let st = cx.state;
    let song = st.player.current();
    let c = KeyCtx {
        mac: ui.mac(),
        typing: ui.typing(),
        button_focused: false,
        keys_open: st.ui.keys_shown,
        radio: song.is_some_and(|s| audio::is_radio_id(&s.id.0)),
        local: song.is_some_and(|s| s.id.is_local()),
        mini: st.ui.mini,
    };
    if let Some(a) = read(ui, &c) {
        apply(a, cx);
    } else if ui.back_pressed() {
        apply(Action::Back, cx);
    } else if ui.forward_pressed() {
        cx.nav.forward();
    }
}

fn apply(a: Action, cx: &mut AppCx) {
    let st = cx.state;
    let shell = |m| Msg::Shell(m);
    match a {
        Action::OpenKeys => cx.show_keys(),
        Action::CloseKeys => cx.msg(shell(ShellMsg::ShowKeys(false))),
        Action::Toggle => {
            if let Some(c) = st.play_shown_cmd() {
                cx.send(c)
            }
        }
        Action::Next => cx.send(audio::Command::Next),
        Action::Previous => cx.send(audio::Command::Previous),
        Action::VolumeStep(by) => cx.msg(shell(ShellMsg::VolumeStep(by))),
        Action::Mute => cx.msg(shell(ShellMsg::ToggleMute)),
        Action::Seek(by) => {
            let to = (st.position_ms as i64 + by).clamp(0, st.player.duration_ms as i64);
            cx.send(audio::Command::Seek(to as u64));
        }
        Action::Shuffle => cx.send(audio::Command::CycleShuffle),
        Action::Repeat => cx.send(audio::Command::CycleRepeat),
        Action::Save => {
            if let Some(song) = st.player.current() {
                let e = if st.data.saved_ids.contains(&song.id) {
                    Effect::Unsave(song.id.clone())
                } else {
                    Effect::Save(song.clone())
                };
                cx.msg(Msg::Run(Box::new(e)));
            }
        }
        // the search page takes the keyboard and selects what is typed there
        Action::JumpToSearch => {
            cx.msg(Msg::Nav(NavMsg::Tab(NavStack::root_of(Tab::Search))));
            cx.msg(Msg::Search(crate::pages::search::Msg::Focus));
        }
        // Now playing lies over the page it was opened from, so Esc or Back returns there
        Action::Tab(Tab::NowPlaying) => cx.msg(Msg::Nav(NavMsg::Go(Route::NowPlaying))),
        Action::Tab(t) => cx.msg(Msg::Nav(NavMsg::Tab(NavStack::root_of(t)))),
        Action::Settings => cx.msg(Msg::Nav(NavMsg::Tab(NavStack::root_of(Tab::Settings)))),
        Action::Back => cx.nav.back(),
        Action::ToggleMini => cx.msg(shell(ShellMsg::Mini(!st.ui.mini))),
        Action::MiniShape => cx.msg(shell(ShellMsg::MiniShape)),
        Action::Escape => {
            if let Some(m) = escape(st) {
                cx.msg(m);
            }
        }
    }
}

fn caps(ui: &engine::Ui, s: &Shortcut) -> El<'static> {
    let keys = if ui.mac() { s.mac.unwrap_or(s.keys) } else { s.keys };
    kbd(ui, keys, false)
}

fn group(ui: &engine::Ui, title: &str, rows: &[Shortcut]) -> El<'static> {
    let th = *ui.theme();
    col()
        .w_pct(1.0)
        .child(
            text(
                title.to_string(),
                TextStyle::albert(13.0, 700).tracking(0.06).color(th.ink(0.5)),
            )
            .margin(0.0, 0.0, 8.0, 0.0),
        )
        .children(rows.iter().map(|s| {
            col()
                .child(
                    row()
                        .min_h(33.0)
                        .align_center()
                        .justify_between()
                        .child(text(
                            s.label.to_string(),
                            TextStyle::albert(14.0, 400).color(th.ink(0.8)),
                        ))
                        .child(caps(ui, s)),
                )
                .child(div().h(1.0).bg(th.ink(0.07)))
        }))
}

/// The shortcut list over the window while `keys_shown`.
pub fn draw_keys(ui: &mut engine::Ui, cx: &mut AppCx) {
    let th = *ui.theme();
    let (oid, close) = (id("keys.list"), id("keys.close"));
    let first = !*ui.memory::<bool>(sub(oid, 1));
    if first {
        ui.focus(close);
        *ui.memory::<bool>(sub(oid, 1)) = true;
    }
    if ui.clicked(close) || ui.dismissed(oid) {
        cx.msg(Msg::Shell(ShellMsg::ShowKeys(false)));
    }
    let [(t0, r0), (t1, r1), (t2, r2)] = SHORTCUTS;
    let card = col()
        .w_pct(0.92)
        .max_w(780.0)
        .no_shrink()
        .pad(26.0, 30.0, 22.0, 30.0)
        .radius(18.0)
        .bg(th.pop)
        .border(1.0, th.ink(0.09))
        .role(engine::Role::Dialog)
        .label("Keyboard shortcuts")
        .child(
            row()
                .justify_between()
                .align_center()
                .margin(0.0, 0.0, 18.0, 0.0)
                .child(text("Keyboard shortcuts", TextStyle::manrope(26.0, 700).color(th.ink)))
                .child(icon_button(ui, close, "close", 36.0, 18.0, "Close the list")),
        )
        .child(
            row()
                .gap(40.0)
                .child(div().w_pct(0.5).child(group(ui, t0, r0)))
                .child(
                    col()
                        .w_pct(0.5)
                        .gap(22.0)
                        .child(group(ui, t1, r1))
                        .child(group(ui, t2, r2)),
                ),
        )
        .child(
            text(
                "Single keys and Shift keys work when you are not typing in a box. You can also open this list from Settings › About.",
                TextStyle::albert(13.0, 400).color(th.ink(0.6)).line_height(1.5),
            )
            .margin(18.0, 0.0, 0.0, 0.0),
        );
    ui.overlay(engine::Overlay {
        id: oid,
        anchor: engine::Anchor::Center,
        modal: true,
        veil: true,
        el: card,
    });
}

/// The pill that tells about Space, for 7 s after the first click on play or pause.
pub fn draw_tip(ui: &mut engine::Ui, cx: &mut AppCx) {
    let th = *ui.theme();
    let close = id("keys.tip.close");
    if ui.clicked(close) {
        cx.msg(Msg::Shell(ShellMsg::CloseTip));
    }
    let say = |t: &str, w| text(t.to_string(), TextStyle::albert(14.0, w).color(th.ink(0.8)));
    let el = row()
        .h(44.0)
        .gap(8.0)
        .align_center()
        .pad(0.0, 8.0, 0.0, 18.0)
        .radius(22.0)
        .bg(th.pop)
        .border(1.0, th.ink(0.09))
        .child(say("Tip:", 700))
        .child(kbd(ui, "Space", true))
        .child(say("plays and pauses ·", 400))
        .child(kbd(ui, "?", true))
        .child(say("for all shortcuts", 400))
        .child(icon_button(ui, close, "close", 28.0, 14.0, "Close tip"));
    ui.overlay(engine::Overlay {
        id: id("keys.tip"),
        anchor: engine::Anchor::BottomCenter(120.0),
        modal: false,
        veil: false,
        el,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_closes_the_jump_list_before_clearing() {
        let mut s = crate::testkit::fake_state();
        s.nav.go(crate::Route::Search);
        s.pages.search.field = "abc".into();
        s.pages.search.open_list = true;
        assert!(matches!(
            escape(&s),
            Some(crate::Msg::Search(crate::pages::search::Msg::CloseList))
        ));
        s.pages.search.open_list = false;
        assert!(matches!(
            escape(&s),
            Some(crate::Msg::Search(crate::pages::search::Msg::Clear))
        ));
        // results still showing under an emptied field: Esc clears them too
        s.pages.search.field.clear();
        s.pages.search.term = "rea".into();
        assert!(matches!(
            escape(&s),
            Some(crate::Msg::Search(crate::pages::search::Msg::Clear))
        ));
    }
}
