// Adapted from Mochy Desktop (https://github.com/ryukeicii/Mochy-Desktop), GPL-3.0.
// what the window loop gathered since the last frame: pointer, buttons, wheel, keys, typed text and input-method text

use winit::event::{MouseButton, TouchPhase};
use winit::keyboard::{Key as WKey, ModifiersState, NamedKey};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Char(char),
    Enter,
    Escape,
    Tab,
    Space,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    F(u8),
    MediaPlayPause,
    MediaNext,
    MediaPrev,
    MediaStop,
}

impl Key {
    // the key as the app names it; letters come lowercase, other characters as typed ("?" with shift)
    pub(crate) fn from_winit(key: &WKey) -> Option<Self> {
        Some(match key {
            WKey::Character(s) => {
                let mut chars = s.chars();
                let c = chars.next()?;
                if chars.next().is_some() {
                    return None;
                }
                Key::Char(if c.is_ascii_alphabetic() {
                    c.to_ascii_lowercase()
                } else {
                    c
                })
            }
            WKey::Named(n) => match n {
                NamedKey::Enter => Key::Enter,
                NamedKey::Escape => Key::Escape,
                NamedKey::Tab => Key::Tab,
                NamedKey::Space => Key::Space,
                NamedKey::Backspace => Key::Backspace,
                NamedKey::Delete => Key::Delete,
                NamedKey::ArrowLeft => Key::Left,
                NamedKey::ArrowRight => Key::Right,
                NamedKey::ArrowUp => Key::Up,
                NamedKey::ArrowDown => Key::Down,
                NamedKey::Home => Key::Home,
                NamedKey::End => Key::End,
                NamedKey::PageUp => Key::PageUp,
                NamedKey::PageDown => Key::PageDown,
                NamedKey::MediaPlayPause => Key::MediaPlayPause,
                NamedKey::MediaTrackNext => Key::MediaNext,
                NamedKey::MediaTrackPrevious => Key::MediaPrev,
                NamedKey::MediaStop => Key::MediaStop,
                NamedKey::F1 => Key::F(1),
                NamedKey::F2 => Key::F(2),
                NamedKey::F3 => Key::F(3),
                NamedKey::F4 => Key::F(4),
                NamedKey::F5 => Key::F(5),
                NamedKey::F6 => Key::F(6),
                NamedKey::F7 => Key::F(7),
                NamedKey::F8 => Key::F(8),
                NamedKey::F9 => Key::F(9),
                NamedKey::F10 => Key::F(10),
                NamedKey::F11 => Key::F(11),
                NamedKey::F12 => Key::F(12),
                _ => return None,
            },
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub logo: bool,
}

impl Mods {
    // the command key: logo on macos, ctrl elsewhere
    pub fn command(&self) -> bool {
        if cfg!(target_os = "macos") {
            self.logo
        } else {
            self.ctrl
        }
    }

    pub(crate) fn from_winit(m: ModifiersState) -> Self {
        Self {
            ctrl: m.control_key(),
            shift: m.shift_key(),
            alt: m.alt_key(),
            logo: m.super_key(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Button {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

impl Button {
    pub(crate) fn from_winit(b: MouseButton) -> Option<Self> {
        Some(match b {
            MouseButton::Left => Button::Left,
            MouseButton::Right => Button::Right,
            MouseButton::Middle => Button::Middle,
            MouseButton::Back => Button::Back,
            MouseButton::Forward => Button::Forward,
            MouseButton::Other(_) => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ButtonEvent {
    pub button: Button,
    pub down: bool,
    pub at: (f32, f32),
    // held when the button went down
    pub mods: Mods,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Wheel {
    pub dx: f32,
    pub dy: f32,
    // touchpad pixels that move the view as they come, rather than a notch that glides
    pub direct: bool,
    pub phase: TouchPhase,
    // shift was held (the window already turned a plain notch sideways)
    pub shift: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct KeyPress {
    pub key: Key,
    pub mods: Mods,
    pub repeat: bool,
    // set by whatever acted on it, so Esc only leaves full screen when nothing else wanted it
    pub used: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Preedit {
    pub text: String,
    // byte range of the input method's cursor inside text
    pub cursor: Option<(usize, usize)>,
}

#[derive(Clone, Default, Debug)]
pub(crate) struct Input {
    pub pointer: Option<(f32, f32)>,
    pub buttons: Vec<ButtonEvent>,
    pub wheel: Vec<Wheel>,
    pub keys: Vec<KeyPress>,
    // typed characters, when the input method isn't composing
    pub text: String,
    // what the input method is composing right now; it stays across frames until committed or cleared
    pub ime: Option<Preedit>,
    pub commit: String,
}

impl Input {
    // forgets this frame's events, keeping the pointer and the composition
    pub(crate) fn end_frame(&mut self) {
        self.buttons.clear();
        self.wheel.clear();
        self.keys.clear();
        self.text.clear();
        self.commit.clear();
    }

    pub(crate) fn preedit(&mut self, text: String, cursor: Option<(usize, usize)>) {
        self.ime = (!text.is_empty()).then_some(Preedit { text, cursor });
    }

    pub(crate) fn committed(&mut self, text: &str) {
        self.ime = None;
        self.commit.push_str(text);
    }

    // a key's text counts as typing unless a shortcut modifier is held or it is a control character
    pub(crate) fn typed(&mut self, text: &str, mods: Mods) {
        // ctrl+alt is altgr on windows, which types characters
        let shortcut = mods.logo || (mods.ctrl && !mods.alt);
        if self.ime.is_none() && !shortcut && !text.chars().any(char::is_control) {
            self.text.push_str(text);
        }
    }

    // an Esc press nothing used this frame
    pub(crate) fn unused_escape(&self) -> bool {
        self.keys.iter().any(|k| k.key == Key::Escape && !k.repeat && !k.used)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_lowercase_and_shifted_symbols_stay() {
        assert_eq!(Key::from_winit(&WKey::Character("K".into())), Some(Key::Char('k')));
        assert_eq!(Key::from_winit(&WKey::Character("?".into())), Some(Key::Char('?')));
        assert_eq!(Key::from_winit(&WKey::Named(NamedKey::F11)), Some(Key::F(11)));
    }

    #[test]
    fn composing_holds_back_typed_text_and_commit_clears_it() {
        let mut i = Input::default();
        i.preedit("にほ".into(), Some((6, 6)));
        i.typed("n", Mods::default());
        assert_eq!(i.text, "");
        i.committed("日本");
        assert_eq!((i.ime.as_ref(), i.commit.as_str()), (None, "日本"));
        i.typed("a", Mods::default());
        i.typed(
            "c",
            Mods {
                ctrl: true,
                ..Mods::default()
            },
        );
        i.typed(
            "@",
            Mods {
                ctrl: true,
                alt: true,
                ..Mods::default()
            },
        );
        assert_eq!(i.text, "a@");
    }
}
