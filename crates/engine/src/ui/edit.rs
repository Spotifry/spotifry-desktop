// text editing: caret and selection by grapheme and word, undo, input-method composition, clipboard

use super::input::Button;
use super::{DOUBLE_CLICK, DOUBLE_SLOP, Id, Key, Mods, Ui};
use crate::gfx::Rect;
use crate::text::TextStyle;
use crate::widgets::{FieldOpts, FieldOut};
use crate::window::Clipboard;
use std::borrow::Cow;
use std::ops::Range;
use std::time::Duration;
use unicode_segmentation::UnicodeSegmentation;

// the caret shows and hides this long each, and stays shown this long after any edit
const BLINK: f32 = 0.53;
const UNDO_STEPS: usize = 100;
pub(crate) const CARET_W: f32 = 1.5;
const DOT: char = '•';

pub(crate) trait ClipboardLike {
    fn text(&mut self) -> Option<String>;
    fn set_text(&mut self, s: &str) -> bool;
}

impl ClipboardLike for Clipboard {
    fn text(&mut self) -> Option<String> {
        Clipboard::text(self)
    }

    fn set_text(&mut self, s: &str) -> bool {
        Clipboard::set_text(self, s)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    Home,
    End,
    To(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum EditAction {
    // typed, or committed by the input method
    Type(String),
    // what the input method is composing and its cursor; never part of the value
    Preedit(Option<(String, Option<(usize, usize)>)>),
    // a caret move, extending the selection when true
    Move(Motion, bool),
    // anchor, caret
    Select(usize, usize),
    SelectWord(usize),
    SelectAll,
    Backspace { word: bool },
    Delete { word: bool },
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct EditRules {
    // in characters; what goes past it is cut
    pub max_len: usize,
    pub digits_only: bool,
    // never copied or cut
    pub secret: bool,
}

impl Default for EditRules {
    fn default() -> Self {
        Self {
            max_len: usize::MAX,
            digits_only: false,
            secret: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct EditResult {
    pub changed: bool,
}

struct Snap {
    value: String,
    caret: usize,
    anchor: usize,
}

// counts presses close in time and place: 1, 2 (a word), 3 (everything), then 1 again
#[derive(Default)]
pub(crate) struct Clicks {
    last: Option<(f32, (f32, f32), u8)>,
}

impl Clicks {
    fn press(&mut self, time: f32, at: (f32, f32)) -> u8 {
        let n = match self.last {
            Some((t, p, n)) if time - t < DOUBLE_CLICK && (at.0 - p.0).hypot(at.1 - p.1) < DOUBLE_SLOP => n % 3 + 1,
            _ => 1,
        };
        self.last = Some((time, at, n));
        n
    }
}

// a field's state between frames; the value itself stays with the app
#[derive(Default)]
pub(crate) struct Editor {
    pub caret: usize,
    pub anchor: usize,
    pub preedit: Option<(String, Option<(usize, usize)>)>,
    pub scroll_x: f32,
    pub scroll_y: f32,
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    // the last action was typing, so more typing joins its undo step
    typing: bool,
    pub last_blink: f32,
    focused: bool,
    pub autofocused: bool,
    clicks: Clicks,
    // where the pointer was when the selection last followed it, so frames with a still pointer leave it be
    drag_at: Option<(f32, f32)>,
    // last frame's height, so a multi-line field settles in a frame instead of drawing on
    height: f32,
}

impl Editor {
    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    // the app may have changed the value since last frame
    fn clamp(&mut self, value: &str) {
        self.caret = floor_boundary(value, self.caret);
        self.anchor = floor_boundary(value, self.anchor);
    }

    pub(crate) fn apply(
        &mut self,
        value: &mut String,
        action: EditAction,
        rules: &EditRules,
        clip: &mut dyn ClipboardLike,
    ) -> EditResult {
        self.clamp(value);
        let typing = matches!(action, EditAction::Type(_));
        let sel = self.selection();
        let changed = match action {
            EditAction::Type(s) => {
                self.preedit = None;
                let merge = self.typing && sel.is_empty();
                self.replace(value, &s, rules, merge)
            }
            EditAction::Preedit(p) => {
                self.preedit = p.filter(|(t, _)| !t.is_empty());
                false
            }
            EditAction::Move(m, extend) => {
                self.caret = match m {
                    Motion::Left if !extend && !sel.is_empty() => sel.start,
                    Motion::Right if !extend && !sel.is_empty() => sel.end,
                    Motion::Left => prev_grapheme(value, self.caret),
                    Motion::Right => next_grapheme(value, self.caret),
                    Motion::WordLeft => word_left(value, self.caret),
                    Motion::WordRight => word_right(value, self.caret),
                    Motion::Home => 0,
                    Motion::End => value.len(),
                    Motion::To(b) => floor_boundary(value, b),
                };
                if !extend {
                    self.anchor = self.caret;
                }
                false
            }
            EditAction::Select(a, c) => {
                (self.anchor, self.caret) = (a, c);
                self.clamp(value);
                false
            }
            EditAction::SelectWord(at) => {
                let r = word_at(value, floor_boundary(value, at));
                (self.anchor, self.caret) = (r.start, r.end);
                false
            }
            EditAction::SelectAll => {
                (self.anchor, self.caret) = (0, value.len());
                false
            }
            EditAction::Backspace { word } => {
                let far = if word {
                    word_left(value, self.caret)
                } else {
                    prev_grapheme(value, self.caret)
                };
                self.delete(value, far, rules)
            }
            EditAction::Delete { word } => {
                let far = if word {
                    word_right(value, self.caret)
                } else {
                    next_grapheme(value, self.caret)
                };
                self.delete(value, far, rules)
            }
            EditAction::Copy => {
                if !rules.secret && !sel.is_empty() {
                    clip.set_text(&value[sel]);
                }
                false
            }
            EditAction::Cut => {
                if !rules.secret && !sel.is_empty() {
                    clip.set_text(&value[sel]);
                    self.replace(value, "", rules, false)
                } else {
                    false
                }
            }
            EditAction::Paste => clip.text().is_some_and(|t| self.replace(value, &t, rules, false)),
            EditAction::Undo => self.step(value, true),
            EditAction::Redo => self.step(value, false),
        };
        self.typing = typing;
        EditResult { changed }
    }

    // removes the selection, or up to `far` when nothing is selected
    fn delete(&mut self, value: &mut String, far: usize, rules: &EditRules) -> bool {
        let caret_only = self.selection().is_empty();
        if caret_only {
            self.anchor = far;
        }
        let changed = self.replace(value, "", rules, false);
        // the snapshot was taken with `far` as anchor; undo should bring back a bare caret
        if changed
            && caret_only
            && let Some(s) = self.undo.last_mut()
        {
            s.anchor = s.caret;
        }
        changed
    }

    // puts text, cleaned and cut to fit, over the selection
    fn replace(&mut self, value: &mut String, text: &str, rules: &EditRules, merge: bool) -> bool {
        let sel = self.selection();
        let kept = value.chars().count() - value[sel.clone()].chars().count();
        let insert: String = clean(text, rules).take(rules.max_len.saturating_sub(kept)).collect();
        if insert.is_empty() && sel.is_empty() {
            return false;
        }
        if !merge || self.undo.is_empty() {
            self.undo.push(self.snap(value));
            if self.undo.len() > UNDO_STEPS {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        value.replace_range(sel.clone(), &insert);
        self.caret = sel.start + insert.len();
        self.anchor = self.caret;
        true
    }

    fn snap(&self, value: &str) -> Snap {
        Snap {
            value: value.to_string(),
            caret: self.caret,
            anchor: self.anchor,
        }
    }

    fn step(&mut self, value: &mut String, back: bool) -> bool {
        let now = self.snap(value);
        let (from, to) = if back {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        let Some(s) = from.pop() else { return false };
        to.push(now);
        *value = s.value;
        (self.caret, self.anchor) = (s.caret, s.anchor);
        true
    }
}

// newlines become spaces, other control characters go, and only digits stay when asked
fn clean<'s>(text: &'s str, rules: &EditRules) -> impl Iterator<Item = char> + 's {
    let digits = rules.digits_only;
    let mut after_cr = false;
    text.chars().filter_map(move |c| {
        let pair = std::mem::replace(&mut after_cr, c == '\r') && c == '\n';
        let c = match c {
            '\r' | '\n' | '\t' => ' ',
            c if c.is_control() => return None,
            c => c,
        };
        (!pair && (!digits || c.is_ascii_digit())).then_some(c)
    })
}

fn floor_boundary(s: &str, at: usize) -> usize {
    let mut at = at.min(s.len());
    while !s.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn prev_grapheme(s: &str, at: usize) -> usize {
    s[..at].grapheme_indices(true).next_back().map_or(0, |(i, _)| i)
}

fn next_grapheme(s: &str, at: usize) -> usize {
    at + s[at..].graphemes(true).next().map_or(0, str::len)
}

fn word_left(s: &str, at: usize) -> usize {
    s.unicode_word_indices()
        .map(|(i, _)| i)
        .take_while(|&i| i < at)
        .last()
        .unwrap_or(0)
}

fn word_right(s: &str, at: usize) -> usize {
    s.unicode_word_indices()
        .map(|(i, w)| i + w.len())
        .find(|&end| end > at)
        .unwrap_or(s.len())
}

// the word (or run of spaces or a mark) at a byte; at the very end, the last one
fn word_at(s: &str, at: usize) -> Range<usize> {
    let mut last = at..at;
    for (i, w) in s.split_word_bound_indices() {
        last = i..i + w.len();
        if last.contains(&at) {
            break;
        }
    }
    last
}

// what a field draws: the value, or one dot per character for a secret
fn shown(value: &str, secret: bool) -> Cow<'_, str> {
    if secret {
        Cow::Owned(value.graphemes(true).map(|_| DOT).collect())
    } else {
        Cow::Borrowed(value)
    }
}

fn to_shown(value: &str, at: usize, secret: bool) -> usize {
    if secret {
        value[..at].graphemes(true).count() * DOT.len_utf8()
    } else {
        at
    }
}

fn from_shown(value: &str, at: usize, secret: bool) -> usize {
    if secret {
        let n = at / DOT.len_utf8();
        value.grapheme_indices(true).nth(n).map_or(value.len(), |(i, _)| i)
    } else {
        at
    }
}

// what a key does in a field, some of it needing the laid out text
enum Step {
    Edit(EditAction),
    Line { end: bool, extend: bool },
    Vertical { down: bool, extend: bool },
    Submit,
    Cancel,
}

fn key_step(key: Key, mods: Mods, mac: bool) -> Option<Step> {
    // leave alt+arrow (back) and the like to the app
    if (!mac && (mods.alt || mods.logo)) || (mac && mods.ctrl) {
        return None;
    }
    let cmd = if mac { mods.logo } else { mods.ctrl };
    let word = if mac { mods.alt } else { mods.ctrl };
    let extend = mods.shift;
    Some(match key {
        Key::Left | Key::Right if mac && mods.logo => Step::Line {
            end: key == Key::Right,
            extend,
        },
        Key::Left => Step::Edit(EditAction::Move(
            if word { Motion::WordLeft } else { Motion::Left },
            extend,
        )),
        Key::Right => Step::Edit(EditAction::Move(
            if word { Motion::WordRight } else { Motion::Right },
            extend,
        )),
        Key::Home | Key::End => Step::Line {
            end: key == Key::End,
            extend,
        },
        Key::Up | Key::Down => Step::Vertical {
            down: key == Key::Down,
            extend,
        },
        Key::Backspace => Step::Edit(EditAction::Backspace { word }),
        Key::Delete => Step::Edit(EditAction::Delete { word }),
        Key::Enter => Step::Submit,
        Key::Escape => Step::Cancel,
        Key::Char(c) if cmd => Step::Edit(match (c, mods.shift) {
            ('a', _) => EditAction::SelectAll,
            ('c', _) => EditAction::Copy,
            ('x', _) => EditAction::Cut,
            ('v', _) => EditAction::Paste,
            ('z', false) => EditAction::Undo,
            ('z', true) => EditAction::Redo,
            ('y', _) if !mac => EditAction::Redo,
            _ => return None,
        }),
        _ => return None,
    })
}

// what a field draws this frame
pub(crate) struct FieldView {
    pub out: FieldOut,
    // the value or its dots, with any composition at the caret
    pub shown: String,
    // as laid out: no ellipsis, wrapped only when multi-line
    pub style: TextStyle,
    pub caret: Option<usize>,
    pub selection: Option<Range<usize>>,
    pub preedit: Option<Range<usize>>,
    pub scroll: (f32, f32),
    pub height: f32,
}

// a left press: the box under it, where, shift held, click count
type SelectPress = (Option<Id>, (f32, f32), bool, u8);

// one selected stretch of read-only text (El::selectable), and this frame's pointer and copy for it
#[derive(Default)]
pub(crate) struct Selecting {
    // the box, anchor and caret
    pub current: Option<(Id, usize, usize)>,
    pub press: Option<SelectPress>,
    pub held: Option<(Id, (f32, f32))>,
    pub copy: bool,
    pub copied: Option<String>,
    clicks: Clicks,
    drag_at: Option<(f32, f32)>,
}

impl Selecting {
    // called while painting a selectable text box; gives the range to highlight
    pub(crate) fn update(&mut self, id: Id, s: &str, mut hit: impl FnMut((f32, f32)) -> usize) -> Option<Range<usize>> {
        if let Some((_, at, shift, n)) = self.press.filter(|p| p.0 == Some(id)) {
            self.drag_at = Some(at);
            let b = hit(at);
            let anchor = self.current.filter(|c| shift && c.0 == id).map_or(b, |c| c.1);
            self.current = Some(match n {
                1 => (id, anchor, b),
                2 => {
                    let w = word_at(s, b);
                    (id, w.start, w.end)
                }
                _ => (id, 0, s.len()),
            });
        } else if let Some((_, at)) = self.held.filter(|h| h.0 == id && self.drag_at != Some(h.1)) {
            self.drag_at = Some(at);
            if let Some(c) = self.current.as_mut().filter(|c| c.0 == id) {
                c.2 = hit(at);
            }
        }
        let (_, a, c) = self.current.filter(|c| c.0 == id)?;
        let r = floor_boundary(s, a.min(c))..floor_boundary(s, a.max(c));
        if self.copy && !r.is_empty() {
            self.copied = Some(s[r.clone()].to_string());
        }
        (!r.is_empty()).then_some(r)
    }
}

impl Ui {
    // a left press this frame that landed on id, where and with what held
    fn press_on(&self, id: Id) -> Option<((f32, f32), Mods)> {
        self.input
            .buttons
            .iter()
            .find(|b| b.button == Button::Left && b.down && !(self.mac && b.mods.ctrl) && self.hot_at(b.at) == Some(id))
            .map(|b| (b.at, b.mods))
    }

    // read in begin(): presses, drags and Ctrl+C for selectable text
    pub(crate) fn select_input(&mut self) {
        self.select.press = None;
        self.select.copy = false;
        for i in 0..self.input.buttons.len() {
            let b = self.input.buttons[i];
            if b.button != Button::Left || !b.down || (self.mac && b.mods.ctrl) {
                continue;
            }
            let under = self.hot_at(b.at);
            let n = self.select.clicks.press(self.time, b.at);
            self.select.press = Some((under, b.at, b.mods.shift, n));
            if self.select.current.is_some_and(|c| Some(c.0) != under) {
                self.select.current = None;
            }
        }
        self.select.held = self.active.zip(self.input.pointer);
        if self.select.current.is_some() && !self.typing() {
            let cmd = |m: Mods| if self.mac { m.logo } else { m.ctrl };
            let copy = self
                .input
                .keys
                .iter()
                .position(|k| !k.used && k.key == Key::Char('c') && cmd(k.mods));
            if let Some(i) = copy {
                self.input.keys[i].used = true;
                self.select.copy = true;
            }
        }
    }

    // the value's byte under a point in the window
    fn field_hit(
        &mut self,
        value: &str,
        ed: &Editor,
        style: &TextStyle,
        r: Rect,
        at: (f32, f32),
        secret: bool,
    ) -> usize {
        let s = shown(value, secret);
        let b = self
            .text
            .hit(&s, style, at.0 - r.x + ed.scroll_x, at.1 - r.y + ed.scroll_y);
        from_shown(value, b, secret)
    }

    // the start or end of the caret's line, or the byte a line above or below it
    fn line_target(&mut self, value: &str, ed: &Editor, style: &TextStyle, secret: bool, step: &Step) -> usize {
        let s = shown(value, secret);
        let c = self.text.caret(&s, style, to_shown(value, ed.caret, secret));
        let mid = c.y + c.h / 2.0;
        let b = match *step {
            Step::Line { end, .. } => self.text.hit(&s, style, if end { 1.0e6 } else { -1.0e6 }, mid),
            Step::Vertical { down, .. } => {
                let y = if down { mid + c.h } else { mid - c.h };
                if y < 0.0 {
                    return 0;
                }
                if y > self.text.measure(&s, style).1 {
                    return value.len();
                }
                self.text.hit(&s, style, c.x, y)
            }
            _ => return ed.caret,
        };
        from_shown(value, b, secret)
    }

    // one frame of a text field: pointer, typing, keys and the input method, then what to draw
    pub(crate) fn field_frame(
        &mut self,
        id: Id,
        ed: &mut Editor,
        value: &mut String,
        opts: &FieldOpts<'_>,
    ) -> FieldView {
        let rules = EditRules {
            max_len: opts.max_len,
            digits_only: opts.digits_only,
            secret: opts.secret,
        };
        let secret = opts.secret;
        let mut out = FieldOut::default();
        let focused = self.is_focused(id);
        if focused && !ed.focused {
            ed.last_blink = self.time;
        }
        if !focused {
            ed.preedit = None;
        }
        ed.focused = focused;
        ed.clamp(value);
        let rect = self.rect(id);
        let mut style = opts.style.clone();
        style.max_lines = None;
        style.max_width = opts.multi_line.and(rect).map(|r| r.w.max(1.0));

        let mut steps = Vec::new();
        if let (Some((at, mods)), Some(r)) = (self.press_on(id), rect) {
            ed.drag_at = Some(at);
            let b = self.field_hit(value, ed, &style, r, at, secret);
            steps.push(Step::Edit(match ed.clicks.press(self.time, at) {
                1 if mods.shift => EditAction::Move(Motion::To(b), true),
                1 => EditAction::Select(b, b),
                2 if !secret => EditAction::SelectWord(b),
                _ => EditAction::SelectAll,
            }));
        } else if let (true, Some(mut at), Some(r)) = (self.active == Some(id), self.input.pointer, rect) {
            // dragging past either end of a one-line field scrolls it
            let past = if opts.multi_line.is_none() {
                (at.0 - r.x).min(0.0) + (at.0 - r.right()).max(0.0)
            } else {
                0.0
            };
            if past != 0.0 {
                ed.scroll_x = (ed.scroll_x + past * self.dt * 8.0).max(0.0);
                self.keep_moving();
                at.0 = at.0.clamp(r.x, r.right());
            }
            if past != 0.0 || ed.drag_at != Some(at) {
                ed.drag_at = Some(at);
                let b = self.field_hit(value, ed, &style, r, at, secret);
                steps.push(Step::Edit(EditAction::Move(Motion::To(b), true)));
            }
        }
        if focused {
            for typed in [&self.input.text, &self.input.commit] {
                if !typed.is_empty() {
                    steps.push(Step::Edit(EditAction::Type(typed.clone())));
                }
            }
            let pre = self.input.ime.as_ref().map(|p| (p.text.clone(), p.cursor));
            if pre != ed.preedit {
                steps.push(Step::Edit(EditAction::Preedit(pre.clone())));
            }
            // while composing, keys belong to the input method
            if pre.is_none() {
                for k in self.input.keys.iter_mut().filter(|k| !k.used) {
                    if let Some(step) = key_step(k.key, k.mods, self.mac) {
                        k.used = true;
                        steps.push(step);
                    }
                }
            }
        }
        for step in steps {
            let act = match step {
                Step::Edit(a) => a,
                Step::Submit => {
                    out.submitted = true;
                    continue;
                }
                Step::Cancel => {
                    out.cancelled = true;
                    self.blur();
                    continue;
                }
                Step::Line { end, extend } if opts.multi_line.is_none() => {
                    EditAction::Move(if end { Motion::End } else { Motion::Home }, extend)
                }
                Step::Line { extend, .. } | Step::Vertical { extend, .. } => {
                    EditAction::Move(Motion::To(self.line_target(value, ed, &style, secret, &step)), extend)
                }
            };
            out.changed |= ed.apply(value, act, &rules, &mut self.clipboard).changed;
            ed.last_blink = self.time;
        }

        let base = to_shown(value, ed.caret, secret);
        let mut text = shown(value, secret).into_owned();
        let (caret, selection, preedit) = match ed.preedit.as_ref().filter(|_| focused) {
            Some((t, cursor)) => {
                text.insert_str(base, t);
                let c = cursor.map_or(t.len(), |c| c.1.min(t.len()));
                (base + c, None, Some(base..base + t.len()))
            }
            None => {
                let a = to_shown(value, ed.anchor, secret);
                (base, (a != base).then(|| a.min(base)..a.max(base)), None)
            }
        };
        let line = style.line_px();
        let height = match (opts.multi_line, rect) {
            (Some(n), Some(_)) => {
                let lines = (self.text.measure(&text, &style).1 / line).round();
                lines.clamp(1.0, n.max(1) as f32) * line
            }
            _ => line,
        };
        // a multi-line box is sized from last frame's width, so one more frame follows a change
        if opts.multi_line.is_some() && (ed.height - height).abs() > 0.5 {
            self.keep_moving();
        }
        ed.height = height;
        if let Some(r) = rect {
            let c = self.text.caret(&text, &style, caret);
            let (w, h) = self.text.measure(&text, &style);
            if opts.multi_line.is_some() {
                ed.scroll_x = 0.0;
                ed.scroll_y = ed.scroll_y.min(c.y).max(c.bottom() - height);
                ed.scroll_y = ed.scroll_y.min(h - height).max(0.0);
            } else {
                ed.scroll_y = 0.0;
                ed.scroll_x = ed.scroll_x.min(c.x).max(c.x + CARET_W - r.w);
                ed.scroll_x = ed.scroll_x.min(w + CARET_W - r.w).max(0.0);
            }
            if focused {
                self.ime_area = Some(Rect::new(
                    r.x + c.x - ed.scroll_x,
                    r.y + c.y - ed.scroll_y,
                    CARET_W,
                    c.h,
                ));
            }
        }
        let blink = focused && selection.is_none();
        let on = blink && {
            let since = (self.time - ed.last_blink).max(0.0);
            self.wake_in(Duration::from_secs_f32(BLINK - since % BLINK));
            ((since / BLINK) as u32).is_multiple_of(2)
        };
        FieldView {
            out,
            shown: text,
            style,
            caret: on.then_some(caret),
            selection,
            preedit,
            scroll: (ed.scroll_x, ed.scroll_y),
            height,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{layout, ui_only};
    use crate::text::TextStyle;
    use crate::ui::{div, id};
    use crate::widgets::{FieldOpts, text_field};
    use std::time::Duration;

    #[derive(Default)]
    struct Fake(Option<String>);

    impl ClipboardLike for Fake {
        fn text(&mut self) -> Option<String> {
            self.0.clone()
        }
        fn set_text(&mut self, s: &str) -> bool {
            self.0 = Some(s.to_string());
            true
        }
    }

    fn rules() -> EditRules {
        EditRules::default()
    }

    // runs the actions on a fresh editor over value
    fn run(value: &str, rules: &EditRules, acts: Vec<EditAction>) -> (Editor, String) {
        let (mut ed, mut v, mut clip) = (Editor::default(), value.to_string(), Fake::default());
        for a in acts {
            ed.apply(&mut v, a, rules, &mut clip);
        }
        (ed, v)
    }

    fn mv(m: Motion) -> EditAction {
        EditAction::Move(m, false)
    }

    #[test]
    fn type_and_move() {
        let acts = vec![
            mv(Motion::End),
            mv(Motion::Left),
            EditAction::Move(Motion::Left, true),
            EditAction::Type("X".into()),
        ];
        assert_eq!(run("abc", &rules(), acts).1, "aXc");
    }

    #[test]
    fn word_jump_back() {
        let (ed, _) = run("hello world", &rules(), vec![mv(Motion::End), mv(Motion::WordLeft)]);
        assert_eq!(ed.caret, 6);
    }

    #[test]
    fn backspace_removes_whole_grapheme() {
        let acts = vec![mv(Motion::End), EditAction::Backspace { word: false }];
        assert_eq!(run("e\u{301}", &rules(), acts).1, "");
    }

    #[test]
    fn emoji_family_is_one_grapheme() {
        let family = "a👨\u{200d}👩\u{200d}👧b";
        let (ed, v) = run(
            family,
            &rules(),
            vec![mv(Motion::Home), mv(Motion::Right), mv(Motion::Right)],
        );
        assert_eq!(ed.caret, family.len() - 1);
        let acts = vec![mv(Motion::End), mv(Motion::Left), EditAction::Backspace { word: false }];
        assert_eq!((v.as_str(), run(family, &rules(), acts).1.as_str()), (family, "ab"));
    }

    #[test]
    fn max_len_cuts_paste() {
        let r = EditRules { max_len: 5, ..rules() };
        let (mut ed, mut v, mut clip) = (Editor::default(), String::new(), Fake(Some("abcdefg".into())));
        ed.apply(&mut v, EditAction::Paste, &r, &mut clip);
        assert_eq!(v, "abcde");
        ed.apply(&mut v, EditAction::Type("z".into()), &r, &mut clip);
        assert_eq!(v, "abcde");
    }

    #[test]
    fn digits_only_filters() {
        let r = EditRules {
            digits_only: true,
            ..rules()
        };
        assert_eq!(run("", &r, vec![EditAction::Type("a1b2 3".into())]).1, "123");
    }

    #[test]
    fn newlines_become_spaces() {
        let (mut ed, mut v, mut clip) = (Editor::default(), String::new(), Fake(Some("a\nb\r\nc".into())));
        ed.apply(&mut v, EditAction::Paste, &rules(), &mut clip);
        assert_eq!(v, "a b c");
    }

    #[test]
    fn undo_redo() {
        let (mut ed, mut v, mut clip) = (Editor::default(), String::new(), Fake::default());
        let r = rules();
        ed.apply(&mut v, EditAction::Type("ab".into()), &r, &mut clip);
        ed.apply(&mut v, EditAction::Backspace { word: false }, &r, &mut clip);
        assert_eq!(v, "a");
        ed.apply(&mut v, EditAction::Undo, &r, &mut clip);
        assert_eq!((v.as_str(), ed.caret, ed.anchor), ("ab", 2, 2));
        ed.apply(&mut v, EditAction::Undo, &r, &mut clip);
        assert_eq!(v, "");
        ed.apply(&mut v, EditAction::Redo, &r, &mut clip);
        ed.apply(&mut v, EditAction::Redo, &r, &mut clip);
        assert_eq!(v, "a");
        assert!(!ed.apply(&mut v, EditAction::Redo, &r, &mut clip).changed);
        ed.apply(&mut v, EditAction::Move(Motion::Home, false), &r, &mut clip);
        ed.apply(&mut v, EditAction::Delete { word: false }, &r, &mut clip);
        assert_eq!(v, "");
        ed.apply(&mut v, EditAction::Undo, &r, &mut clip);
        assert_eq!((v.as_str(), ed.caret, ed.anchor), ("a", 0, 0));
    }

    #[test]
    fn typing_merges_into_one_undo() {
        let (mut ed, mut v, mut clip) = (Editor::default(), String::new(), Fake::default());
        for c in ["h", "e", "y"] {
            ed.apply(&mut v, EditAction::Type(c.into()), &rules(), &mut clip);
        }
        ed.apply(&mut v, EditAction::Undo, &rules(), &mut clip);
        assert_eq!(v, "");
    }

    #[test]
    fn preedit_does_not_change_value() {
        let (mut ed, mut v, mut clip) = (Editor::default(), String::new(), Fake::default());
        let r = rules();
        ed.apply(&mut v, EditAction::Preedit(Some(("にほ".into(), None))), &r, &mut clip);
        assert_eq!(v, "");
        assert!(ed.preedit.is_some());
        ed.apply(&mut v, EditAction::Type("日本".into()), &r, &mut clip);
        assert_eq!((v.as_str(), ed.preedit.is_none()), ("日本", true));
    }

    #[test]
    fn copy_cut_paste_with_fake_clipboard() {
        let (mut ed, mut v, mut clip) = (Editor::default(), "hello world".to_string(), Fake::default());
        let r = rules();
        ed.apply(&mut v, EditAction::Select(0, 5), &r, &mut clip);
        ed.apply(&mut v, EditAction::Copy, &r, &mut clip);
        assert_eq!((clip.0.as_deref(), v.as_str()), (Some("hello"), "hello world"));
        ed.apply(&mut v, EditAction::Cut, &r, &mut clip);
        assert_eq!(v, " world");
        ed.apply(&mut v, mv(Motion::End), &r, &mut clip);
        ed.apply(&mut v, EditAction::Paste, &r, &mut clip);
        assert_eq!(v, " worldhello");
    }

    #[test]
    fn secret_field_hides_and_never_copies() {
        assert_eq!(shown("e\u{301}ab", true), "•••");
        assert_eq!(from_shown("e\u{301}ab", to_shown("e\u{301}ab", 3, true), true), 3);
        let r = EditRules {
            secret: true,
            ..rules()
        };
        let (mut ed, mut v, mut clip) = (Editor::default(), "token".to_string(), Fake::default());
        ed.apply(&mut v, EditAction::SelectAll, &r, &mut clip);
        ed.apply(&mut v, EditAction::Copy, &r, &mut clip);
        ed.apply(&mut v, EditAction::Cut, &r, &mut clip);
        assert_eq!((clip.0, v.as_str()), (None, "token"));
    }

    #[test]
    fn select_all_then_type_replaces() {
        let acts = vec![EditAction::SelectAll, EditAction::Type("new".into())];
        assert_eq!(run("old text", &rules(), acts).1, "new");
    }

    #[test]
    fn caret_blink_schedules_wake_not_frames() {
        let mut ui = ui_only();
        let field = id("field");
        let mut value = String::from("abc");
        ui.focus(field);
        let mut frame = |ui: &mut Ui| {
            layout(ui, 300.0, 100.0, |ui| {
                let opts = FieldOpts {
                    style: TextStyle::albert(17.0, 500),
                    ..FieldOpts::default()
                };
                div().child(text_field(ui, field, &mut value, opts).0)
            })
        };
        frame(&mut ui);
        let end = frame(&mut ui);
        assert!(!end.moving);
        let wake = end.wake.expect("a blinking caret asks to be woken");
        assert!((wake.as_secs_f32() - 0.53).abs() < 0.002, "{wake:?}");
        assert!(ui.ime_area.is_some());
        crate::testing::advance(&mut ui, 600);
        let end = frame(&mut ui);
        assert!(!end.moving && end.wake.is_some_and(|w| w < Duration::from_millis(530)));
    }

    #[test]
    fn selectable_text_double_click_takes_a_word() {
        use crate::testing::{pointer, press, release};
        let mut ui = ui_only();
        let t = id("words");
        let style = TextStyle::albert(17.0, 500);
        let build = |_: &mut Ui| div().child(crate::ui::text("hello world", style.clone()).selectable(t));
        let click = |ui: &mut Ui, x: f32| {
            pointer(ui, x, 8.0);
            press(ui, crate::ui::Mods::default());
            release(ui);
            layout(ui, 300.0, 100.0, build);
        };
        layout(&mut ui, 300.0, 100.0, build);
        let x = ui.text.measure("hello wo", &style).0;
        click(&mut ui, x);
        click(&mut ui, x);
        assert_eq!(ui.select.current, Some((t, 6, 11)));
        crate::testing::advance(&mut ui, 1000);
        click(&mut ui, 250.0);
        assert_eq!(ui.select.current, None);
    }

    #[test]
    fn select_all_from_outside_replaces_on_typing() {
        let mut ui = ui_only();
        let field = id("field");
        let mut value = String::from("old text");
        ui.focus(field);
        let frame = |ui: &mut Ui, value: &mut String| {
            layout(ui, 300.0, 100.0, |ui| {
                div().child(text_field(ui, field, value, FieldOpts::default()).0)
            })
        };
        frame(&mut ui, &mut value);
        ui.select_all(field);
        frame(&mut ui, &mut value);
        crate::testing::type_text(&mut ui, "new");
        frame(&mut ui, &mut value);
        assert_eq!(value, "new");
    }
}
