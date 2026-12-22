// Adapted from Mochy Desktop (https://github.com/ryukeicii/Mochy-Desktop), GPL-3.0.
// the element tree a frame is described in, laid out with taffy (css flexbox and grid) and painted into the scene

use super::anim::{MARQUEE_GAP, marquee_state};
use super::scroll::{Axis, Scroll, paint_scrollbar};
use super::{Cursor, Hit, Id, Role, Side, Track};
use crate::gfx::{Backdrop, Color, Fill, Glow, Layer, Mask, Rect, Scene, Shadow};
use crate::icons::Icons;
use crate::images::{Fit, ImageCache, Img, fit_uv};
use crate::path::{Path, PathStyle};
use crate::text::{Span, TextStyle, TextSystem};
use crate::theme::Theme;
use std::borrow::Cow;
use std::collections::HashMap;
use taffy::compute_leaf_layout;
use taffy::prelude::*;
use taffy::{Overflow, Point};

// what painting code is handed
pub struct Painter<'p> {
    pub scene: &'p mut Scene,
    pub text: &'p mut TextSystem,
    pub icons: &'p Icons,
    pub images: &'p mut ImageCache,
    pub theme: &'p Theme,
    pub time: f32,
}

type PaintFn<'a> = Box<dyn FnOnce(&mut Painter<'_>, Rect) + 'a>;

enum Content<'a> {
    None,
    Text(Cow<'a, str>, TextStyle),
    Spans(Vec<Span>, TextStyle),
    Marquee(Id, Cow<'a, str>, TextStyle),
    Icon(&'static str, Color),
    Image(Option<Img>, Fit),
    Paint(PaintFn<'a>),
}

// width, colour, and the dash and gap when dashed
type Border = (f32, Color, Option<(f32, f32)>);

#[derive(Clone, Copy)]
struct Radial {
    radius: (f32, f32),
    at: (f32, f32),
    inner: Color,
    outer: Color,
}

#[derive(Clone)]
struct Look {
    fill: Option<Fill>,
    gradient: Option<(f32, Vec<(f32, Color)>)>,
    // ellipse radii, centre as fractions of the box, inner and outer colour
    radial: Option<Radial>,
    radii: [f32; 4],
    circle: bool,
    border: Option<Border>,
    // top, right, bottom, left
    hairlines: [Option<Color>; 4],
    ring: Option<(f32, f32, Color)>,
    shadows: Vec<Shadow>,
    opacity: f32,
    backdrop: Option<Backdrop>,
    // group effects, drawn through a layer
    group_opacity: f32,
    blur: f32,
    glow: Option<Glow>,
    masks: Vec<Mask>,
    saturation: f32,
    brightness: f32,
    scale: f32,
    translate: (f32, f32),
    pivot: (f32, f32),
    clip: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            fill: None,
            gradient: None,
            radial: None,
            radii: [0.0; 4],
            circle: false,
            border: None,
            hairlines: [None; 4],
            ring: None,
            shadows: Vec::new(),
            opacity: 1.0,
            backdrop: None,
            group_opacity: 1.0,
            blur: 0.0,
            glow: None,
            masks: Vec::new(),
            saturation: 1.0,
            brightness: 1.0,
            scale: 1.0,
            translate: (0.0, 0.0),
            pivot: (0.5, 0.5),
            clip: false,
        }
    }
}

impl Look {
    fn layered(&self) -> bool {
        self.group_opacity < 1.0
            || self.blur > 0.0
            || self.glow.is_some()
            || !self.masks.is_empty()
            || self.saturation != 1.0
            || self.brightness != 1.0
    }

    fn radii_for(&self, rect: Rect) -> [f32; 4] {
        if self.circle {
            [rect.w.min(rect.h) / 2.0; 4]
        } else {
            self.radii
        }
    }
}

// what the accessibility tree reads
#[derive(Clone, Default)]
struct Meaning {
    role: Option<Role>,
    label: Option<String>,
    value: Option<String>,
    toggled: Option<bool>,
    // min, max and step of a slider
    range: Option<(f64, f64, f64)>,
}

// a hover hint on a box: its words, optional key caps and the side it opens on
#[derive(Clone)]
pub(crate) struct Tip {
    pub text: String,
    pub keys: Option<String>,
    pub side: Side,
}

// a box with a hint, as painted this frame
pub(crate) struct TipReq {
    pub id: Id,
    pub rect: Rect,
    pub tip: Tip,
}

// one box: its css style, how it looks, what's inside, and how it takes the pointer
pub struct El<'a> {
    style: Style,
    look: Look,
    content: Content<'a>,
    children: Vec<El<'a>>,
    id: Option<Id>,
    passive: bool,
    focusable: bool,
    ring_inside: bool,
    disabled: bool,
    cursor: Option<Cursor>,
    z: i32,
    drag: bool,
    meaning: Meaning,
    scroll: Option<(Id, Axis)>,
    scrollbar: bool,
    bar_clear: (f32, f32),
    sticky: Option<f32>,
    selectable: Option<Id>,
    tip: Option<Tip>,
}

// every box is relatively positioned, so an absolute child sits against its own parent
pub fn div<'a>() -> El<'a> {
    El {
        style: Style {
            position: Position::Relative,
            ..Style::default()
        },
        look: Look::default(),
        content: Content::None,
        children: Vec::new(),
        id: None,
        passive: false,
        focusable: false,
        ring_inside: false,
        disabled: false,
        cursor: None,
        z: 0,
        drag: false,
        meaning: Meaning::default(),
        scroll: None,
        scrollbar: true,
        bar_clear: (0.0, 0.0),
        sticky: None,
        selectable: None,
        tip: None,
    }
}

// a row with its children centred across it, the way nearly every row is set up
pub fn row<'a>() -> El<'a> {
    div().flex_row().align_center()
}

pub fn col<'a>() -> El<'a> {
    div().flex_col()
}

// takes the room left in a row or column
pub fn spacer<'a>() -> El<'a> {
    div().grow(1.0)
}

// wraps to its box like css text; style.lines(1) keeps it on one line ending in an ellipsis
pub fn text<'a>(s: impl Into<Cow<'a, str>>, style: TextStyle) -> El<'a> {
    El {
        content: Content::Text(s.into(), style),
        ..div()
    }
}

pub fn spans<'a>(spans: Vec<Span>, style: TextStyle) -> El<'a> {
    El {
        content: Content::Spans(spans, style),
        ..div()
    }
}

// one line of text that, when wider than its box, scrolls slowly over and over
pub fn marquee<'a>(id: Id, s: impl Into<Cow<'a, str>>, style: TextStyle) -> El<'a> {
    El {
        content: Content::Marquee(id, s.into(), style.lines(1)),
        ..div()
    }
}

pub fn icon<'a>(name: &'static str, size: f32, color: Color) -> El<'a> {
    El {
        content: Content::Icon(name, color),
        ..div()
    }
    .size(size, size)
    .no_shrink()
}

// None draws the placeholder fill
pub fn image<'a>(img: Option<Img>, fit: Fit) -> El<'a> {
    El {
        content: Content::Image(img, fit),
        ..div()
    }
}

// a box painted by hand, for what boxes can't describe
pub fn paint<'a>(f: impl FnOnce(&mut Painter<'_>, Rect) + 'a) -> El<'a> {
    El {
        content: Content::Paint(Box::new(f)),
        ..div()
    }
}

fn track(t: &Track) -> TrackSizingFunction {
    match *t {
        Track::Px(v) => length(v),
        Track::Fr(f) => fr(f),
        Track::Auto => auto(),
        Track::MinZeroFr(f) => flex(f),
    }
}

impl<'a> El<'a> {
    // size and box

    pub fn w(mut self, v: f32) -> Self {
        self.style.size.width = length(v);
        self
    }

    pub fn h(mut self, v: f32) -> Self {
        self.style.size.height = length(v);
        self
    }

    pub fn size(self, w: f32, h: f32) -> Self {
        self.w(w).h(h)
    }

    // a fraction of the parent's width, 0.4 for css 40%
    pub fn w_pct(mut self, f: f32) -> Self {
        self.style.size.width = percent(f);
        self
    }

    pub fn h_pct(mut self, f: f32) -> Self {
        self.style.size.height = percent(f);
        self
    }

    pub fn w_full(self) -> Self {
        self.w_pct(1.0)
    }

    pub fn h_full(self) -> Self {
        self.h_pct(1.0)
    }

    pub fn min_w(mut self, v: f32) -> Self {
        self.style.min_size.width = length(v);
        self
    }

    pub fn max_w(mut self, v: f32) -> Self {
        self.style.max_size.width = length(v);
        self
    }

    pub fn min_h(mut self, v: f32) -> Self {
        self.style.min_size.height = length(v);
        self
    }

    pub fn max_h(mut self, v: f32) -> Self {
        self.style.max_size.height = length(v);
        self
    }

    // width over height
    pub fn aspect(mut self, ratio: f32) -> Self {
        self.style.aspect_ratio = Some(ratio);
        self
    }

    pub fn grow(mut self, g: f32) -> Self {
        self.style.flex_grow = g;
        self
    }

    pub fn shrink(mut self, s: f32) -> Self {
        self.style.flex_shrink = s;
        self
    }

    pub fn no_shrink(self) -> Self {
        self.shrink(0.0)
    }

    pub fn p(self, all: f32) -> Self {
        self.pad(all, all, all, all)
    }

    pub fn px(mut self, x: f32) -> Self {
        self.style.padding.left = length(x);
        self.style.padding.right = length(x);
        self
    }

    pub fn py(mut self, y: f32) -> Self {
        self.style.padding.top = length(y);
        self.style.padding.bottom = length(y);
        self
    }

    // css order: top, right, bottom, left
    pub fn pad(mut self, t: f32, r: f32, b: f32, l: f32) -> Self {
        self.style.padding = taffy::Rect {
            top: length(t),
            right: length(r),
            bottom: length(b),
            left: length(l),
        };
        self
    }

    pub fn margin(mut self, t: f32, r: f32, b: f32, l: f32) -> Self {
        self.style.margin = taffy::Rect {
            top: length(t),
            right: length(r),
            bottom: length(b),
            left: length(l),
        };
        self
    }

    pub fn ml_auto(mut self) -> Self {
        self.style.margin.left = auto();
        self
    }

    pub fn mt_auto(mut self) -> Self {
        self.style.margin.top = auto();
        self
    }

    pub fn gap(self, g: f32) -> Self {
        self.gap_xy(g, g)
    }

    // css row-gap, column-gap
    pub fn gap_xy(mut self, row: f32, col: f32) -> Self {
        self.style.gap = Size {
            width: length(col),
            height: length(row),
        };
        self
    }

    // flex and grid

    pub fn flex_row(mut self) -> Self {
        self.style.display = Display::Flex;
        self.style.flex_direction = FlexDirection::Row;
        self
    }

    pub fn flex_col(mut self) -> Self {
        self.style.display = Display::Flex;
        self.style.flex_direction = FlexDirection::Column;
        self
    }

    pub fn wrap(mut self) -> Self {
        self.style.flex_wrap = FlexWrap::Wrap;
        self
    }

    pub fn align_start(mut self) -> Self {
        self.style.align_items = AlignItems::FLEX_START;
        self
    }

    pub fn align_center(mut self) -> Self {
        self.style.align_items = AlignItems::CENTER;
        self
    }

    pub fn align_end(mut self) -> Self {
        self.style.align_items = AlignItems::FLEX_END;
        self
    }

    pub fn align_baseline(mut self) -> Self {
        self.style.align_items = AlignItems::BASELINE;
        self
    }

    pub fn justify_start(mut self) -> Self {
        self.style.justify_content = JustifyContent::FLEX_START;
        self
    }

    pub fn justify_center(mut self) -> Self {
        self.style.justify_content = JustifyContent::CENTER;
        self
    }

    pub fn justify_end(mut self) -> Self {
        self.style.justify_content = JustifyContent::FLEX_END;
        self
    }

    pub fn justify_between(mut self) -> Self {
        self.style.justify_content = JustifyContent::SPACE_BETWEEN;
        self
    }

    pub fn self_start(mut self) -> Self {
        self.style.align_self = Some(AlignSelf::FLEX_START);
        self
    }

    pub fn self_center(mut self) -> Self {
        self.style.align_self = Some(AlignSelf::CENTER);
        self
    }

    pub fn self_end(mut self) -> Self {
        self.style.align_self = Some(AlignSelf::FLEX_END);
        self
    }

    pub fn grid(mut self, columns: &[Track]) -> Self {
        self.style.display = Display::Grid;
        self.style.grid_template_columns = columns
            .iter()
            .map(|t| GridTemplateComponent::Single(track(t)))
            .collect();
        self
    }

    pub fn grid_rows(mut self, rows: &[Track]) -> Self {
        self.style.display = Display::Grid;
        self.style.grid_template_rows = rows.iter().map(|t| GridTemplateComponent::Single(track(t))).collect();
        self
    }

    pub fn col_span(mut self, n: u16) -> Self {
        self.style.grid_column.end = span(n);
        self
    }

    // css grid-area: column / row, 1-based
    pub fn place(mut self, column: i16, row: i16) -> Self {
        self.style.grid_column.start = line(column);
        self.style.grid_row.start = line(row);
        self
    }

    // positioning and stacking

    pub fn absolute(mut self) -> Self {
        self.style.position = Position::Absolute;
        self
    }

    pub fn top(mut self, v: f32) -> Self {
        self.style.inset.top = length(v);
        self
    }

    pub fn right(mut self, v: f32) -> Self {
        self.style.inset.right = length(v);
        self
    }

    pub fn bottom(mut self, v: f32) -> Self {
        self.style.inset.bottom = length(v);
        self
    }

    pub fn left(mut self, v: f32) -> Self {
        self.style.inset.left = length(v);
        self
    }

    pub fn inset(self, v: f32) -> Self {
        self.top(v).right(v).bottom(v).left(v)
    }

    // paint order among siblings, higher on top; the pointer follows what is on top
    pub fn z(mut self, z: i32) -> Self {
        self.z = z;
        self
    }

    // inside a vertical scroll view, painted at max(its laid-out top, the view's top + offset), over later siblings
    pub fn sticky_top(mut self, offset: f32) -> Self {
        self.sticky = Some(offset);
        self
    }

    // look

    pub fn bg(mut self, fill: impl Into<Fill>) -> Self {
        self.look.fill = Some(fill.into());
        self
    }

    // css radial-gradient(w h at x y, first, last): an ellipse w x h wide whose centre sits at `at`, given as fractions of
    // this box (0.3, 0.0 is css `30% 0`); only the first and last stop count
    pub fn radial_gradient(mut self, w: f32, h: f32, at: (f32, f32), stops: &[(f32, Color)]) -> Self {
        if let (Some(first), Some(last)) = (stops.first(), stops.last()) {
            self.look.radial = Some(Radial {
                radius: (w, h),
                at,
                inner: first.1,
                outer: last.1,
            });
        }
        self
    }

    // css linear-gradient across this box, wherever it ends up
    pub fn gradient(mut self, angle_deg: f32, stops: &[(f32, Color)]) -> Self {
        self.look.gradient = Some((angle_deg, stops.to_vec()));
        self
    }

    pub fn radius(self, r: f32) -> Self {
        self.radii([r; 4])
    }

    // top-left, top-right, bottom-right, bottom-left
    pub fn radii(mut self, r: [f32; 4]) -> Self {
        self.look.radii = r;
        self.look.circle = false;
        self
    }

    pub fn circle(mut self) -> Self {
        self.look.circle = true;
        self
    }

    // a css border: takes room in the layout and is drawn inside the box
    pub fn border(mut self, width: f32, color: Color) -> Self {
        self.style.border = taffy::Rect {
            top: length(width),
            right: length(width),
            bottom: length(width),
            left: length(width),
        };
        self.look.border = Some((width, color, None));
        self
    }

    pub fn border_dashed(self, width: f32, color: Color, dash: (f32, f32)) -> Self {
        let mut el = self.border(width, color);
        el.look.border = Some((width, color, Some(dash)));
        el
    }

    // a one pixel border on one side, sharp at any scale
    pub fn hairline(mut self, side: Side, color: Color) -> Self {
        let (i, edge) = match side {
            Side::Top => (0, &mut self.style.border.top),
            Side::Right => (1, &mut self.style.border.right),
            Side::Bottom => (2, &mut self.style.border.bottom),
            Side::Left => (3, &mut self.style.border.left),
        };
        *edge = length(1.0);
        self.look.hairlines[i] = Some(color);
        self
    }

    // box-shadow 0 0 0 width, `gap` away from the box (outline with an offset)
    pub fn ring(mut self, width: f32, gap: f32, color: Color) -> Self {
        self.look.ring = Some((width, gap, color));
        self
    }

    pub fn shadow(mut self, s: Shadow) -> Self {
        self.look.shadows.push(s);
        self
    }

    // fades each shape of this box and its children on its own
    pub fn opacity(mut self, o: f32) -> Self {
        self.look.opacity *= o;
        self
    }

    // fades the box and its children as one picture, like css opacity on a group
    pub fn group_opacity(mut self, o: f32) -> Self {
        self.look.group_opacity *= o;
        self
    }

    pub fn blur(mut self, r: f32) -> Self {
        self.look.blur = r;
        self
    }

    pub fn glow(mut self, g: Glow) -> Self {
        self.look.glow = Some(g);
        self
    }

    // positions in the mask are from the box's top-left corner; two at most
    pub fn mask(mut self, m: Mask) -> Self {
        self.look.masks.push(m);
        self
    }

    pub fn saturation(mut self, s: f32) -> Self {
        self.look.saturation = s;
        self
    }

    pub fn brightness(mut self, b: f32) -> Self {
        self.look.brightness = b;
        self
    }

    // glass behind the box; its rect and radii come from the box, a mask in it is from the box's top-left corner
    pub fn backdrop(mut self, b: Backdrop) -> Self {
        self.look.backdrop = Some(b);
        self
    }

    // css transforms, after layout so nothing around the box moves
    pub fn scale(mut self, s: f32) -> Self {
        self.look.scale = s;
        self
    }

    pub fn translate(mut self, dx: f32, dy: f32) -> Self {
        self.look.translate = (dx, dy);
        self
    }

    // where scale anchors in the box, 0 to 1 on each axis; the centre by default
    pub fn pivot(mut self, fx: f32, fy: f32) -> Self {
        self.look.pivot = (fx, fy);
        self
    }

    pub fn clip(mut self) -> Self {
        self.look.clip = true;
        self
    }

    // interaction and meaning

    // hover, press and clicks land on this box
    pub fn id(mut self, id: Id) -> Self {
        self.id = Some(id);
        self.passive = false;
        self
    }

    // knows when the pointer is over it, without taking clicks from what's under it
    pub fn passive(mut self, id: Id) -> Self {
        self.id = Some(id);
        self.passive = true;
        self
    }

    // a Tab stop even without taking clicks (a passive box, or a text field)
    pub fn focusable(mut self) -> Self {
        self.focusable = true;
        self
    }

    // the focus ring is drawn 2 px just inside the box, for rows in clipped lists
    pub fn ring_inside(mut self) -> Self {
        self.ring_inside = true;
        self
    }

    // faded to 0.4 and deaf to the pointer, children included
    pub fn disabled(mut self, on: bool) -> Self {
        self.disabled = on;
        self
    }

    pub fn cursor(mut self, c: Cursor) -> Self {
        self.cursor = Some(c);
        self
    }

    // empty parts of this box move the window; double-click maximises (not macOS)
    pub fn drag_window(mut self) -> Self {
        self.drag = true;
        self
    }

    // scrolls its children up and down; the wheel lands on the topmost scroll view under the pointer
    pub fn scroll_y(self, id: Id) -> Self {
        self.scrolls(id, Axis::Y)
    }

    // scrolls its children sideways (a shelf), moved by touchpad swipes or shift with the wheel
    pub fn scroll_x(self, id: Id) -> Self {
        self.scrolls(id, Axis::X)
    }

    fn scrolls(mut self, id: Id, axis: Axis) -> Self {
        let (scroll, hidden) = (Overflow::Scroll, Overflow::Hidden);
        self.scroll = Some((id, axis));
        self.style.overflow = match axis {
            Axis::Y => Point { x: hidden, y: scroll },
            Axis::X => Point { x: scroll, y: hidden },
        };
        self.style.scrollbar_width = 0.0;
        self.look.clip = true;
        self
    }

    pub fn no_scrollbar(mut self) -> Self {
        self.scrollbar = false;
        self
    }

    // keeps the scrollbar's track out of a band at the top and bottom (a page under the frosted title bar)
    pub fn scrollbar_clear(mut self, top: f32, bottom: f32) -> Self {
        self.bar_clear = (top, bottom);
        self
    }

    // text the pointer can select (drag, double-click a word, triple-click all) and Ctrl/⌘+C copies; read only
    pub fn selectable(mut self, id: Id) -> Self {
        self.selectable = Some(id);
        self.id(id).cursor(Cursor::Text)
    }

    // a hint after 450 ms of hover (or at once for keyboard focus), on `side` of the box; needs an id
    pub fn tooltip(mut self, text: &'a str, keys: Option<&'a str>, side: Side) -> Self {
        self.tip = Some(Tip {
            text: text.to_string(),
            keys: keys.map(str::to_string),
            side,
        });
        self
    }

    // a copy that owns everything it shows, for an overlay that keeps drawing after its owner stopped asking;
    // boxes painted by hand (`paint`) are left out
    pub(crate) fn snapshot(&self) -> El<'static> {
        El {
            style: self.style.clone(),
            look: self.look.clone(),
            content: match &self.content {
                Content::None | Content::Paint(_) => Content::None,
                Content::Text(s, st) => Content::Text(Cow::Owned(s.to_string()), st.clone()),
                Content::Spans(sp, st) => Content::Spans(sp.clone(), st.clone()),
                Content::Marquee(id, s, st) => Content::Marquee(*id, Cow::Owned(s.to_string()), st.clone()),
                Content::Icon(n, c) => Content::Icon(n, *c),
                Content::Image(i, f) => Content::Image(*i, *f),
            },
            children: self.children.iter().map(El::snapshot).collect(),
            id: self.id,
            passive: self.passive,
            focusable: self.focusable,
            ring_inside: self.ring_inside,
            disabled: self.disabled,
            cursor: self.cursor,
            z: self.z,
            drag: self.drag,
            meaning: self.meaning.clone(),
            scroll: self.scroll,
            scrollbar: self.scrollbar,
            bar_clear: self.bar_clear,
            sticky: self.sticky,
            selectable: self.selectable,
            tip: self.tip.clone(),
        }
    }

    pub fn role(mut self, r: Role) -> Self {
        self.meaning.role = Some(r);
        self
    }

    pub fn label(mut self, s: impl Into<String>) -> Self {
        self.meaning.label = Some(s.into());
        self
    }

    pub fn value(mut self, s: impl Into<String>) -> Self {
        self.meaning.value = Some(s.into());
        self
    }

    pub fn toggled(mut self, on: bool) -> Self {
        self.meaning.toggled = Some(on);
        self
    }

    // the span a slider's value runs over, for screen readers
    pub fn range(mut self, min: f64, max: f64, step: f64) -> Self {
        self.meaning.range = Some((min, max, step));
        self
    }

    // the role and label this box was given, for tests and the accessibility tree
    pub fn role_label(&self) -> (Option<Role>, Option<&str>) {
        (self.meaning.role, self.meaning.label.as_deref())
    }

    // the id the box takes the pointer under, if any
    pub(crate) fn box_id(&self) -> Option<Id> {
        self.id
    }

    // children

    pub fn child(mut self, el: El<'a>) -> Self {
        self.children.push(el);
        self
    }

    pub fn child_if(self, on: bool, el: impl FnOnce() -> El<'a>) -> Self {
        if on { self.child(el()) } else { self }
    }

    pub fn child_opt(self, el: Option<El<'a>>) -> Self {
        match el {
            Some(el) => self.child(el),
            None => self,
        }
    }

    pub fn children(mut self, els: impl IntoIterator<Item = El<'a>>) -> Self {
        self.children.extend(els);
        self
    }
}

// scale then move, layout space to screen space: p * s + t
#[derive(Clone, Copy)]
struct Xf {
    s: f32,
    t: (f32, f32),
}

impl Xf {
    const ID: Xf = Xf { s: 1.0, t: (0.0, 0.0) };

    fn rect(&self, r: Rect) -> Rect {
        Rect::new(
            r.x * self.s + self.t.0,
            r.y * self.s + self.t.1,
            r.w * self.s,
            r.h * self.s,
        )
    }

    // this transform after a box's own: scaled about pivot, then moved
    fn then_local(&self, scale: f32, pivot: (f32, f32), offset: (f32, f32)) -> Xf {
        let lt = (pivot.0 * (1.0 - scale) + offset.0, pivot.1 * (1.0 - scale) + offset.1);
        Xf {
            s: self.s * scale,
            t: (lt.0 * self.s + self.t.0, lt.1 * self.s + self.t.1),
        }
    }
}

// what painting a tree reports back to the Ui
pub(crate) struct Frame<'f> {
    // None for a picture painted off screen, whose boxes take no pointer
    pub hits: Option<&'f mut Vec<Hit>>,
    pub scrolls: &'f mut HashMap<Id, Scroll>,
    // when each marquee first showed, and whether it showed this frame
    pub marquees: &'f mut HashMap<Id, (f32, bool)>,
    pub reduce: bool,
    pub moving: bool,
    pub wake: Option<f32>,
    // the box that has the keyboard, and whether its ring shows
    pub focus: Option<Id>,
    pub ring: bool,
    pub ring_at: Option<Rect>,
    // selectable text's pointer state; None off screen
    pub select: Option<&'f mut super::edit::Selecting>,
    // boxes with a hover hint
    pub tips: Vec<TipReq>,
    // the accessibility tree being collected, only while a screen reader is on
    pub a11y: Option<&'f mut crate::a11y::Collector>,
}

impl Frame<'_> {
    fn wake_in(&mut self, secs: f32) {
        self.wake = Some(self.wake.map_or(secs, |w| w.min(secs)));
    }
}

pub(crate) struct Engine {
    tree: TaffyTree<usize>,
}

impl Default for Engine {
    // layout stays fractional like css, so text paints at the width it was wrapped at
    fn default() -> Self {
        let mut tree = TaffyTree::new();
        tree.disable_rounding();
        Self { tree }
    }
}

enum Measured<'e> {
    Text(&'e str, &'e TextStyle),
    Spans(&'e [Span], &'e TextStyle),
}

impl Engine {
    // taffy's own leaf layout applies sizes and padding and only asks us how big the text is
    fn solve(
        &mut self,
        node: NodeId,
        available: Size<AvailableSpace>,
        texts: &[Measured<'_>],
        text: &mut TextSystem,
    ) -> bool {
        self.tree
            .compute_layout_with_measure(node, available, |input, _, context, style| {
                let content = |known: Size<Option<f32>>, space: Size<AvailableSpace>| match context.as_deref() {
                    Some(&i) => measure(text, &texts[i], known, space),
                    None => Size::ZERO,
                };
                compute_leaf_layout(input, style, |_, _| 0.0, content)
            })
            .is_ok()
    }

    // how big root wants to be, no wider or taller than max
    pub fn fit(&mut self, root: &mut El<'_>, max: (f32, f32), text: &mut TextSystem) -> (f32, f32) {
        self.tree.clear();
        if root.style.max_size.width.is_auto() {
            root.style.max_size.width = length(max.0);
        }
        if root.style.max_size.height.is_auto() {
            root.style.max_size.height = length(max.1);
        }
        let mut texts: Vec<Measured<'_>> = Vec::with_capacity(32);
        let Ok(node) = build(&mut self.tree, root, &mut texts) else {
            return (0.0, 0.0);
        };
        let open = Size {
            width: AvailableSpace::MaxContent,
            height: AvailableSpace::MaxContent,
        };
        match (self.solve(node, open, &texts, text), self.tree.layout(node)) {
            (true, Ok(l)) => (l.size.width.min(max.0), l.size.height.min(max.1)),
            _ => (0.0, 0.0),
        }
    }

    // lays root out to fill rect and paints it, recording what takes the pointer
    pub fn run(&mut self, mut root: El<'_>, rect: Rect, p: &mut Painter<'_>, f: &mut Frame<'_>) {
        self.tree.clear();
        root.style.size = Size {
            width: length(rect.w),
            height: length(rect.h),
        };
        let mut texts: Vec<Measured<'_>> = Vec::with_capacity(64);
        let Ok(node) = build(&mut self.tree, &root, &mut texts) else {
            return;
        };
        let available = Size {
            width: AvailableSpace::Definite(rect.w),
            height: AvailableSpace::Definite(rect.h),
        };
        if !self.solve(node, available, &texts, &mut *p.text) {
            return;
        }
        let everything = Rect::new(-1.0e6, -1.0e6, 2.0e6, 2.0e6);
        let ctx = Ctx {
            clip: everything,
            xf: Xf::ID,
            hits: true,
            scroll_top: None,
            scroll_id: None,
        };
        drop(texts);
        self.paint(root, node, (rect.x, rect.y), ctx, p, f);
    }

    fn paint(&self, el: El<'_>, node: NodeId, origin: (f32, f32), ctx: Ctx, p: &mut Painter<'_>, f: &mut Frame<'_>) {
        let Ok(layout) = self.tree.layout(node) else { return };
        let mut rect = Rect::new(
            origin.0 + layout.location.x,
            origin.1 + layout.location.y,
            layout.size.width,
            layout.size.height,
        );
        if let (Some(o), Some(top)) = (el.sticky, ctx.scroll_top) {
            rect.y = rect.y.max(top + o);
        }
        let words = if f.a11y.is_some() { words_of(&el.content) } else { None };
        let El {
            look,
            content,
            children,
            id,
            passive,
            focusable,
            ring_inside,
            disabled,
            cursor,
            drag,
            scroll,
            scrollbar,
            bar_clear,
            selectable,
            tip,
            ..
        } = el;
        let opacity = look.opacity * if disabled { 0.4 } else { 1.0 };
        if opacity <= 0.001 || look.group_opacity <= 0.001 {
            return;
        }
        let hits_on = ctx.hits && !disabled;
        let moved = look.scale != 1.0 || look.translate != (0.0, 0.0);
        let pivot = (rect.x + rect.w * look.pivot.0, rect.y + rect.h * look.pivot.1);
        let xf = if moved {
            ctx.xf.then_local(look.scale, pivot, look.translate)
        } else {
            ctx.xf
        };
        let on_screen = xf.rect(rect);
        let visible = on_screen.intersect(&ctx.clip);
        let a11y_open = match f.a11y.as_deref_mut() {
            Some(c) => c.open(crate::a11y::Spec {
                id,
                role: el.meaning.role,
                label: el.meaning.label.clone(),
                value: el.meaning.value.clone(),
                toggled: el.meaning.toggled,
                range: el.meaning.range,
                text: words,
                rect: on_screen,
                disabled,
                focusable,
                passive,
            }),
            None => false,
        };

        if moved {
            p.scene.push_transform(look.scale, pivot, look.translate);
        }
        if opacity < 1.0 {
            p.scene.push_opacity(opacity);
        }
        let radii = look.radii_for(rect);
        let layered = look.layered();
        if layered {
            let mut layer = Layer::new(rect)
                .opacity(look.group_opacity)
                .blur(look.blur)
                .saturation(look.saturation)
                .brightness(look.brightness);
            if let Some(g) = look.glow {
                layer = layer.glow(g);
            }
            // a clipping box rounds what it lays back too, or a blurred child spills past its corners;
            // a box that is blurred itself must keep its soft edge
            if look.clip && look.blur == 0.0 {
                layer = layer.radii(radii);
            }
            for m in look.masks.iter().take(2) {
                layer = layer.mask(shift_mask(*m, rect));
            }
            p.scene.push_layer(layer);
        }

        paint_under(p, &look, rect, radii);
        if let (Some(sid), Content::Text(s, style), Some(sel)) = (selectable, &content, f.select.as_deref_mut()) {
            paint_selection(p, sel, sid, s, style, rect);
        }
        paint_content(p, f, content, rect, radii);

        if let (true, Some(id), Some(tip)) = (hits_on && f.hits.is_some(), id, tip) {
            f.tips.push(TipReq {
                id,
                rect: on_screen,
                tip,
            });
        }
        if let (true, Some(hits)) = (
            hits_on && (id.is_some() || cursor.is_some() || drag),
            f.hits.as_deref_mut(),
        ) {
            hits.push(Hit {
                id,
                rect: visible,
                full: on_screen,
                passive,
                cursor,
                drag,
                scroll: None,
                stop: id.is_some() && (focusable || !passive),
                in_scroll: ctx.scroll_id,
            });
        }
        let mut child_origin = (rect.x, rect.y);
        let mut scroll_top = ctx.scroll_top;
        let mut scroll_id = ctx.scroll_id;
        if let Some((sid, axis)) = scroll {
            scroll_id = Some(sid);
            let s = f.scrolls.entry(sid).or_insert_with(|| Scroll::new(axis));
            s.axis = axis;
            s.set_max(match axis {
                Axis::Y => layout.scroll_height(),
                Axis::X => layout.scroll_width(),
            });
            s.view = visible;
            s.painted = s.offset;
            s.clear = bar_clear;
            match axis {
                Axis::Y => {
                    child_origin.1 -= s.offset;
                    scroll_top = Some(rect.y);
                }
                Axis::X => child_origin.0 -= s.offset,
            }
            if let (true, Some(hits)) = (hits_on, f.hits.as_deref_mut()) {
                hits.push(Hit {
                    id: Some(sid),
                    rect: visible,
                    full: on_screen,
                    passive: true,
                    cursor: None,
                    drag: false,
                    scroll: Some(axis),
                    stop: false,
                    in_scroll: ctx.scroll_id,
                });
            }
        }
        let inner = Ctx {
            clip: if look.clip { visible } else { ctx.clip },
            xf,
            hits: hits_on,
            scroll_top,
            scroll_id,
        };
        if !look.clip || !visible.is_empty() {
            if look.clip {
                p.scene.push_clip(rect, radii[0]);
            }
            let mut order: Vec<(usize, El<'_>)> = children.into_iter().enumerate().collect();
            // stable, so equal z keeps the order they were added in; a sticky header goes over its scrolling siblings
            order.sort_by_key(|(_, c)| (c.z, c.sticky.is_some()));
            for (i, child) in order {
                if let Ok(child_node) = self.tree.child_at_index(node, i) {
                    self.paint(child, child_node, child_origin, inner, p, f);
                }
            }
            if let (Some((sid, Axis::Y)), true) = (scroll, scrollbar)
                && let Some(s) = f.scrolls.get_mut(&sid)
            {
                let hits = if hits_on { f.hits.as_deref_mut() } else { None };
                paint_scrollbar(p, hits, sid, s, rect, visible);
            }
            if look.clip {
                p.scene.pop_clip();
            }
        }
        paint_over(p, &look, rect, radii);
        if f.ring && id.is_some() && id == f.focus && !disabled {
            paint_focus(p, rect, radii, ring_inside);
            f.ring_at = Some(on_screen);
        }

        if a11y_open && let Some(c) = f.a11y.as_deref_mut() {
            c.close();
        }
        if layered {
            p.scene.pop_layer();
        }
        if opacity < 1.0 {
            p.scene.pop_opacity();
        }
        if moved {
            p.scene.pop_transform();
        }
    }
}

// the words a box shows, for the accessibility tree
fn words_of(content: &Content<'_>) -> Option<String> {
    let s = match content {
        Content::Text(s, _) | Content::Marquee(_, s, _) => s.to_string(),
        Content::Spans(sp, _) => sp.iter().map(|s| s.text.as_str()).collect(),
        _ => return None,
    };
    (!s.trim().is_empty()).then_some(s)
}

#[derive(Clone, Copy)]
struct Ctx {
    // what can show, in screen space
    clip: Rect,
    xf: Xf,
    // false under a disabled box
    hits: bool,
    // the top of the nearest vertical scroll view, for sticky headers
    scroll_top: Option<f32>,
    // the nearest scroll view, so focus can bring a box into view
    scroll_id: Option<Id>,
}

fn shift_mask(m: Mask, rect: Rect) -> Mask {
    Mask {
        from: (m.from.0 + rect.x, m.from.1 + rect.y),
        to: (m.to.0 + rect.x, m.to.1 + rect.y),
        ..m
    }
}

// shadows, glass, fill and gradient, under the content
fn paint_under(p: &mut Painter<'_>, look: &Look, rect: Rect, radii: [f32; 4]) {
    for s in &look.shadows {
        p.scene.shadow(rect, radii, *s);
    }
    if let Some(b) = &look.backdrop {
        let mut b = b.clone();
        b.rect = rect;
        b.radii = radii;
        b.mask = b.mask.map(|m| shift_mask(m, rect));
        p.scene.backdrop(b);
    }
    if let Some(fill) = look.fill {
        p.scene.fill_corners(rect, radii, fill);
    }
    if let Some((angle, stops)) = &look.gradient {
        p.scene.gradient(rect, radii, *angle, stops);
    }
    if let Some(Radial {
        radius,
        at,
        inner,
        outer,
    }) = look.radial
    {
        let center = (rect.x + rect.w * at.0, rect.y + rect.h * at.1);
        let fill = Fill::Radial {
            center,
            radius,
            inner,
            outer,
            eased: false,
        };
        p.scene.fill_corners(rect, radii, fill);
    }
}

// border, hairlines and ring, over the children
fn paint_over(p: &mut Painter<'_>, look: &Look, rect: Rect, radii: [f32; 4]) {
    match look.border {
        Some((w, color, None)) => p.scene.stroke(rect, radii, w, color),
        Some((w, color, Some(dash))) => {
            let path = Path::rounded_rect(rect.inset(w / 2.0), (radii[0] - w / 2.0).max(0.0));
            let style = PathStyle::Stroke {
                width: w,
                dash: Some(dash),
                round: false,
            };
            p.scene.path(p.text, &path, style, color);
        }
        None => {}
    }
    let [top, right, bottom, left] = look.hairlines;
    if let Some(c) = top {
        p.scene.hairline((rect.x, rect.y), (rect.right(), rect.y), 1.0, c);
    }
    if let Some(c) = bottom {
        p.scene.hairline(
            (rect.x, rect.bottom() - 1.0),
            (rect.right(), rect.bottom() - 1.0),
            1.0,
            c,
        );
    }
    if let Some(c) = left {
        p.scene.hairline((rect.x, rect.y), (rect.x, rect.bottom()), 1.0, c);
    }
    if let Some(c) = right {
        p.scene.hairline(
            (rect.right() - 1.0, rect.y),
            (rect.right() - 1.0, rect.bottom()),
            1.0,
            c,
        );
    }
    if let Some((w, gap, color)) = look.ring {
        p.scene.ring(rect, radii, w, gap, color);
    }
}

// 2 px soft ink just outside with a 2 px gap in the window colour, or 2 px just inside; ink, not the accent, so a
// bright accent doesn't shout
fn paint_focus(p: &mut Painter<'_>, rect: Rect, radii: [f32; 4], inside: bool) {
    let (accent, bg) = (p.theme.ink(0.6), p.theme.bg);
    if inside {
        p.scene.stroke(rect, radii, 2.0, accent);
    } else {
        p.scene.stroke(rect.outset(2.0), radii.map(|r| r + 2.0), 2.0, bg);
        p.scene.ring(rect, radii, 2.0, 2.0, accent);
    }
}

// the selected part of a selectable text box, behind its glyphs
fn paint_selection(
    p: &mut Painter<'_>,
    sel: &mut super::edit::Selecting,
    id: Id,
    s: &str,
    style: &TextStyle,
    rect: Rect,
) {
    let mut style = style.clone();
    style.max_width = Some(rect.w + 0.01);
    let range = sel.update(id, s, |at| p.text.hit(s, &style, at.0 - rect.x, at.1 - rect.y));
    if let Some(r) = range {
        let fill = p.theme.accent.mul_alpha(0.35);
        for b in p.text.selection(s, &style, r) {
            p.scene.fill(b.translate(rect.x, rect.y), 0.0, fill);
        }
    }
}

fn paint_content(p: &mut Painter<'_>, f: &mut Frame<'_>, content: Content<'_>, rect: Rect, radii: [f32; 4]) {
    match content {
        Content::None => {}
        Content::Text(s, mut style) => {
            // drawn at exactly the width it was wrapped at, so it breaks in the same places
            style.max_width = Some(rect.w + 0.01);
            p.scene.text(p.text, &s, rect.x, rect.y, &style);
        }
        Content::Spans(spans, mut style) => {
            style.max_width = Some(rect.w + 0.01);
            p.scene.spans(p.text, &spans, rect.x, rect.y, &style);
        }
        Content::Marquee(id, s, mut style) => {
            style.max_width = None;
            style.max_lines = Some(1);
            let (text_w, _) = p.text.measure(&s, &style);
            let start = f.marquees.entry(id).or_insert((p.time, true));
            start.1 = true;
            let (offset, wait) = marquee_state(p.time - start.0, text_w, rect.w, f.reduce);
            if text_w <= rect.w + 0.01 {
                p.scene.text(p.text, &s, rect.x, rect.y, &style);
                return;
            }
            match wait {
                Some(secs) => f.wake_in(secs),
                None if !f.reduce => f.moving = true,
                None => {}
            }
            // cut at the box edge with no ellipsis, the second copy following a gap behind
            p.scene.push_clip(rect, 0.0);
            p.scene.text(p.text, &s, rect.x - offset, rect.y, &style);
            if offset > 0.0 {
                p.scene
                    .text(p.text, &s, rect.x - offset + text_w + MARQUEE_GAP, rect.y, &style);
            }
            p.scene.pop_clip();
        }
        Content::Icon(name, color) => p.icons.draw(p.scene, p.text, name, rect, color),
        Content::Image(Some(img), fit) => {
            let (uv, at) = fit_uv(fit, (img.w, img.h), rect);
            p.scene.image(img.id, at, uv, radii, img.shown);
        }
        Content::Image(None, _) => p.scene.fill_corners(rect, radii, p.theme.ink(0.06)),
        Content::Paint(paint) => paint(p, rect),
    }
}

fn build<'e>(tree: &mut TaffyTree<usize>, el: &'e El<'_>, texts: &mut Vec<Measured<'e>>) -> taffy::TaffyResult<NodeId> {
    let measured = match &el.content {
        Content::Text(s, style) | Content::Marquee(_, s, style) => Some(Measured::Text(s, style)),
        Content::Spans(spans, style) => Some(Measured::Spans(spans, style)),
        _ => None,
    };
    if let Some(m) = measured {
        texts.push(m);
        return tree.new_leaf_with_context(el.style.clone(), texts.len() - 1);
    }
    let mut children = Vec::with_capacity(el.children.len());
    for child in &el.children {
        children.push(build(tree, child, texts)?);
    }
    tree.new_with_children(el.style.clone(), &children)
}

// how big text wants to be: one line text can shrink to nothing (it ellipsizes), wrapping text fills the width it's given
fn measure(
    text: &mut TextSystem,
    m: &Measured<'_>,
    known: Size<Option<f32>>,
    space: Size<AvailableSpace>,
) -> Size<f32> {
    let (s, style): (Cow<'_, str>, &TextStyle) = match m {
        Measured::Text(s, style) => (Cow::Borrowed(*s), style),
        Measured::Spans(spans, style) => (Cow::Owned(spans.iter().map(|s| s.text.as_str()).collect()), style),
    };
    let available = match space.width {
        AvailableSpace::Definite(w) => Some(w),
        AvailableSpace::MinContent => Some(0.0),
        AvailableSpace::MaxContent => None,
    };
    let limit = known.width.or(available);
    let mut style = style.clone();
    // css min-content for wrapping text is its widest word
    if known.width.is_none() && matches!(space.width, AvailableSpace::MinContent) && style.max_lines != Some(1) {
        let widest = text.measure_min_width(&s, &style);
        let line = style.line_px();
        return Size {
            width: widest.ceil(),
            height: known.height.unwrap_or(line.ceil()),
        };
    }
    let single = style.max_lines == Some(1);
    style.max_width = if single { None } else { limit.map(|l| l.max(1.0)) };
    let (w, h) = match m {
        Measured::Spans(spans, _) => {
            let laid = text.layout_spans(spans, &style, 1.0);
            (laid.width, laid.height)
        }
        Measured::Text(..) => text.measure(&s, &style),
    };
    let w = if single { limit.map_or(w, |l| w.min(l)) } else { w };
    Size {
        width: known.width.unwrap_or(w.ceil()),
        height: known.height.unwrap_or(h.ceil()),
    }
}
