// Adapted from Mochy Desktop (https://github.com/ryukeicii/Mochy-Desktop), GPL-3.0.
// the element tree's frame state: who's under the pointer, presses and clicks, what's animating, and memory between frames

mod anim;
mod drag;
pub(crate) mod edit;
mod focus;
pub(crate) mod input;
mod layout;
mod overlay;
mod scroll;

pub use anim::{Curve, Motion, Move, Spring, Tween, marquee_offset};
pub use drag::Reorder;
pub use focus::{Shortcut, key_caps};
pub use input::{Key, Mods};
pub use layout::{El, Painter, col, div, icon, image, marquee, paint, row, spacer, spans, text};
pub use overlay::{Anchor, Overlay};
pub use scroll::{VirtualList, scrollbar_id, thumb_len};

use crate::gfx::{Color, Rect, Scene};
use crate::icons::Icons;
use crate::images::ImageCache;
use crate::text::TextSystem;
use crate::theme::Theme;
use crate::window::Clipboard;
use anim::{Anims, Pending, color4};
use input::{Button, Input};
use scroll::{Axis, Pan, Scroll, Swipe};
use std::any::Any;
use std::collections::HashMap;
use std::time::Duration;

pub type Id = u64;

#[inline]
#[allow(clippy::chunks_exact_to_as_chunks)] // the remainder() tail is used
fn hash_str(name: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let bytes = name.as_bytes();
    let mut chunks = bytes.chunks_exact(8);
    for chunk in &mut chunks {
        h = (h ^ u64::from_ne_bytes(chunk.try_into().unwrap())).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    for &b in chunks.remainder() {
        h = (h ^ b as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    h ^ (bytes.len() as u64).rotate_left(32)
}

pub fn id(name: &str) -> Id {
    let h = hash_str(name);
    h ^ (h >> 32)
}

pub fn id_at(name: &str, i: usize) -> Id {
    let h = (hash_str(name) ^ i as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
    h ^ (h >> 32)
}

pub fn id_pair(name: &str, a: usize, b: usize) -> Id {
    let h = (hash_str(name) ^ a as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
    let h = (h ^ b as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
    h ^ (h >> 32)
}

// a second id from the same box, so one element can run several animations without them sharing a key
pub fn sub(base: Id, part: u64) -> Id {
    base.wrapping_mul(0x9e37_79b9_7f4a_7c15).wrapping_add(part)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cursor {
    #[default]
    Default,
    Pointer,
    Text,
    Grab,
    Grabbing,
    NotAllowed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Top,
    Right,
    Bottom,
    Left,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Button,
    Link,
    Toggle,
    Slider,
    TextInput,
    Heading,
    List,
    ListItem,
    Menu,
    MenuItem,
    Dialog,
    Tab,
    Image,
    Label,
    Group,
    ProgressBar,
}

// a grid track; MinZeroFr is minmax(0, Nfr)
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Track {
    Px(f32),
    Fr(f32),
    Auto,
    MinZeroFr(f32),
}

// a box from the last frame that takes the pointer, in paint order so the last one is on top
#[derive(Clone, Copy, Debug)]
pub(crate) struct Hit {
    pub id: Option<Id>,
    // the part that can be pointed at after clipping, and the whole box
    pub rect: Rect,
    pub full: Rect,
    pub passive: bool,
    pub cursor: Option<Cursor>,
    pub drag: bool,
    // a scroll view, which the wheel lands on
    pub scroll: Option<Axis>,
    // a Tab stop, and the scroll view it sits in
    pub stop: bool,
    pub in_scroll: Option<Id>,
}

impl Hit {
    // takes clicks, so nothing under it gets them
    fn solid(&self) -> bool {
        self.clickable() || self.drag
    }

    fn clickable(&self) -> bool {
        self.id.is_some() && !self.passive
    }
}

// what a finished frame needs next: frames straight away while something moves, or one wake later
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameEnd {
    pub moving: bool,
    pub wake: Option<Duration>,
}

// two clicks on one box this close in time and space make a double click
const DOUBLE_CLICK: f32 = 0.5;
const DOUBLE_SLOP: f32 = 6.0;

pub struct Ui {
    pub images: ImageCache,
    pub clipboard: Clipboard,
    pub(crate) text: TextSystem,
    pub(crate) icons: Icons,
    pub(crate) input: Input,
    pub(crate) mac: bool,
    // the clock tests move instead of waiting
    pub(crate) fake_clock: f32,
    theme: Theme,
    reduce: bool,
    time: f32,
    dt: f32,
    hits: Vec<Hit>,
    next_hits: Vec<Hit>,
    hot: Option<Id>,
    active: Option<Id>,
    clicked: Option<Id>,
    back: bool,
    double: Option<Id>,
    context: Option<Id>,
    press_mods: Mods,
    last_click: Option<(f32, (f32, f32), Id)>,
    cursor: Cursor,
    cursor_set: Option<Cursor>,
    memory: HashMap<Id, (u64, Box<dyn Any>)>,
    frame_id: u64,
    anims: Anims,
    marquees: HashMap<Id, (f32, bool)>,
    moving: bool,
    wake: Option<f32>,
    engine: layout::Engine,
    scrolls: HashMap<Id, Scroll>,
    zoom_zones: Vec<Id>,
    swipe: Option<Swipe>,
    pan: Option<Pan>,
    forward: bool,
    // a scrollbar being dragged: its scroll view and where on the thumb it was grabbed
    bar_drag: Option<(Id, f32)>,
    // the window's size in logical px, for a virtual list's first frame
    size: (f32, f32),
    focus: Option<Id>,
    // the last key or pointer press decides whether the ring shows
    kbd: bool,
    ring_at: Option<Rect>,
    // text fields marked last frame and this one, so a field's focus holds plain keys back
    fields: Vec<Id>,
    next_fields: Vec<Id>,
    // read-only text selected with the pointer
    select: edit::Selecting,
    // a field the app asked to select all of, taken when that field next draws
    select_all: Option<Id>,
    // the focused field's caret this frame, where the input method's window goes
    pub(crate) ime_area: Option<Rect>,
    ov: overlay::Overlays,
    // the accessibility tree of the last painted frame; None while no screen reader is on
    pub(crate) a11y: Option<crate::a11y::Collector>,
    // values a screen reader typed or dragged to, taken by the slider or field they were for
    pub(crate) a11y_set: Vec<(Id, crate::a11y::SetTo)>,
}

impl Ui {
    pub(crate) fn new(text: TextSystem, images: ImageCache, mac: bool) -> Self {
        Self {
            images,
            clipboard: Clipboard::new(),
            text,
            icons: Icons::new(),
            input: Input::default(),
            mac,
            fake_clock: 0.0,
            theme: Theme::default(),
            reduce: false,
            time: 0.0,
            dt: 1.0 / 60.0,
            hits: Vec::new(),
            next_hits: Vec::new(),
            hot: None,
            active: None,
            clicked: None,
            back: false,
            double: None,
            context: None,
            press_mods: Mods::default(),
            last_click: None,
            cursor: Cursor::Default,
            cursor_set: None,
            memory: HashMap::new(),
            frame_id: 0,
            anims: Anims::default(),
            marquees: HashMap::new(),
            moving: false,
            wake: None,
            engine: layout::Engine::default(),
            scrolls: HashMap::new(),
            zoom_zones: Vec::new(),
            swipe: None,
            pan: None,
            forward: false,
            bar_drag: None,
            size: (0.0, 0.0),
            focus: None,
            kbd: false,
            ring_at: None,
            fields: Vec::new(),
            next_fields: Vec::new(),
            select: edit::Selecting::default(),
            select_all: None,
            ime_area: None,
            ov: overlay::Overlays::default(),
            a11y: None,
            a11y_set: Vec::new(),
        }
    }

    // the topmost box at a point that takes clicks
    fn solid_at(&self, x: f32, y: f32) -> Option<&Hit> {
        self.hits.iter().rev().find(|h| h.solid() && h.rect.contains(x, y))
    }

    fn hot_at(&self, at: (f32, f32)) -> Option<Id> {
        self.solid_at(at.0, at.1).filter(|h| h.clickable()).and_then(|h| h.id)
    }

    // reads this frame's input against last frame's boxes, so whatever was drawn on top decides hover and clicks
    pub(crate) fn begin(&mut self, time: f32, size: (f32, f32)) {
        self.size = size;
        self.frame_id = self.frame_id.wrapping_add(1);
        self.dt = (time - self.time).clamp(0.0, 0.25);
        self.time = time;
        self.moving = false;
        self.wake = None;
        self.cursor_set = None;
        self.ring_at = None;
        self.ime_area = None;
        self.a11y_set.clear();
        if let Some(a) = &mut self.a11y {
            a.clear(size);
        }
        let pointer = self.input.pointer;
        self.hot = pointer.and_then(|p| self.hot_at(p));
        self.cursor = pointer
            .and_then(|(x, y)| {
                self.hits
                    .iter()
                    .rev()
                    .find(|h| (h.solid() || h.cursor.is_some()) && h.rect.contains(x, y))
            })
            .map_or(Cursor::Default, |h| {
                h.cursor.unwrap_or(if h.clickable() {
                    Cursor::Pointer
                } else {
                    Cursor::Default
                })
            });

        self.clicked = None;
        self.back = false;
        self.forward = false;
        self.double = None;
        self.context = None;
        for i in 0..self.input.buttons.len() {
            let ev = self.input.buttons[i];
            let under = self.hot_at(ev.at);
            match (ev.button, ev.down) {
                // ctrl-click is the mac's right click
                (Button::Left, true) if self.mac && ev.mods.ctrl => self.context = under,
                (Button::Left, true) => {
                    self.active = under;
                    self.press_mods = ev.mods;
                }
                (Button::Left, false) => {
                    if self.active.is_some() && self.active == under {
                        self.clicked = self.active;
                        self.note_click(ev.at);
                    }
                    self.active = None;
                }
                (Button::Right, true) => self.context = under,
                (Button::Back, true) => self.back = true,
                (Button::Forward, true) => self.forward = true,
                _ => {}
            }
        }
        self.focus_input();
        self.select_input();
        self.scroll_input();
        self.overlay_input();
    }

    fn note_click(&mut self, at: (f32, f32)) {
        let Some(id) = self.clicked else { return };
        let double = self.last_click.is_some_and(|(t, p, last)| {
            last == id && self.time - t < DOUBLE_CLICK && (at.0 - p.0).hypot(at.1 - p.1) < DOUBLE_SLOP
        });
        if double {
            self.double = Some(id);
            self.last_click = None;
        } else {
            self.last_click = Some((self.time, at, id));
        }
    }

    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    pub fn set_theme(&mut self, t: Theme) {
        self.theme = t;
    }

    pub fn reduce_motion(&self) -> bool {
        self.reduce
    }

    pub fn set_reduce_motion(&mut self, on: bool) {
        self.reduce = on;
        self.images.set_reduce_motion(on);
    }

    // seconds since the window opened
    pub fn time(&self) -> f32 {
        self.time
    }

    // seconds since the last frame
    pub fn dt(&self) -> f32 {
        self.dt
    }

    pub fn mac(&self) -> bool {
        self.mac
    }

    // the topmost box under the pointer, or a passive box the pointer is in
    pub fn hovered(&self, id: Id) -> bool {
        if self.hot == Some(id) {
            return true;
        }
        let Some((x, y)) = self.input.pointer else { return false };
        self.hits
            .iter()
            .any(|h| h.passive && h.id == Some(id) && h.rect.contains(x, y))
    }

    pub fn pressed(&self, id: Id) -> bool {
        self.active == Some(id) && self.hot == Some(id)
    }

    // the left button went down on this box and is still down, wherever the pointer has gone since (a drag)
    // the box that has the keyboard, for the accessibility tree
    pub(crate) fn focused(&self) -> Option<Id> {
        self.focus
    }

    pub fn held(&self, id: Id) -> bool {
        self.active == Some(id)
    }

    // counts as a click on this box this frame, for what acts for a click (Enter on a dialog's main button)
    pub(crate) fn click(&mut self, id: Id) {
        self.clicked = Some(id);
    }

    // forgets this frame's click and Enter, when they were meant for something that has just gone
    pub fn drop_answer(&mut self) {
        self.clicked = None;
        self.consume_key(Key::Enter);
    }

    // the mouse's back button (button 4) went down this frame, or two fingers swiped right
    pub fn back_pressed(&self) -> bool {
        self.back
    }

    // the same for the forward button (button 5) and a swipe left
    pub fn forward_pressed(&self) -> bool {
        self.forward
    }

    // pressed and let go on the same box, this frame
    pub fn clicked(&self, id: Id) -> bool {
        self.clicked == Some(id)
    }

    pub fn double_clicked(&self, id: Id) -> bool {
        self.double == Some(id)
    }

    // a right click, or ctrl-click on macos
    pub fn context_clicked(&self, id: Id) -> bool {
        self.context == Some(id)
    }

    // the modifiers held at the last press
    pub fn press_mods(&self) -> Mods {
        self.press_mods
    }

    pub fn pointer(&self) -> Option<(f32, f32)> {
        self.input.pointer
    }

    // where a box with this id was drawn last frame, whole and unclipped
    pub fn rect(&self, id: Id) -> Option<Rect> {
        self.hits.iter().rev().find(|h| h.id == Some(id)).map(|h| h.full)
    }

    // the cursor the window shows: set this frame, or from the box under the pointer
    pub fn cursor(&self) -> Cursor {
        self.cursor_set.unwrap_or(self.cursor)
    }

    pub fn set_cursor(&mut self, c: Cursor) {
        self.cursor_set = Some(c);
    }

    // whether a press at this point lands on an empty part of a drag_window() box
    pub(crate) fn drag_at(&self, x: f32, y: f32) -> bool {
        self.solid_at(x, y).is_some_and(|h| h.drag && !h.clickable())
    }

    fn pend(&mut self, p: Pending) {
        match p {
            Pending::Done => {}
            Pending::Moving => self.moving = true,
            Pending::WakeIn(s) => self.wake = Some(self.wake.map_or(s, |w| w.min(s))),
        }
    }

    // eases toward target; a new target starts from wherever it is, and the first value lands at once
    pub fn anim(&mut self, id: Id, target: f32, tween: Tween) -> f32 {
        let (v, p) = self.anims.get(id, [target, 0.0, 0.0, 0.0], tween, self.time);
        self.pend(p);
        v[0]
    }

    // 0 to 1 and back as on flips
    pub fn flag(&mut self, id: Id, on: bool, tween: Tween) -> f32 {
        self.anim(id, if on { 1.0 } else { 0.0 }, tween)
    }

    pub fn anim_color(&mut self, id: Id, target: Color, tween: Tween) -> Color {
        let (v, p) = self.anims.get(id, color4(target), tween, self.time);
        self.pend(p);
        Color::rgba(v[0], v[1], v[2], v[3])
    }

    pub fn spring(&mut self, id: Id, target: f32, stiffness: f32, ratio: f32) -> f32 {
        let (x, moving) = self.anims.spring(id, target, stiffness, ratio, self.dt);
        self.moving |= moving;
        x
    }

    // whether this spring is alive, so a caller can tell a box that just came into view
    pub fn has_spring(&self, id: Id) -> bool {
        self.anims.has_spring(id)
    }

    // spring, but one that isn't alive yet starts at `from`
    pub fn spring_from(&mut self, id: Id, from: f32, target: f32, stiffness: f32, ratio: f32) -> f32 {
        let (x, moving) = self.anims.spring_from(id, from, target, stiffness, ratio, self.dt);
        self.moving |= moving;
        x
    }

    // puts a spring at rest on x, alive this frame
    pub fn set_spring(&mut self, id: Id, x: f32) {
        self.anims.set_spring(id, x);
    }

    // moves a live spring's position without touching its speed, to follow a jump of the view
    pub fn shift_spring(&mut self, id: Id, by: f32) {
        self.anims.shift_spring(id, by);
    }

    // a value this element keeps from frame to frame, made fresh the first time it's asked for
    pub fn memory<T: Default + 'static>(&mut self, id: Id) -> &mut T {
        let frame = self.frame_id;
        let slot = self.memory.entry(id).or_insert_with(|| (frame, Box::new(T::default())));
        slot.0 = frame;
        if !slot.1.is::<T>() {
            slot.1 = Box::new(T::default());
        }
        slot.1.downcast_mut::<T>().expect("just made the right kind")
    }

    // something drawn by hand is still moving, so another frame is wanted
    pub fn keep_moving(&mut self) {
        self.moving = true;
    }

    // the width and height text takes on one line, in logical pixels
    pub fn measure_text(&mut self, s: &str, style: &crate::TextStyle) -> (f32, f32) {
        self.text.measure(s, style)
    }

    // one frame after this long, without drawing in between
    pub fn wake_in(&mut self, after: Duration) {
        self.pend(Pending::WakeIn(after.as_secs_f32()));
    }

    // lays root out to fill rect and paints it into scene; its boxes take the pointer next frame
    pub(crate) fn paint(&mut self, root: El<'_>, scene: &mut Scene, rect: Rect) {
        let mut hits = std::mem::take(&mut self.next_hits);
        let mut scrolls = std::mem::take(&mut self.scrolls);
        self.paint_into(root, scene, rect, Some(&mut hits), &mut scrolls);
        self.next_hits = hits;
        self.scrolls = scrolls;
        self.paint_overlays(scene, rect);
    }

    // painted, but its boxes take no pointer (an offscreen picture)
    pub(crate) fn paint_offscreen(&mut self, root: El<'_>, scene: &mut Scene, rect: Rect) {
        // at the window's scroll offsets, keeping none of what it measures
        let mut scrolls = self.scrolls.clone();
        self.paint_into(root, scene, rect, None, &mut scrolls);
    }

    fn paint_into(
        &mut self,
        root: El<'_>,
        scene: &mut Scene,
        rect: Rect,
        hits: Option<&mut Vec<Hit>>,
        scrolls: &mut HashMap<Id, Scroll>,
    ) {
        let hits_on = hits.is_some();
        // a field being typed in shows its caret instead
        let ring = self.kbd && !self.typing();
        let mut painter = Painter {
            scene,
            text: &mut self.text,
            icons: &self.icons,
            images: &mut self.images,
            theme: &self.theme,
            time: self.time,
        };
        let mut frame = layout::Frame {
            hits,
            scrolls,
            marquees: &mut self.marquees,
            reduce: self.reduce,
            moving: false,
            wake: None,
            a11y: if hits_on { self.a11y.as_mut() } else { None },
            focus: if hits_on { self.focus } else { None },
            ring,
            ring_at: None,
            select: if hits_on { Some(&mut self.select) } else { None },
            tips: Vec::new(),
        };
        self.engine.run(root, rect, &mut painter, &mut frame);
        let (moving, wake) = (frame.moving, frame.wake);
        self.ov.take_tips(frame.tips);
        if frame.ring_at.is_some() {
            self.ring_at = frame.ring_at;
        }
        if let Some(t) = self.select.copied.take() {
            self.clipboard.set_text(&t);
        }
        self.moving |= moving;
        if let Some(w) = wake {
            self.pend(Pending::WakeIn(w));
        }
    }

    // closes the frame: this frame's boxes take the pointer from now on
    pub fn end(&mut self) -> FrameEnd {
        std::mem::swap(&mut self.hits, &mut self.next_hits);
        self.next_hits.clear();
        self.blur_on_esc();
        self.ov.end_frame();
        std::mem::swap(&mut self.fields, &mut self.next_fields);
        self.next_fields.clear();
        self.input.end_frame();
        self.anims.end_frame();
        self.marquees.retain(|_, (_, seen)| std::mem::take(seen));
        // the boxes moved under a still pointer, so one more frame shows the right hover
        if self.input.pointer.and_then(|p| self.hot_at(p)) != self.hot {
            self.moving = true;
        }
        if self.frame_id.is_multiple_of(120) || self.memory.len() > 256 {
            let now = self.frame_id;
            self.memory.retain(|_, (seen, _)| now.wrapping_sub(*seen) <= 120);
        }
        FrameEnd {
            moving: self.moving,
            wake: if self.moving {
                None
            } else {
                self.wake.map(|s| Duration::from_secs_f32(s.max(0.0)))
            },
        }
    }
}
