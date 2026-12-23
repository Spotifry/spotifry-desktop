// keyboard focus: Tab order, the focus ring's mode, Space and Enter as clicks, and shortcuts with their key caps

use super::input::KeyPress;
use super::{Hit, Id, Key, Mods, Ui};

impl Ui {
    // the box that has the keyboard
    pub fn focus(&mut self, id: Id) {
        self.focus = Some(id);
    }

    // selects all the text of this field when it next draws (Ctrl+K into search)
    pub fn select_all(&mut self, id: Id) {
        self.select_all = Some(id);
    }

    pub(crate) fn take_select_all(&mut self, id: Id) -> bool {
        self.select_all.take_if(|s| *s == id).is_some()
    }

    pub fn blur(&mut self) {
        self.focus = None;
    }

    pub fn is_focused(&self, id: Id) -> bool {
        self.focus == Some(id)
    }

    // the ring shows only for focus that keys moved, never after a click
    pub fn keyboard_mode(&self) -> bool {
        self.kbd
    }

    // where the focus ring was painted this frame
    pub fn focus_ring(&self) -> Option<crate::gfx::Rect> {
        self.ring_at
    }

    // a text field calls this each frame it is drawn, so it knows when it has the keyboard
    pub fn text_field(&mut self, id: Id) {
        self.next_fields.push(id);
    }

    // a text field has focus, so plain keys belong to it
    pub fn typing(&self) -> bool {
        self.focus.is_some_and(|f| self.fields.contains(&f))
    }

    // true once per press of this shortcut, and the press is used up
    pub fn shortcut(&mut self, s: &Shortcut) -> bool {
        let typing = self.typing();
        self.take_key(|k| {
            k.key == s.key
                && same_mods(k.key, k.mods, s.mods)
                && (!typing || k.mods.ctrl || k.mods.logo || k.mods.alt || always_delivered(k.key))
        })
    }

    // true once per press of a key held with at most shift; held back while a text field is typing
    pub fn key_pressed(&mut self, key: Key) -> bool {
        let typing = self.typing();
        self.take_key(|k| {
            k.key == key
                && !(k.mods.ctrl || k.mods.logo || k.mods.alt)
                && !(typing && (key == Key::Escape || !always_delivered(key)))
        })
    }

    // an overlay takes a press so nothing under it sees it; false if there was none
    pub(crate) fn consume_key(&mut self, key: Key) -> bool {
        self.take_key(|k| k.key == key)
    }

    // an Esc press was used by something this frame; overlays (05.14) ask before offering it on
    #[allow(dead_code)]
    pub(crate) fn esc_taken(&self) -> bool {
        self.input.keys.iter().any(|k| k.key == Key::Escape && k.used)
    }

    fn take_key(&mut self, want: impl Fn(&KeyPress) -> bool) -> bool {
        match self.input.keys.iter_mut().find(|k| !k.used && want(k)) {
            Some(k) => {
                k.used = true;
                true
            }
            None => false,
        }
    }

    // an Esc nobody wanted leaves the text field
    pub(crate) fn blur_on_esc(&mut self) {
        if self.typing() && self.consume_key(Key::Escape) {
            self.focus = None;
        }
    }

    // reads this frame's presses and keys, after the pointer: a press moves focus, keys move it and press the focused box
    pub(crate) fn focus_input(&mut self) {
        for i in 0..self.input.buttons.len() {
            let ev = self.input.buttons[i];
            if ev.down && !(ev.button == super::Button::Left && self.mac && ev.mods.ctrl) {
                self.kbd = false;
                if ev.button == super::Button::Left {
                    self.focus = self.hot_at(ev.at);
                }
            }
        }
        for i in 0..self.input.keys.len() {
            let k = self.input.keys[i];
            self.kbd = true;
            if k.used {
                continue;
            }
            match k.key {
                Key::Tab if !(k.mods.ctrl || k.mods.alt || k.mods.logo) => {
                    self.input.keys[i].used = true;
                    self.tab(k.mods.shift);
                }
                Key::Space | Key::Enter if !k.repeat && !self.typing() => {
                    let focused = self.focus.filter(|f| {
                        // as Tab does, only what is over the topmost modal
                        let reachable = &mut self.hits.iter().skip(self.ov.modal_at);
                        reachable.any(|h| h.clickable() && h.id == Some(*f))
                    });
                    if let Some(f) = focused {
                        self.input.keys[i].used = true;
                        self.clicked = Some(f);
                    }
                }
                _ => {}
            }
        }
    }

    fn tab(&mut self, back: bool) {
        let mut stops: Vec<&Hit> = Vec::new();
        for h in self.hits.iter().skip(self.ov.modal_at).filter(|h| h.stop) {
            if !stops.iter().any(|s| s.id == h.id) {
                stops.push(h);
            }
        }
        if stops.is_empty() {
            return;
        }
        let at = self.focus.and_then(|f| stops.iter().position(|s| s.id == Some(f)));
        let n = stops.len();
        let next = match (at, back) {
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
            (None, false) => 0,
            (None, true) => n - 1,
        };
        let (id, scroll, rect) = (stops[next].id, stops[next].in_scroll, stops[next].full);
        self.focus = id;
        if let Some(sid) = scroll {
            self.scroll_into_view(sid, rect);
        }
    }
}

fn always_delivered(key: Key) -> bool {
    matches!(
        key,
        Key::F(_) | Key::MediaPlayPause | Key::MediaNext | Key::MediaPrev | Key::MediaStop
    )
}

// shift is part of the character for symbols ("?" is shift+/), so only letters and other keys must match it
fn same_mods(key: Key, got: Mods, want: Mods) -> bool {
    let shift = match key {
        Key::Char(c) if !c.is_alphanumeric() => true,
        _ => got.shift == want.shift,
    };
    shift && got.ctrl == want.ctrl && got.alt == want.alt && got.logo == want.logo
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub key: Key,
    pub mods: Mods,
}

impl Shortcut {
    // "C K", "Shift →", "⌃ ⌘ F", "?", "F11": C is the command key (logo on macOS, ctrl elsewhere); None for a key it doesn't know
    pub fn parse(s: &str, mac: bool) -> Option<Shortcut> {
        let mut mods = Mods::default();
        let mut key = None;
        for t in s.split_whitespace() {
            match t {
                "C" if mac => mods.logo = true,
                "C" | "⌃" => mods.ctrl = true,
                "Shift" | "⇧" => mods.shift = true,
                "Alt" | "⌥" => mods.alt = true,
                "⌘" => mods.logo = true,
                _ => {
                    key = Some(match t {
                        "→" => Key::Right,
                        "←" => Key::Left,
                        "↑" => Key::Up,
                        "↓" => Key::Down,
                        "Space" => Key::Space,
                        "Esc" => Key::Escape,
                        _ => {
                            if let Some(n) = t.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()) {
                                if !(1..=12).contains(&n) {
                                    return None;
                                }
                                Key::F(n)
                            } else {
                                let mut cs = t.chars();
                                match (cs.next(), cs.next()) {
                                    (Some(c), None) => Key::Char(c.to_ascii_lowercase()),
                                    _ => return None,
                                }
                            }
                        }
                    })
                }
            }
        }
        Some(Shortcut { key: key?, mods })
    }
}

// the caps to draw for a shortcut string: C is Ctrl, or ⌘ on macOS; Shift is ⇧ on macOS
pub fn key_caps(s: &str, mac: bool) -> Vec<String> {
    s.split_whitespace()
        .map(|t| match (t, mac) {
            ("C", true) => "⌘".into(),
            ("C" | "⌃", false) => "Ctrl".into(),
            ("Shift" | "⇧", true) => "⇧".into(),
            ("⇧", false) => "Shift".into(),
            ("Alt", true) => "⌥".into(),
            ("⌥", false) => "Alt".into(),
            _ => t.to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::testing::{layout, ui_only};
    use crate::ui::input::KeyPress;
    use crate::ui::{Key, Mods};

    #[test]
    fn esc_goes_to_overlay_first() {
        let mut ui = ui_only();
        let press = |ui: &mut crate::ui::Ui| {
            ui.input.keys.push(KeyPress {
                key: Key::Escape,
                mods: Mods::default(),
                repeat: false,
                used: false,
            })
        };
        // an overlay takes it: the app and the field never see it
        press(&mut ui);
        layout(&mut ui, 100.0, 100.0, |ui| {
            assert!(!ui.esc_taken());
            assert!(ui.consume_key(Key::Escape));
            assert!(ui.esc_taken());
            assert!(!ui.key_pressed(Key::Escape));
            crate::ui::div()
        });
        // with none open it goes to the app
        press(&mut ui);
        layout(&mut ui, 100.0, 100.0, |ui| {
            assert!(ui.key_pressed(Key::Escape));
            crate::ui::div()
        });
    }

    #[test]
    fn enter_does_not_reach_under_a_modal() {
        use crate::ui::{Anchor, Overlay, div, id};
        let mut ui = ui_only();
        let (under, over) = (id("under"), id("over"));
        let mut frame = |modal: bool, focus, enter: bool| {
            ui.focus(focus);
            if enter {
                ui.input.keys.push(KeyPress {
                    key: Key::Enter,
                    mods: Mods::default(),
                    repeat: false,
                    used: false,
                });
            }
            let mut clicked = (false, false);
            layout(&mut ui, 100.0, 100.0, |ui| {
                clicked = (ui.clicked(under), ui.clicked(over));
                if modal {
                    ui.overlay(Overlay {
                        id: id("modal"),
                        anchor: Anchor::Center,
                        modal: true,
                        veil: false,
                        el: div().size(20.0, 20.0).id(over),
                    });
                }
                div().size(50.0, 50.0).id(under)
            });
            clicked
        };
        frame(false, under, false);
        assert_eq!(frame(false, under, true), (true, false));
        frame(true, under, false);
        assert_eq!(frame(true, under, true), (false, false));
        assert_eq!(frame(true, over, true), (false, true));
    }
}
