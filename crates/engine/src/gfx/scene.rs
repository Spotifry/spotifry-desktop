// Adapted from Mochy Desktop (https://github.com/ryukeicii/Mochy-Desktop), GPL-3.0.
// one frame's drawing, recorded in order so the renderer can plan every pass before it touches the gpu

use super::geom::{Color, Rect};
use crate::text::{DEFAULT_UNDERLINE, GlyphSlot, Laid, Span, TextStyle, TextSystem};

// from where an image is clear to where it's whole, in scene units
pub type Ramp = ((f32, f32), (f32, f32));

#[allow(dead_code)]
mod kind {
    pub const SOLID: f32 = 0.0;
    pub const LINEAR: f32 = 1.0;
    pub const RADIAL: f32 = 2.0;
    pub const RADIAL_EASED: f32 = 3.0;
    pub const IMAGE: f32 = 4.0;
    pub const GLYPH: f32 = 5.0;
    pub const COLOR_GLYPH: f32 = 6.0;
    pub const GLYPH_SWEEP: f32 = 7.0;
    pub const IMAGE_RAMP: f32 = 8.0;
    pub const SHADOW: f32 = 9.0;
    pub const ARC: f32 = 10.0;
    pub const HUE: f32 = 11.0;
}
pub(crate) use kind::*;

// far enough out that no clip never cuts anything, near enough that f32 keeps its precision
const NO_CLIP: [f32; 4] = [-1.0e6, -1.0e6, 1.0e6, 1.0e6];

// one instance for quad.wgsl, everything in physical pixels
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Quad {
    pub rect: [f32; 4],
    pub radii: [f32; 4],
    pub color: [f32; 4],
    pub color2: [f32; 4],
    pub grad: [f32; 4],
    pub uv: [f32; 4],
    pub clip: [f32; 4],
    // kind, border width, clip radius, feather (a shadow's sigma)
    pub params: [f32; 4],
}

// an image handle; the renderer (05.3) owns the textures behind it
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ImageId(pub(crate) u32);

#[derive(Clone, Copy, Debug)]
pub enum Fill {
    Solid(Color),
    // a straight blend between two points, in scene units
    Linear {
        from: (f32, f32),
        to: (f32, f32),
        start: Color,
        end: Color,
    },
    // an ellipse fading from inner at its centre to outer at its edge, and eased has no visible edge falloff
    Radial {
        center: (f32, f32),
        radius: (f32, f32),
        inner: Color,
        outer: Color,
        eased: bool,
    },
}

impl From<Color> for Fill {
    fn from(c: Color) -> Self {
        Fill::Solid(c)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QuadTex {
    None,
    Image(ImageId),
    GlyphMask,
    GlyphColor,
}

// one glyph of a line for code that draws text a glyph at a time, with its byte in the text, its wrapped line, where it sits and how far it advances
pub struct GlyphAt {
    pub start: usize,
    pub line: usize,
    pub left: f32,
    pub advance: f32,
}

// how that glyph is drawn, its colour or a sweep to another colour across a stretch of x in text units, lifted by dy and grown by scale
#[derive(Clone, Copy)]
pub struct GlyphLook {
    pub color: Color,
    pub sweep: Option<(f32, f32, Color)>,
    pub dx: f32,
    pub dy: f32,
    pub scale: f32,
}

impl GlyphLook {
    pub fn plain(color: Color) -> Self {
        Self {
            color,
            sweep: None,
            dx: 0.0,
            dy: 0.0,
            scale: 1.0,
        }
    }
}

pub(crate) enum Cmd {
    Quads { start: u32, end: u32, tex: QuadTex },
    PushLayer(usize),
    PopLayer,
    Backdrop(usize),
}

// css box-shadow: offset, blur (twice the gaussian's sigma), spread and colour
#[derive(Clone, Copy, Debug)]
pub struct Shadow {
    pub dx: f32,
    pub dy: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
}

impl Shadow {
    pub const fn css(dx: f32, dy: f32, blur: f32, color: Color) -> Self {
        Self {
            dx,
            dy,
            blur,
            spread: 0.0,
            color,
        }
    }

    pub const fn spread(mut self, spread: f32) -> Self {
        self.spread = spread;
        self
    }
}

// fades whatever it's on from one alpha to another along a line, like dst-in with a gradient on android
#[derive(Clone, Copy, Debug)]
pub struct Mask {
    pub from: (f32, f32),
    pub to: (f32, f32),
    pub alpha_from: f32,
    pub alpha_to: f32,
    pub eased: bool,
}

impl Mask {
    pub fn linear(from: (f32, f32), to: (f32, f32), alpha_from: f32, alpha_to: f32) -> Self {
        Self {
            from,
            to,
            alpha_from,
            alpha_to,
            eased: false,
        }
    }

    pub fn eased(mut self) -> Self {
        self.eased = true;
        self
    }

    // mask-image: linear-gradient(angle, #000 solid_from, transparent solid_to), or with fade_in
    // linear-gradient(angle, transparent solid_from, #000 solid_to); stops are 0 to 1 along the css gradient line
    pub fn css(rect: Rect, angle_deg: f32, solid_from: f32, solid_to: f32, fade_in: bool) -> Self {
        let a = angle_deg.to_radians();
        let dir = (a.sin(), -a.cos());
        let len = (rect.w * a.sin()).abs() + (rect.h * a.cos()).abs();
        // the corner the line starts at, the 0% line passes through it
        let start = (
            if dir.0 >= 0.0 { rect.x } else { rect.right() },
            if dir.1 >= 0.0 { rect.y } else { rect.bottom() },
        );
        let at = |t: f32| (start.0 + dir.0 * len * t, start.1 + dir.1 * len * t);
        let (alpha_from, alpha_to) = if fade_in { (0.0, 1.0) } else { (1.0, 0.0) };
        Self::linear(at(solid_from), at(solid_to), alpha_from, alpha_to)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum GlowMode {
    // a soft copy in the glow colour underneath, like a text shadow
    Under,
    // the soft copy added on top, light that spills over what's around it
    Add,
    // only what's brighter than the threshold blurs and adds back, for neon text and bright covers
    Bloom { threshold: f32 },
}

#[derive(Clone, Copy, Debug)]
pub struct Glow {
    pub radius: f32,
    pub color: Color,
    pub offset: (f32, f32),
    // how hard the glow's alpha is pushed, thin text has little to blur so a gain above one keeps its glow visible
    pub strength: f32,
    pub mode: GlowMode,
}

impl Glow {
    pub fn under(color: Color, radius: f32) -> Self {
        Self {
            radius,
            color,
            offset: (0.0, 0.0),
            strength: 1.0,
            mode: GlowMode::Under,
        }
    }

    pub fn add(color: Color, radius: f32) -> Self {
        Self {
            mode: GlowMode::Add,
            ..Self::under(color, radius)
        }
    }

    pub fn bloom(radius: f32, threshold: f32) -> Self {
        Self {
            mode: GlowMode::Bloom { threshold },
            ..Self::under(Color::WHITE, radius)
        }
    }

    pub fn offset(mut self, dx: f32, dy: f32) -> Self {
        self.offset = (dx, dy);
        self
    }

    pub fn strength(mut self, strength: f32) -> Self {
        self.strength = strength;
        self
    }
}

// a group drawn into its own picture first, then put back with effects, like a compose graphics layer
#[derive(Clone)]
pub struct Layer {
    pub bounds: Rect,
    pub opacity: f32,
    pub blur: f32,
    pub glow: Option<Glow>,
    pub radii: [f32; 4],
    pub masks: [Option<Mask>; 2],
    pub scale: f32,
    pub translate: (f32, f32),
    pub saturation: f32,
    pub brightness: f32,
    // active clip rect in physical pixels when this layer opened, so clipped layers only allocate what can show
    pub(crate) clip: [f32; 4],
}

impl Layer {
    pub fn new(bounds: Rect) -> Self {
        Self {
            bounds,
            opacity: 1.0,
            blur: 0.0,
            glow: None,
            radii: [0.0; 4],
            masks: [None; 2],
            scale: 1.0,
            translate: (0.0, 0.0),
            saturation: 1.0,
            brightness: 1.0,
            clip: NO_CLIP,
        }
    }

    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    pub fn blur(mut self, radius: f32) -> Self {
        self.blur = radius;
        self
    }

    pub fn glow(mut self, glow: Glow) -> Self {
        self.glow = Some(glow);
        self
    }

    pub fn radius(mut self, r: f32) -> Self {
        self.radii = [r; 4];
        self
    }

    pub fn radii(mut self, r: [f32; 4]) -> Self {
        self.radii = r;
        self
    }

    // fills the first free mask slot, a third one is ignored
    pub fn mask(mut self, mask: Mask) -> Self {
        if let Some(slot) = self.masks.iter_mut().find(|m| m.is_none()) {
            *slot = Some(mask);
        }
        self
    }

    pub fn scale(mut self, s: f32) -> Self {
        self.scale = s;
        self
    }

    pub fn translate(mut self, dx: f32, dy: f32) -> Self {
        self.translate = (dx, dy);
        self
    }

    pub fn saturation(mut self, s: f32) -> Self {
        self.saturation = s;
        self
    }

    pub fn brightness(mut self, b: f32) -> Self {
        self.brightness = b;
        self
    }
}

// which edge a progressive blur is strongest at
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug)]
pub enum BackdropBlur {
    Gaussian(f32),
    // sharp at one end, growing to radius at the other, full strength ramp of the way along
    Progressive { radius: f32, toward: Edge, ramp: f32 },
}

// glass, whatever is already drawn under rect blurred and adjusted, then clipped to the rounded shape
#[derive(Clone)]
pub struct Backdrop {
    pub rect: Rect,
    pub radii: [f32; 4],
    pub blur: BackdropBlur,
    pub saturation: f32,
    pub brightness: f32,
    pub opacity: f32,
    pub mask: Option<Mask>,
    pub tint: Option<Color>,
    // the clip it was recorded under, in physical pixels, so it never shows past what's around it
    pub(crate) clip: [f32; 4],
}

impl Backdrop {
    pub fn blur(rect: Rect, radius: f32) -> Self {
        Self {
            rect,
            radii: [0.0; 4],
            blur: BackdropBlur::Gaussian(radius),
            saturation: 1.0,
            brightness: 1.0,
            opacity: 1.0,
            mask: None,
            tint: None,
            clip: NO_CLIP,
        }
    }

    pub fn progressive(rect: Rect, radius: f32, toward: Edge) -> Self {
        Self {
            blur: BackdropBlur::Progressive {
                radius,
                toward,
                ramp: 1.0,
            },
            ..Self::blur(rect, 0.0)
        }
    }

    pub fn ramp(mut self, ramp: f32) -> Self {
        if let BackdropBlur::Progressive { ramp: r, .. } = &mut self.blur {
            *r = ramp;
        }
        self
    }

    pub fn radius(mut self, r: f32) -> Self {
        self.radii = [r; 4];
        self
    }

    pub fn saturation(mut self, s: f32) -> Self {
        self.saturation = s;
        self
    }

    pub fn brightness(mut self, b: f32) -> Self {
        self.brightness = b;
        self
    }

    pub fn opacity(mut self, o: f32) -> Self {
        self.opacity = o;
        self
    }

    pub fn mask(mut self, mask: Mask) -> Self {
        self.mask = Some(mask);
        self
    }

    pub fn tint(mut self, c: Color) -> Self {
        self.tint = Some(c);
        self
    }
}

// a move and uniform scale in physical pixels, p becomes p * s + t
#[derive(Clone, Copy, Debug)]
struct Xf {
    s: f32,
    tx: f32,
    ty: f32,
}

impl Xf {
    const IDENTITY: Xf = Xf {
        s: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    fn point(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.s + self.tx, y * self.s + self.ty)
    }

    fn rect(&self, r: [f32; 4]) -> [f32; 4] {
        let (x, y) = self.point(r[0], r[1]);
        [x, y, r[2] * self.s, r[3] * self.s]
    }
}

fn premul(c: Color) -> [f32; 4] {
    [c.r * c.a, c.g * c.a, c.b * c.a, c.a]
}

fn px(r: Rect, s: f32) -> [f32; 4] {
    [r.x * s, r.y * s, r.w * s, r.h * s]
}

pub struct Scene {
    pub background: Color,
    pub(crate) scale: f32,
    pub(crate) quads: Vec<Quad>,
    pub(crate) cmds: Vec<Cmd>,
    pub(crate) layers: Vec<Layer>,
    pub(crate) backdrops: Vec<Backdrop>,
    width: f32,
    height: f32,
    clips: Vec<([f32; 4], f32)>,
    transforms: Vec<Xf>,
    opacities: Vec<f32>,
    open_layers: usize,
}

impl Default for Scene {
    fn default() -> Self {
        Self::new()
    }
}

impl Scene {
    pub fn new() -> Self {
        Self {
            background: Color::BLACK,
            scale: 1.0,
            quads: Vec::new(),
            cmds: Vec::new(),
            layers: Vec::new(),
            backdrops: Vec::new(),
            width: 0.0,
            height: 0.0,
            clips: Vec::new(),
            transforms: Vec::new(),
            opacities: Vec::new(),
            open_layers: 0,
        }
    }

    // starts a new frame, keeping the allocations from the last one
    pub fn begin(&mut self, width: f32, height: f32, scale: f32) {
        self.width = width;
        self.height = height;
        self.scale = scale;
        self.quads.clear();
        self.cmds.clear();
        self.layers.clear();
        self.backdrops.clear();
        self.clips.clear();
        self.transforms.clear();
        self.opacities.clear();
        self.open_layers = 0;
    }

    pub fn width(&self) -> f32 {
        self.width
    }

    pub fn height(&self) -> f32 {
        self.height
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub fn fill(&mut self, rect: Rect, radius: f32, fill: impl Into<Fill>) {
        self.fill_corners(rect, [radius; 4], fill);
    }

    // radii run the way css writes them: top-left, top-right, bottom-right, bottom-left
    pub fn fill_corners(&mut self, rect: Rect, radii: [f32; 4], fill: impl Into<Fill>) {
        let quad = self.shape_quad(rect, radii, fill.into(), 0.0, 0.0);
        self.push_quad(quad, QuadTex::None);
    }

    // css border: drawn inside the rect
    pub fn stroke(&mut self, rect: Rect, radii: [f32; 4], width: f32, color: Color) {
        let quad = self.shape_quad(rect, radii, Fill::Solid(color), width, 0.0);
        self.push_quad(quad, QuadTex::None);
    }

    // a border drawn outside the rect, gap away from it: the focus ring
    pub fn ring(&mut self, rect: Rect, radii: [f32; 4], width: f32, gap: f32, color: Color) {
        let grow = gap + width;
        self.stroke(rect.outset(grow), radii.map(|r| r + grow), width, color);
    }

    // a rounded rect with an edge this soft, a drop shadow that costs one quad instead of a blur pass
    pub fn soft(&mut self, rect: Rect, radius: f32, feather: f32, color: Color) {
        let quad = self.shape_quad(rect, [radius; 4], Fill::Solid(color), 0.0, feather);
        self.push_quad(quad, QuadTex::None);
    }

    // css linear-gradient, angle in css degrees (0 up, 90 right, 180 down); stops are (position 0 to 1, colour) in order
    pub fn gradient(&mut self, rect: Rect, radii: [f32; 4], angle_deg: f32, stops: &[(f32, Color)]) {
        match stops {
            [] => return,
            [(_, c)] => return self.fill_corners(rect, radii, *c),
            _ => {}
        }
        let angle = angle_deg.rem_euclid(360.0);
        if angle % 90.0 < 1e-3 || angle % 90.0 > 90.0 - 1e-3 {
            self.gradient_bands(rect, radii, (angle / 90.0).round() as u32 % 4, stops);
            return;
        }
        debug_assert!(
            stops.len() == 2,
            "gradients at {angle_deg} degrees take exactly two stops"
        );
        let a = angle.to_radians();
        let dir = (a.sin(), -a.cos());
        let len = (rect.w * a.sin()).abs() + (rect.h * a.cos()).abs();
        let c = (rect.x + rect.w * 0.5, rect.y + rect.h * 0.5);
        let at = |t: f32| (c.0 + dir.0 * len * (t - 0.5), c.1 + dir.1 * len * (t - 0.5));
        let (first, last) = (stops[0], stops[stops.len() - 1]);
        let fill = Fill::Linear {
            from: at(first.0),
            to: at(last.0),
            start: first.1,
            end: last.1,
        };
        self.fill_corners(rect, radii, fill);
    }

    // one quad per pair of neighbouring stops, each the whole rounded rect clipped to its band
    fn gradient_bands(&mut self, rect: Rect, radii: [f32; 4], quarter: u32, stops: &[(f32, Color)]) {
        let vertical = quarter.is_multiple_of(2);
        let (origin, extent) = if vertical { (rect.y, rect.h) } else { (rect.x, rect.w) };
        // 0 runs up and 270 runs left, so those count from the far edge
        let reversed = quarter == 0 || quarter == 3;
        let pos = |t: f32| {
            if reversed {
                origin + extent * (1.0 - t)
            } else {
                origin + extent * t
            }
        };
        let mut list: Vec<(f32, Color)> = stops.to_vec();
        if list[0].0 > 0.0 {
            list.insert(0, (0.0, list[0].1));
        }
        if list[list.len() - 1].0 < 1.0 {
            list.push((1.0, list[list.len() - 1].1));
        }
        let xf = self.xf();
        let (outer, _) = self.clip();
        for pair in list.windows(2) {
            let ((t0, c0), (t1, c1)) = (pair[0], pair[1]);
            let (p0, p1) = (pos(t0), pos(t1));
            let (lo, hi) = (p0.min(p1), p0.max(p1));
            let band = if vertical {
                Rect::from_edges(rect.x, lo, rect.right(), hi)
            } else {
                Rect::from_edges(lo, rect.y, hi, rect.bottom())
            };
            let (from, to) = if vertical {
                ((rect.x, p0), (rect.x, p1))
            } else {
                ((p0, rect.y), (p1, rect.y))
            };
            let mut quad = self.shape_quad(
                rect,
                radii,
                Fill::Linear {
                    from,
                    to,
                    start: c0,
                    end: c1,
                },
                0.0,
                0.0,
            );
            // one band is the whole rect, so the enclosing rounded clip stays as it is
            // shortcut: inner bands of 3+ stops swap it for their own rectangle and lose its rounded corners, fine until a rounded clip wraps such a gradient
            if list.len() > 2 {
                let b = xf.rect(px(band, self.scale));
                quad.clip = [
                    b[0].max(outer[0]),
                    b[1].max(outer[1]),
                    (b[0] + b[2]).min(outer[2]),
                    (b[1] + b[3]).min(outer[3]),
                ];
                quad.params[2] = 0.0;
            }
            self.push_quad(quad, QuadTex::None);
        }
    }

    // a horizontal or vertical line that always lands on whole device pixels, at least one pixel thick
    pub fn hairline(&mut self, from: (f32, f32), to: (f32, f32), width: f32, color: Color) {
        let s = self.scale;
        let thick = (width * s).round().max(1.0);
        let horizontal = from.1 == to.1;
        debug_assert!(horizontal || from.0 == to.0, "hairlines are axis-aligned");
        let rect = if horizontal {
            [
                from.0.min(to.0) * s,
                (from.1 * s).round(),
                (to.0 - from.0).abs() * s,
                thick,
            ]
        } else {
            [
                (from.0 * s).round(),
                from.1.min(to.1) * s,
                thick,
                (to.1 - from.1).abs() * s,
            ]
        };
        let (clip, clip_radius) = self.clip();
        let quad = Quad {
            rect,
            radii: [0.0; 4],
            color: premul(color),
            color2: [0.0; 4],
            grad: [0.0; 4],
            uv: [0.0; 4],
            clip,
            params: [SOLID, 0.0, clip_radius, 0.0],
        };
        self.push_quad(quad, QuadTex::None);
    }

    // css box-shadow: a gaussian-blurred copy of the rect, moved by the offset and grown by the spread
    pub fn shadow(&mut self, rect: Rect, radii: [f32; 4], shadow: Shadow) {
        let shape = rect.translate(shadow.dx, shadow.dy).outset(shadow.spread);
        let radii = radii.map(|r| (r + shadow.spread).max(0.0));
        let sigma = shadow.blur * 0.5;
        if sigma <= 0.0 {
            return self.fill_corners(shape, radii, shadow.color);
        }
        let s = self.scale;
        let (clip, clip_radius) = self.clip();
        let quad = Quad {
            rect: px(shape.outset(sigma * 3.0), s),
            radii: radii.map(|r| r * s),
            color: premul(shadow.color),
            color2: [0.0; 4],
            grad: [0.0; 4],
            uv: px(shape, s),
            clip,
            params: [SHADOW, 0.0, clip_radius, sigma * s],
        };
        self.push_quad(quad, QuadTex::None);
    }

    // a ring segment with round caps, turns count from 12 o'clock clockwise, a full circle when they span one turn
    pub fn arc(&mut self, center: (f32, f32), radius: f32, width: f32, from_turn: f32, to_turn: f32, color: Color) {
        if to_turn <= from_turn {
            return;
        }
        let s = self.scale;
        let half = radius + width * 0.5;
        let full = if to_turn - from_turn >= 1.0 { 1.0 } else { 0.0 };
        let (clip, clip_radius) = self.clip();
        let quad = Quad {
            rect: px(Rect::new(center.0 - half, center.1 - half, half * 2.0, half * 2.0), s),
            radii: [0.0; 4],
            color: premul(color),
            color2: [0.0; 4],
            grad: [from_turn, to_turn, full, 0.0],
            uv: [0.0; 4],
            clip,
            params: [ARC, width * s, clip_radius, 0.0],
        };
        self.push_quad(quad, QuadTex::None);
    }

    // the colour wheel inside rect's circle, red at 12 o'clock and clockwise through yellow, green, cyan, blue, magenta
    pub fn hue_disc(&mut self, rect: Rect) {
        let (clip, clip_radius) = self.clip();
        let quad = Quad {
            rect: px(rect, self.scale),
            radii: [0.0; 4],
            color: [1.0; 4],
            color2: [0.0; 4],
            grad: [0.0; 4],
            uv: [0.0; 4],
            clip,
            params: [HUE, 0.0, clip_radius, 0.0],
        };
        self.push_quad(quad, QuadTex::None);
    }

    // a sub-region of an image, flipped when u0 > u1 or v0 > v1
    pub fn image(&mut self, image: ImageId, rect: Rect, uv: [f32; 4], radii: [f32; 4], opacity: f32) {
        let s = self.scale;
        let (clip, clip_radius) = self.clip();
        let quad = Quad {
            rect: px(rect, s),
            radii: radii.map(|r| r * s),
            color: [opacity; 4],
            color2: [0.0; 4],
            grad: [0.0; 4],
            uv,
            clip,
            params: [IMAGE, 0.0, clip_radius, 0.0],
        };
        self.push_quad(quad, QuadTex::Image(image));
    }

    // an image faded in along up to two ramps, each from a point where it's clear to one where it's whole (scene units)
    pub fn image_ramped(&mut self, image: ImageId, rect: Rect, uv: [f32; 4], opacity: f32, ramps: [Option<Ramp>; 2]) {
        let s = self.scale;
        let (clip, clip_radius) = self.clip();
        let points =
            |r: Option<((f32, f32), (f32, f32))>| r.map_or([0.0; 4], |(a, b)| [a.0 * s, a.1 * s, b.0 * s, b.1 * s]);
        let quad = Quad {
            rect: px(rect, s),
            radii: [0.0; 4],
            color: [opacity; 4],
            color2: points(ramps[1]),
            grad: points(ramps[0]),
            uv,
            clip,
            params: [IMAGE_RAMP, 0.0, clip_radius, 0.0],
        };
        self.push_quad(quad, QuadTex::Image(image));
    }

    // lays the text out (cached), draws it with its top-left at x, y, and says how big it came out
    pub fn text(&mut self, text: &mut TextSystem, s: &str, x: f32, y: f32, style: &TextStyle) -> (f32, f32) {
        let laid = text.layout(s, style, self.scale);
        self.draw_laid(text, &laid, &[], x, y, style)
    }

    // spans share the style's family and size, and what they leave unset they inherit from it
    pub fn spans(&mut self, text: &mut TextSystem, spans: &[Span], x: f32, y: f32, style: &TextStyle) -> (f32, f32) {
        let laid = text.layout_spans(spans, style, self.scale);
        self.draw_laid(text, &laid, spans, x, y, style)
    }

    fn draw_laid(
        &mut self,
        text: &mut TextSystem,
        laid: &Laid,
        spans: &[Span],
        x: f32,
        y: f32,
        style: &TextStyle,
    ) -> (f32, f32) {
        let scale = self.scale;
        let ox = (x * scale).round() as i32;
        let oy = (y * scale).round() as i32;
        let (clip, clip_radius) = self.clip();
        let (mask_size, color_size) = (text.mask_size() as f32, text.color_size() as f32);
        let color_of = |span: usize| spans.get(span).and_then(|s| s.color).unwrap_or(style.color);
        for g in &laid.glyphs {
            let Some(slot) = text.glyph(g.key) else { continue };
            let color = color_of(g.span);
            // extend 0.5px into the glyph's zeroed atlas border so scaled or subpixel glyphs feather cleanly instead of clipping at the quad edge
            let gx = (ox + g.x + slot.left) as f32 - 0.5;
            let gy = (oy + g.y - slot.top) as f32 - 0.5;
            let (w, h) = (slot.w as f32 + 1.0, slot.h as f32 + 1.0);
            let atlas = if slot.color { color_size } else { mask_size };
            let (u, v) = ((slot.x as f32 - 0.5) / atlas, (slot.y as f32 - 0.5) / atlas);
            let quad = Quad {
                rect: [gx, gy, w, h],
                radii: [0.0; 4],
                color: if slot.color { [color.a; 4] } else { premul(color) },
                color2: [0.0; 4],
                grad: [0.0; 4],
                uv: [u, v, u + w / atlas, v + h / atlas],
                clip,
                params: [if slot.color { COLOR_GLYPH } else { GLYPH }, 0.0, clip_radius, 0.0],
            };
            self.push_quad(
                quad,
                if slot.color {
                    QuadTex::GlyphColor
                } else {
                    QuadTex::GlyphMask
                },
            );
        }
        let (offset, thickness) = style.underline.unwrap_or(DEFAULT_UNDERLINE);
        for r in &laid.rules {
            // whole device pixels so the line is as crisp as the glyphs above it
            let baseline = (laid.lines[r.line].baseline * scale).round() + (offset * scale).round();
            let rect = Rect::new(
                ox as f32 + (r.x * scale).round(),
                oy as f32 + baseline,
                (r.w * scale).round(),
                (thickness * scale).round().max(1.0),
            );
            let quad = self.shape_quad(
                rect.scaled(1.0 / scale),
                [0.0; 4],
                Fill::Solid(color_of(r.span)),
                0.0,
                0.0,
            );
            self.push_quad(quad, QuadTex::None);
        }
        (laid.width, laid.height)
    }

    // text drawn a glyph at a time with look deciding each one's colour, sweep, lift and growth, which is the lyrics' karaoke
    pub fn text_glyphs(
        &mut self,
        text: &mut TextSystem,
        s: &str,
        x: f32,
        y: f32,
        style: &TextStyle,
        mut look: impl FnMut(&GlyphAt) -> GlyphLook,
    ) -> (f32, f32) {
        let scale = self.scale;
        let laid = text.layout(s, style, scale);
        let (ox, oy) = ((x * scale).round(), (y * scale).round());
        let (clip, clip_radius) = self.clip();
        let mask_size = text.mask_size() as f32;
        for g in &laid.glyphs {
            let at = GlyphAt {
                start: g.start,
                line: g.line,
                left: g.left,
                advance: g.advance,
            };
            let wanted = look(&at);
            // colour glyphs (emoji) can't be tinted or swept, so they keep the plain path's look
            let Some(slot) = text.glyph(g.key).filter(|slot| !slot.color) else {
                continue;
            };
            let (w, h) = (slot.w as f32 + 1.0, slot.h as f32 + 1.0);
            let (gx, gy) = (ox + (g.x + slot.left) as f32 - 0.5, oy + (g.y - slot.top) as f32 - 0.5);
            // grown about the middle of its advance on the baseline, then moved
            let (px, py) = (ox + (g.left + g.advance * 0.5) * scale, oy + g.y as f32);
            let k = wanted.scale;
            let rect = [
                px + (gx - px) * k + wanted.dx * scale,
                py + (gy - py) * k + wanted.dy * scale,
                w * k,
                h * k,
            ];
            let (u, v) = ((slot.x as f32 - 0.5) / mask_size, (slot.y as f32 - 0.5) / mask_size);
            let (kind, color2, grad) = match wanted.sweep {
                Some((from, to, end)) => (GLYPH_SWEEP, premul(end), [ox + from * scale, 0.0, ox + to * scale, 0.0]),
                None => (GLYPH, [0.0; 4], [0.0; 4]),
            };
            let quad = Quad {
                rect,
                radii: [0.0; 4],
                color: premul(wanted.color),
                color2,
                grad,
                uv: [u, v, u + w / mask_size, v + h / mask_size],
                clip,
                params: [kind, 0.0, clip_radius, 0.0],
            };
            self.push_quad(quad, QuadTex::GlyphMask);
        }
        (laid.width, laid.height)
    }

    // a mask already in the glyph atlas (an icon), its top-left at x, y in physical pixels, tinted with color
    pub(crate) fn mask(&mut self, text: &TextSystem, slot: GlyphSlot, x: f32, y: f32, color: Color) {
        let (clip, clip_radius) = self.clip();
        let atlas = text.mask_size() as f32;
        let (w, h) = (slot.w as f32 + 1.0, slot.h as f32 + 1.0);
        let (u, v) = ((slot.x as f32 - 0.5) / atlas, (slot.y as f32 - 0.5) / atlas);
        let quad = Quad {
            rect: [x - 0.5, y - 0.5, w, h],
            radii: [0.0; 4],
            color: premul(color),
            color2: [0.0; 4],
            grad: [0.0; 4],
            uv: [u, v, u + w / atlas, v + h / atlas],
            clip,
            params: [GLYPH, 0.0, clip_radius, 0.0],
        };
        self.push_quad(quad, QuadTex::GlyphMask);
    }

    pub fn push_clip(&mut self, rect: Rect, radius: f32) {
        let (outer, _) = self.clip();
        let xf = self.xf();
        let r = xf.rect(px(rect, self.scale));
        let inner = [
            r[0].max(outer[0]),
            r[1].max(outer[1]),
            (r[0] + r[2]).min(outer[2]),
            (r[1] + r[3]).min(outer[3]),
        ];
        self.clips.push((inner, radius * self.scale * xf.s));
    }

    pub fn pop_clip(&mut self) {
        self.clips.pop();
    }

    // scales what's drawn next about pivot and moves it by offset (scene units), the way a css transform moves a finished box
    pub fn push_transform(&mut self, scale: f32, pivot: (f32, f32), offset: (f32, f32)) {
        let s = self.scale;
        let local = Xf {
            s: scale,
            tx: pivot.0 * s * (1.0 - scale) + offset.0 * s,
            ty: pivot.1 * s * (1.0 - scale) + offset.1 * s,
        };
        let outer = self.xf();
        self.transforms.push(Xf {
            s: local.s * outer.s,
            tx: local.tx * outer.s + outer.tx,
            ty: local.ty * outer.s + outer.ty,
        });
    }

    pub fn pop_transform(&mut self) {
        self.transforms.pop();
    }

    // fades everything drawn next, each shape on its own so overlapping shapes show through each other like css opacity on a plain box
    pub fn push_opacity(&mut self, opacity: f32) {
        let outer = self.opacity();
        self.opacities.push(outer * opacity.clamp(0.0, 1.0));
    }

    pub fn pop_opacity(&mut self) {
        self.opacities.pop();
    }

    pub fn push_layer(&mut self, mut layer: Layer) {
        layer.bounds = self.place(layer.bounds);
        layer.radii = layer.radii.map(|r| r * self.xf().s);
        layer.clip = self.clip().0;
        self.layers.push(layer);
        self.cmds.push(Cmd::PushLayer(self.layers.len() - 1));
        self.open_layers += 1;
    }

    pub fn pop_layer(&mut self) {
        if self.open_layers == 0 {
            return;
        }
        self.open_layers -= 1;
        self.cmds.push(Cmd::PopLayer);
    }

    pub fn backdrop(&mut self, mut backdrop: Backdrop) {
        backdrop.rect = self.place(backdrop.rect);
        backdrop.radii = backdrop.radii.map(|r| r * self.xf().s);
        backdrop.opacity *= self.opacity();
        backdrop.clip = self.clip().0;
        self.backdrops.push(backdrop);
        self.cmds.push(Cmd::Backdrop(self.backdrops.len() - 1));
    }

    // a layer left open would never be put back, so close any the caller forgot
    pub(crate) fn finish(&mut self) {
        while self.open_layers > 0 {
            self.pop_layer();
        }
    }

    fn clip(&self) -> ([f32; 4], f32) {
        self.clips.last().copied().unwrap_or((NO_CLIP, 0.0))
    }

    fn xf(&self) -> Xf {
        self.transforms.last().copied().unwrap_or(Xf::IDENTITY)
    }

    fn opacity(&self) -> f32 {
        self.opacities.last().copied().unwrap_or(1.0)
    }

    // a scene-unit rect moved by the current transform, for things the renderer places itself (layers, glass)
    fn place(&self, rect: Rect) -> Rect {
        let r = self.xf().rect(px(rect, self.scale));
        Rect::new(
            r[0] / self.scale,
            r[1] / self.scale,
            r[2] / self.scale,
            r[3] / self.scale,
        )
    }

    fn shape_quad(&self, rect: Rect, radii: [f32; 4], fill: Fill, border: f32, feather: f32) -> Quad {
        let s = self.scale;
        let (clip, clip_radius) = self.clip();
        let (kind, color, color2, grad) = match fill {
            Fill::Solid(c) => (SOLID, premul(c), [0.0; 4], [0.0; 4]),
            Fill::Linear { from, to, start, end } => (
                LINEAR,
                premul(start),
                premul(end),
                [from.0 * s, from.1 * s, to.0 * s, to.1 * s],
            ),
            Fill::Radial {
                center,
                radius,
                inner,
                outer,
                eased,
            } => (
                if eased { RADIAL_EASED } else { RADIAL },
                premul(inner),
                premul(outer),
                [center.0 * s, center.1 * s, radius.0 * s, radius.1 * s],
            ),
        };
        Quad {
            rect: px(rect, s),
            radii: radii.map(|r| r * s),
            color,
            color2,
            grad,
            uv: [0.0; 4],
            clip,
            params: [kind, border * s, clip_radius, feather * s],
        }
    }

    // quads join the last batch when they can share its texture, and plain shapes read no texture so they always can
    fn push_quad(&mut self, mut quad: Quad, tex: QuadTex) {
        let xf = self.xf();
        if xf.s != 1.0 || xf.tx != 0.0 || xf.ty != 0.0 {
            quad.rect = xf.rect(quad.rect);
            quad.radii = quad.radii.map(|r| r * xf.s);
            quad.params[1] *= xf.s;
            quad.params[3] *= xf.s;
            let kind = quad.params[0];
            if kind == LINEAR || kind == GLYPH_SWEEP {
                let (a, b) = (
                    xf.point(quad.grad[0], quad.grad[1]),
                    xf.point(quad.grad[2], quad.grad[3]),
                );
                quad.grad = [a.0, a.1, b.0, b.1];
            } else if kind == IMAGE_RAMP {
                let (a, b) = (
                    xf.point(quad.grad[0], quad.grad[1]),
                    xf.point(quad.grad[2], quad.grad[3]),
                );
                let (c, d) = (
                    xf.point(quad.color2[0], quad.color2[1]),
                    xf.point(quad.color2[2], quad.color2[3]),
                );
                quad.grad = [a.0, a.1, b.0, b.1];
                quad.color2 = [c.0, c.1, d.0, d.1];
            } else if kind == RADIAL || kind == RADIAL_EASED {
                let c = xf.point(quad.grad[0], quad.grad[1]);
                quad.grad = [c.0, c.1, quad.grad[2] * xf.s, quad.grad[3] * xf.s];
            } else if kind == SHADOW {
                quad.uv = xf.rect(quad.uv);
            }
        }
        let alpha = self.opacity();
        if alpha <= 0.0005 {
            return;
        }
        if alpha < 1.0 {
            quad.color = quad.color.map(|c| c * alpha);
            // a ramped image keeps its second ramp's points in color2, which aren't a colour to fade
            if quad.params[0] != IMAGE_RAMP {
                quad.color2 = quad.color2.map(|c| c * alpha);
            }
        }
        // drop invisible or completely clipped quads before they break a texture batch or hit the gpu
        if quad.color[3] <= 0.0005 && quad.color2[3] <= 0.0005 {
            return;
        }
        let pad = 1.0 + quad.params[3];
        let x0 = (quad.rect[0] - pad).max(quad.clip[0]);
        let y0 = (quad.rect[1] - pad).max(quad.clip[1]);
        let x1 = (quad.rect[0] + quad.rect[2] + pad).min(quad.clip[2]);
        let y1 = (quad.rect[1] + quad.rect[3] + pad).min(quad.clip[3]);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let index = self.quads.len() as u32;
        self.quads.push(quad);
        if let Some(Cmd::Quads { end, tex: batch, .. }) = self.cmds.last_mut() {
            if *batch == tex || tex == QuadTex::None {
                *end = index + 1;
                return;
            }
            if *batch == QuadTex::None {
                *batch = tex;
                *end = index + 1;
                return;
            }
        }
        self.cmds.push(Cmd::Quads {
            start: index,
            end: index + 1,
            tex,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene(scale: f32) -> Scene {
        let mut s = Scene::new();
        s.begin(1000.0, 1000.0, scale);
        s
    }

    #[test]
    fn quad_is_128_bytes() {
        assert_eq!(std::mem::size_of::<Quad>(), 128);
    }

    #[test]
    fn fill_corners_scales_rect_and_radii() {
        let mut s = scene(2.0);
        s.fill_corners(Rect::new(10.0, 20.0, 100.0, 50.0), [1.0, 2.0, 3.0, 4.0], Color::WHITE);
        assert_eq!(s.quads[0].rect, [20.0, 40.0, 200.0, 100.0]);
        assert_eq!(s.quads[0].radii, [2.0, 4.0, 6.0, 8.0]);
    }

    #[test]
    fn gradient_180_three_stops_makes_two_bands() {
        let (a, b, c) = (Color::hex(0xff0000), Color::hex(0x00ff00), Color::hex(0x0000ff));
        let mut s = scene(1.0);
        s.gradient(
            Rect::new(0.0, 0.0, 100.0, 560.0),
            [0.0; 4],
            180.0,
            &[(0.0, a), (0.55, b), (1.0, c)],
        );
        assert_eq!(s.quads.len(), 2);
        let (q0, q1) = (&s.quads[0], &s.quads[1]);
        assert_eq!(
            (q0.params[0], q0.grad, q0.color, q0.color2),
            (LINEAR, [0.0, 0.0, 0.0, 308.0], premul(a), premul(b))
        );
        assert_eq!((q0.clip[1], q0.clip[3]), (0.0, 308.0));
        assert_eq!(
            (q1.params[0], q1.grad, q1.color, q1.color2),
            (LINEAR, [0.0, 308.0, 0.0, 560.0], premul(b), premul(c))
        );
        assert_eq!((q1.clip[1], q1.clip[3]), (308.0, 560.0));
    }

    #[test]
    fn two_stop_gradient_keeps_the_rounded_clip() {
        let mut s = scene(1.0);
        s.push_clip(Rect::new(0.0, 0.0, 100.0, 100.0), 12.0);
        s.gradient(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            [0.0; 4],
            180.0,
            &[(0.0, Color::BLACK), (1.0, Color::WHITE)],
        );
        assert_eq!(s.quads[0].params[2], 12.0);
    }

    #[test]
    fn gradient_90_runs_left_to_right_and_270_back() {
        let (a, b) = (Color::BLACK, Color::WHITE);
        let mut s = scene(1.0);
        s.gradient(Rect::new(0.0, 0.0, 200.0, 50.0), [0.0; 4], 90.0, &[(0.0, a), (1.0, b)]);
        s.gradient(Rect::new(0.0, 0.0, 200.0, 50.0), [0.0; 4], 270.0, &[(0.0, a), (1.0, b)]);
        assert_eq!(s.quads[0].grad[0], 0.0);
        assert_eq!(s.quads[0].grad[2], 200.0);
        assert_eq!(s.quads[1].grad[0], 200.0);
        assert_eq!(s.quads[1].grad[2], 0.0);
    }

    #[test]
    fn gradient_at_other_angles_follows_the_css_line() {
        let mut s = scene(1.0);
        s.gradient(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            [0.0; 4],
            45.0,
            &[(0.0, Color::BLACK), (1.0, Color::WHITE)],
        );
        let g = s.quads[0].grad;
        // line length is 100 * sin 45 * 2 = 141.4 along the diagonal, through the middle
        let len = ((g[2] - g[0]).powi(2) + (g[3] - g[1]).powi(2)).sqrt();
        assert!((len - 141.42).abs() < 0.01, "{len}");
        assert!(((g[0] + g[2]) / 2.0 - 50.0).abs() < 1e-3);
    }

    #[test]
    fn hairline_snaps_to_device_pixels_at_125() {
        let mut s = scene(1.25);
        s.hairline((0.0, 10.3), (100.0, 10.3), 1.0, Color::WHITE);
        assert_eq!((s.quads[0].rect[1], s.quads[0].rect[3]), (13.0, 1.0));
    }

    #[test]
    fn shadow_quad_reaches_three_sigma() {
        let mut s = scene(1.0);
        s.shadow(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            [0.0; 4],
            Shadow::css(0.0, 30.0, 80.0, Color::rgba(0.0, 0.0, 0.0, 0.5)),
        );
        let q = &s.quads[0];
        assert_eq!(q.rect, [-120.0, -90.0, 340.0, 340.0]);
        assert_eq!((q.params[0], q.params[3]), (SHADOW, 40.0));
        assert_eq!(q.uv, [0.0, 30.0, 100.0, 100.0]);
    }

    #[test]
    fn ring_draws_outside() {
        let mut s = scene(1.0);
        s.ring(Rect::new(0.0, 0.0, 44.0, 44.0), [22.0; 4], 3.0, 0.0, Color::WHITE);
        assert_eq!(s.quads[0].rect, [-3.0, -3.0, 50.0, 50.0]);
        assert_eq!((s.quads[0].params[1], s.quads[0].radii[0]), (3.0, 25.0));
    }

    #[test]
    fn arc_full_circle_when_turns_cover_one() {
        let mut s = scene(1.0);
        s.arc((50.0, 50.0), 20.0, 4.0, 0.0, 1.0, Color::WHITE);
        s.arc((50.0, 50.0), 20.0, 4.0, 0.0, 0.42, Color::WHITE);
        assert_eq!((s.quads[0].params[0], s.quads[0].grad[2]), (ARC, 1.0));
        assert_eq!(s.quads[1].grad[2], 0.0);
        assert_eq!(s.quads[0].rect, [28.0, 28.0, 44.0, 44.0]);
    }

    #[test]
    fn mask_css_right_fade() {
        let m = Mask::css(Rect::new(0.0, 0.0, 700.0, 800.0), 90.0, 0.55, 0.98, false);
        assert!((m.from.0 - 385.0).abs() < 1e-2 && m.from.1.abs() < 1e-2);
        assert_eq!(m.alpha_from, 1.0);
        assert!((m.to.0 - 686.0).abs() < 1e-2 && m.to.1.abs() < 1e-2);
        assert_eq!(m.alpha_to, 0.0);
    }

    #[test]
    fn invisible_quads_are_dropped() {
        let mut s = scene(1.0);
        s.push_opacity(0.0004);
        s.fill(Rect::new(0.0, 0.0, 10.0, 10.0), 0.0, Color::WHITE);
        assert!(s.quads.is_empty());
    }

    #[test]
    fn transform_scales_about_pivot() {
        let mut s = scene(1.0);
        s.push_transform(0.5, (100.0, 100.0), (0.0, 0.0));
        s.fill(Rect::new(0.0, 0.0, 200.0, 200.0), 0.0, Color::WHITE);
        assert_eq!(s.quads[0].rect, [50.0, 50.0, 100.0, 100.0]);
    }

    #[test]
    fn layer_masks_fill_in_order() {
        let m = Mask::linear((0.0, 0.0), (1.0, 0.0), 1.0, 0.0);
        let l = Layer::new(Rect::default()).mask(m).mask(m).mask(m);
        assert!(l.masks[0].is_some() && l.masks[1].is_some());
    }
}
