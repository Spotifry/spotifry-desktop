// Adapted from Mochy Desktop (https://github.com/ryukeicii/Mochy-Desktop), GPL-3.0.
// text shaped by cosmic-text, with glyphs packed into our own atlas so they batch and layer with everything else

mod hit;

use crate::gfx::Color;
use cosmic_text::{
    Attrs, Buffer, CacheKey, CacheKeyFlags, Ellipsize, EllipsizeHeightLimit, FontSystem, Metrics, Shaping, SwashCache,
    SwashContent, Wrap, fontdb,
};
use etagere::{AllocId, AtlasAllocator, size2};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

const MASK_ATLAS: u32 = 2048;
const COLOR_ATLAS: u32 = 1024;

// layouts unused for this long are dropped regardless of frame rate
const LAYOUT_IDLE_AGE: Duration = Duration::from_secs(15);
const LAYOUT_SWEEP_EVERY: Duration = Duration::from_secs(2);
const FONT_RELEASE_EVERY: Duration = Duration::from_secs(12);
const MAX_CACHED_LAYOUTS: usize = 1024;

// Albert Sans has no tabular figures, so every digit gets a slot this wide (in em) with the glyph centred in it
const DIGIT_SLOT: f32 = 0.655;

// the mockups' link underline when a span asks for one and the style gives no numbers
pub(crate) const DEFAULT_UNDERLINE: (f32, f32) = (3.0, 1.0);

const ALBERT: &str = "Albert Sans";
const MANROPE: &str = "Manrope";

static EMBEDDED: [&[u8]; 7] = [
    include_bytes!("../../../../assets/fonts/albertsans-400.ttf"),
    include_bytes!("../../../../assets/fonts/albertsans-500.ttf"),
    include_bytes!("../../../../assets/fonts/albertsans-600.ttf"),
    include_bytes!("../../../../assets/fonts/albertsans-700.ttf"),
    include_bytes!("../../../../assets/fonts/albertsans-800.ttf"),
    include_bytes!("../../../../assets/fonts/manrope-700.ttf"),
    include_bytes!("../../../../assets/fonts/manrope-800.ttf"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    Manrope,
    Albert,
    // a family added with add_font
    Named(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug)]
pub struct TextStyle {
    pub family: Family,
    // picks the nearest weight among the font files there are
    pub weight: u16,
    pub italic: bool,
    pub size: f32,
    pub color: Color,
    // a multiple of size; None is css `line-height: normal`
    pub line_height: Option<f32>,
    // letter spacing in em, like css letter-spacing
    pub tracking: f32,
    pub align: Align,
    pub max_width: Option<f32>,
    // past this many lines the text ends in an ellipsis, and one line never wraps, like css text-overflow
    pub max_lines: Option<usize>,
    pub tabular: bool,
    // (offset below the baseline, thickness)
    pub underline: Option<(f32, f32)>,
}

impl Family {
    // hhea ascent and descent over the em (line gap is 0 in both files)
    fn ascent_descent(self) -> (f32, f32) {
        match self {
            Family::Manrope => (1.066, 0.3),
            Family::Albert | Family::Named(_) => (0.95, 0.25),
        }
    }
}

impl TextStyle {
    fn new(family: Family, size: f32, weight: u16) -> Self {
        Self {
            family,
            weight,
            italic: false,
            size,
            color: Color::WHITE,
            line_height: None,
            tracking: 0.0,
            align: Align::Left,
            max_width: None,
            max_lines: None,
            tabular: false,
            underline: None,
        }
    }

    pub fn albert(size: f32, weight: u16) -> Self {
        Self::new(Family::Albert, size, weight)
    }

    pub fn manrope(size: f32, weight: u16) -> Self {
        Self::new(Family::Manrope, size, weight)
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    pub fn lines(mut self, lines: usize) -> Self {
        self.max_lines = Some(lines.max(1));
        self
    }

    pub fn wrap(mut self, width: f32) -> Self {
        self.max_width = Some(width);
        self
    }

    pub fn tracking(mut self, em: f32) -> Self {
        self.tracking = em;
        self
    }

    pub fn line_height(mut self, mult: f32) -> Self {
        self.line_height = Some(mult);
        self
    }

    // one line's height in px; `normal` rounds ascent and descent apart, as browsers do, so mockup layouts carry over
    pub fn line_px(&self) -> f32 {
        match self.line_height {
            Some(mult) => self.size * mult,
            None => {
                let (a, d) = self.family.ascent_descent();
                (self.size * a).round() + (self.size * d).round()
            }
        }
    }

    pub fn align(mut self, align: Align) -> Self {
        self.align = align;
        self
    }

    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    pub fn tabular(mut self) -> Self {
        self.tabular = true;
        self
    }

    pub fn underline(mut self, offset: f32, thickness: f32) -> Self {
        self.underline = Some((offset, thickness));
        self
    }
}

// a stretch of text that differs from its style; None fields inherit
#[derive(Clone, Debug)]
pub struct Span {
    pub text: String,
    pub color: Option<Color>,
    pub weight: Option<u16>,
    pub underline: bool,
}

impl Span {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            color: None,
            weight: None,
            underline: false,
        }
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    pub fn weight(mut self, weight: u16) -> Self {
        self.weight = Some(weight);
        self
    }

    pub fn underline(mut self) -> Self {
        self.underline = true;
        self
    }
}

pub struct PlacedGlyph {
    pub key: CacheKey,
    // device pixels from the text's origin, the baseline already added to y
    pub x: i32,
    pub y: i32,
    // the bytes of the text it covers, which wrapped line it's on, which span it came from
    pub start: usize,
    pub end: usize,
    pub line: usize,
    pub span: usize,
    // where it sits and how far it advances in scene units
    pub left: f32,
    pub advance: f32,
    pub rtl: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct LineInfo {
    pub top: f32,
    pub baseline: f32,
    pub width: f32,
    // bytes of the text on this line
    pub start: usize,
    pub end: usize,
}

// an underline stretch on one line, in scene units
pub(crate) struct Rule {
    pub line: usize,
    pub x: f32,
    pub w: f32,
    pub span: usize,
}

pub struct Laid {
    pub glyphs: Vec<PlacedGlyph>,
    pub width: f32,
    pub height: f32,
    pub lines: Vec<LineInfo>,
    pub(crate) rules: Vec<Rule>,
}

// a shape of our own in the glyph atlas, and when it was last drawn
struct Mask {
    slot: Option<GlyphSlot>,
    alloc: Option<AllocId>,
    used: Instant,
}

#[derive(Clone, Copy)]
pub(crate) struct GlyphSlot {
    pub color: bool,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub left: i32,
    pub top: i32,
}

// pixels waiting to be copied into an atlas texture before the frame draws
pub(crate) struct Upload {
    pub color: bool,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

struct CachedLayout {
    text: String,
    laid: Arc<Laid>,
    last_used: Instant,
}

struct Cached<T> {
    len: usize,
    value: T,
    last_used: Instant,
}

// a piece of the text with its own weight, the unit the shaper sees
struct Part<'a> {
    text: &'a str,
    weight: u16,
    underline: bool,
}

pub struct TextSystem {
    fonts: FontSystem,
    extra_fonts: Vec<&'static [u8]>,
    // background thread loads system fallback fonts so the window opens immediately with the embedded ones
    pending_fonts: Option<mpsc::Receiver<FontSystem>>,
    swash: SwashCache,
    mask_alloc: AtlasAllocator,
    color_alloc: AtlasAllocator,
    glyphs: HashMap<CacheKey, Option<GlyphSlot>>,
    masks: HashMap<u64, Mask>,
    layouts: HashMap<u64, CachedLayout>,
    measures: HashMap<u64, Cached<(f32, f32)>>,
    min_widths: HashMap<u64, Cached<f32>>,
    pub(crate) uploads: Vec<Upload>,
    // set when an atlas allocator resets so the renderer replaces the gpu texture with a clean zeroed one before uploading
    pub(crate) clear_mask: bool,
    pub(crate) clear_color: bool,
    now: Instant,
    /// Shapes used before this were not drawn by the frame being built.
    frame_began: Instant,
    last_sweep: Instant,
    last_font_release: Instant,
    pub shape_misses: u64,
    pub layout_hits: u64,
}

impl TextSystem {
    // opens immediately with only the embedded fonts while system fallback fonts (cjk, emoji, arabic) load on a thread
    pub fn new_fast(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let mut db = fontdb::Database::new();
        for bytes in EMBEDDED {
            db.load_font_source(fontdb::Source::Binary(Arc::new(bytes)));
        }
        db.set_sans_serif_family(ALBERT);
        let fonts = FontSystem::new_with_locale_and_db("en-US".into(), db);
        let (tx, rx) = mpsc::channel();
        let _ = std::thread::Builder::new().name("engine-fonts".into()).spawn(move || {
            if tx.send(load_full_fonts()).is_ok() {
                wake();
            }
        });
        let now = Instant::now();
        Self {
            fonts,
            extra_fonts: Vec::new(),
            pending_fonts: Some(rx),
            swash: SwashCache::new(),
            mask_alloc: AtlasAllocator::new(size2(MASK_ATLAS as i32, MASK_ATLAS as i32)),
            color_alloc: AtlasAllocator::new(size2(COLOR_ATLAS as i32, COLOR_ATLAS as i32)),
            glyphs: HashMap::new(),
            masks: HashMap::new(),
            layouts: HashMap::new(),
            measures: HashMap::new(),
            min_widths: HashMap::new(),
            uploads: Vec::new(),
            clear_mask: false,
            clear_color: false,
            now,
            frame_began: now,
            last_sweep: now,
            last_font_release: now,
            shape_misses: 0,
            layout_hits: 0,
        }
    }

    // swaps in the full system font set once the background scan finishes, true when it landed
    pub fn poll_fonts(&mut self) -> bool {
        let Some(rx) = &self.pending_fonts else { return false };
        match rx.try_recv() {
            Ok(full) => {
                self.fonts = full;
                self.pending_fonts = None;
                for bytes in &self.extra_fonts {
                    self.fonts
                        .db_mut()
                        .load_font_source(fontdb::Source::Binary(Arc::new(*bytes)));
                }
                // font ids change between databases, so clear cached shapes and rasterized glyphs once
                self.layouts.clear();
                self.measures.clear();
                self.min_widths.clear();
                self.glyphs.clear();
                self.masks.clear();
                self.mask_alloc.clear();
                self.color_alloc.clear();
                self.clear_mask = true;
                self.clear_color = true;
                self.uploads.clear();
                self.swash = SwashCache::new();
                true
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.pending_fonts = None;
                false
            }
            Err(mpsc::TryRecvError::Empty) => false,
        }
    }

    // a font file for Family::Named; its family name is whatever the file says
    pub fn add_font(&mut self, bytes: &'static [u8]) {
        self.extra_fonts.push(bytes);
        self.fonts
            .db_mut()
            .load_font_source(fontdb::Source::Binary(Arc::new(bytes)));
        // a shape made before the font existed may have used a fallback
        self.layouts.clear();
        self.measures.clear();
        self.min_widths.clear();
    }

    // the family name and weight of the face a glyph was drawn with
    pub fn face_of(&self, glyph: &PlacedGlyph) -> Option<(String, u16)> {
        let face = self.fonts.db().face(glyph.key.font_id)?;
        Some((face.families.first()?.0.clone(), face.weight.0))
    }

    // true when the first strong character reads right to left (lyrics pick their alignment from it)
    pub fn is_rtl(&self, s: &str) -> bool {
        unicode_bidi::BidiInfo::new(s, None)
            .paragraphs
            .first()
            .is_some_and(|p| p.level.is_rtl())
    }

    pub fn measure(&mut self, s: &str, style: &TextStyle) -> (f32, f32) {
        let key = layout_key(&[s], &[], style, 1.0);
        if let Some(c) = self.measures.get_mut(&key).filter(|c| c.len == s.len()) {
            c.last_used = self.now;
            self.layout_hits += 1;
            return c.value;
        }
        let laid = self.shape(&[plain(s, style)], style, 1.0);
        let size = (laid.width, laid.height);
        self.measures.insert(
            key,
            Cached {
                len: s.len(),
                value: size,
                last_used: self.now,
            },
        );
        size
    }

    // widest word of wrapping text for css min-content, cached per whole string instead of splitting every frame
    pub fn measure_min_width(&mut self, s: &str, style: &TextStyle) -> f32 {
        let key = layout_key(&[s], &[], style, 0.0);
        if let Some(c) = self.min_widths.get_mut(&key).filter(|c| c.len == s.len()) {
            c.last_used = self.now;
            self.layout_hits += 1;
            return c.value;
        }
        let mut flat = style.clone();
        flat.max_width = None;
        // japanese, chinese and korean break between any two characters like css
        let widest = s
            .split_whitespace()
            .flat_map(break_units)
            .map(|unit| self.measure(unit, &flat).0)
            .fold(0.0f32, f32::max);
        self.min_widths.insert(
            key,
            Cached {
                len: s.len(),
                value: widest,
                last_used: self.now,
            },
        );
        widest
    }

    pub(crate) fn mask_size(&self) -> u32 {
        MASK_ATLAS
    }

    pub(crate) fn color_size(&self) -> u32 {
        COLOR_ATLAS
    }

    pub fn layout(&mut self, s: &str, style: &TextStyle, scale: f32) -> Arc<Laid> {
        self.layout_parts(&[plain(s, style)], &[], style, scale)
    }

    pub fn layout_spans(&mut self, spans: &[Span], style: &TextStyle, scale: f32) -> Arc<Laid> {
        let parts: Vec<Part> = spans
            .iter()
            .map(|s| Part {
                text: &s.text,
                weight: s.weight.unwrap_or(style.weight),
                underline: s.underline,
            })
            .collect();
        self.layout_parts(&parts, spans, style, scale)
    }

    fn layout_parts(&mut self, parts: &[Part], spans: &[Span], style: &TextStyle, scale: f32) -> Arc<Laid> {
        let texts: Vec<&str> = parts.iter().map(|p| p.text).collect();
        let key = layout_key(&texts, spans, style, scale);
        let full: String = texts.concat();
        if let Some(c) = self.layouts.get_mut(&key).filter(|c| c.text == full) {
            c.last_used = self.now;
            self.layout_hits += 1;
            return c.laid.clone();
        }
        self.shape_misses += 1;
        let laid = Arc::new(self.shape(parts, style, scale));
        self.layouts.insert(
            key,
            CachedLayout {
                text: full,
                laid: laid.clone(),
                last_used: self.now,
            },
        );
        laid
    }

    // where a glyph sits in the atlas, drawn the first time it's asked for, none for blank ones like spaces
    pub(crate) fn glyph(&mut self, key: CacheKey) -> Option<GlyphSlot> {
        if let Some(slot) = self.glyphs.get(&key) {
            return *slot;
        }
        let slot = self.rasterize(key);
        self.glyphs.insert(key, slot);
        slot
    }

    // a mask of our own (an icon) kept in the glyph atlas under key, drawn by raster the first time it's asked for
    pub(crate) fn custom_mask(
        &mut self,
        key: u64,
        w: u32,
        h: u32,
        raster: impl FnOnce() -> Vec<u8>,
    ) -> Option<GlyphSlot> {
        let now = Instant::now();
        if let Some(m) = self.masks.get_mut(&key) {
            m.used = now;
            return m.slot;
        }
        let mut alloc = None;
        let slot = if w == 0 || h == 0 {
            None
        } else {
            self.allocate_id(false, w, h).map(|(x, y, id)| {
                alloc = Some(id);
                let data = raster();
                self.push_upload(false, x, y, w, h, &data);
                GlyphSlot {
                    color: false,
                    x,
                    y,
                    w,
                    h,
                    left: 0,
                    top: 0,
                }
            })
        };
        self.masks.insert(key, Mask { slot, alloc, used: now });
        slot
    }

    pub fn cached_layouts(&self) -> usize {
        self.layouts.len()
    }

    pub fn has_cached_layouts(&self) -> bool {
        !self.layouts.is_empty() || !self.measures.is_empty() || !self.min_widths.is_empty()
    }

    // true when any system fallback font file is currently mapped into memory
    pub fn has_loaded_fonts(&self) -> bool {
        self.fonts
            .db()
            .faces()
            .any(|f| matches!(f.source, fontdb::Source::SharedFile(..)))
    }

    // sweeps idle text caches on timers too so quiet windows let go of old shapes and heavy mapped fallback fonts
    pub fn sweep_idle(&mut self) -> bool {
        let now = Instant::now();
        self.now = now;
        let release_fonts = now.saturating_duration_since(self.last_font_release) >= FONT_RELEASE_EVERY;
        if !release_fonts
            && now.saturating_duration_since(self.last_sweep) < LAYOUT_SWEEP_EVERY
            && self.layouts.len() <= MAX_CACHED_LAYOUTS
        {
            return false;
        }
        self.last_sweep = now;
        let before = self.layouts.len() + self.measures.len() + self.min_widths.len();
        let fresh = |t: Instant| now.saturating_duration_since(t) < LAYOUT_IDLE_AGE;
        self.layouts.retain(|_, l| fresh(l.last_used));
        self.measures.retain(|_, m| fresh(m.last_used));
        self.min_widths.retain(|_, m| fresh(m.last_used));
        if self.layouts.len() > MAX_CACHED_LAYOUTS {
            self.layouts.clear();
        }
        if self.measures.len() > MAX_CACHED_LAYOUTS * 2 {
            self.measures.clear();
        }
        if self.min_widths.len() > MAX_CACHED_LAYOUTS * 2 {
            self.min_widths.clear();
        }
        let mut freed = self.layouts.len() + self.measures.len() + self.min_widths.len() != before;
        if release_fonts {
            self.last_font_release = now;
            if self.has_loaded_fonts() {
                // drawn glyphs stay in the gpu atlas and font ids stay stable, so unmapping big fallback fonts is safe
                self.swash = SwashCache::new();
                self.release_loaded_fonts();
                freed = true;
            }
        }
        freed
    }

    // clears shaped caches while unfocused without dropping glyphs already in the atlas
    pub fn trim_soft(&mut self) {
        self.layouts = HashMap::new();
        self.measures = HashMap::new();
        self.min_widths = HashMap::new();
        self.swash = SwashCache::new();
        self.release_loaded_fonts();
    }

    // cosmic-text keeps every font it opened while hunting for a missing glyph, so start it over on the same font list
    fn release_loaded_fonts(&mut self) {
        let fonts = std::mem::replace(
            &mut self.fonts,
            FontSystem::new_with_locale_and_db(String::new(), fontdb::Database::new()),
        );
        let (locale, mut db) = fonts.into_locale_and_db();
        let mapped: Vec<fontdb::ID> = db
            .faces()
            .filter(|f| matches!(f.source, fontdb::Source::SharedFile(..)))
            .map(|f| f.id)
            .collect();
        for id in mapped {
            db.make_face_data_unshared(id);
        }
        self.fonts = FontSystem::new_with_locale_and_db(locale, db);
    }

    // drops all cached shapes and rasterizer buffers while hidden so text memory stays tiny
    pub fn trim_background(&mut self) {
        self.trim_soft();
        self.glyphs = HashMap::new();
        self.masks = HashMap::new();
        self.mask_alloc.clear();
        self.color_alloc.clear();
        self.clear_mask = true;
        self.clear_color = true;
        self.uploads = Vec::new();
    }

    pub(crate) fn end_frame(&mut self) {
        self.frame_began = Instant::now();
        let _ = self.sweep_idle();
    }

    fn shape(&mut self, parts: &[Part], style: &TextStyle, scale: f32) -> Laid {
        let metrics = Metrics::new(style.size, style.line_px());
        let mut buffer = Buffer::new(&mut self.fonts, metrics);
        let single = style.max_lines == Some(1);
        buffer.set_wrap(if style.max_width.is_some() && !single {
            Wrap::WordOrGlyph
        } else {
            Wrap::None
        });
        buffer.set_size(style.max_width, None);
        if let (Some(lines), Some(_)) = (style.max_lines, style.max_width) {
            buffer.set_ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(lines)));
        }
        let attrs = |weight: u16| {
            let family = match style.family {
                Family::Manrope => cosmic_text::Family::Name(MANROPE),
                Family::Albert => cosmic_text::Family::Name(ALBERT),
                Family::Named(name) => cosmic_text::Family::Name(name),
            };
            let flags = if style.italic {
                CacheKeyFlags::FAKE_ITALIC
            } else {
                CacheKeyFlags::empty()
            };
            Attrs::new()
                .family(family)
                .weight(cosmic_text::Weight(weight))
                .letter_spacing(style.tracking)
                .cache_key_flags(flags)
        };
        let align = match style.align {
            Align::Left => None,
            Align::Center => Some(cosmic_text::Align::Center),
            Align::Right => Some(cosmic_text::Align::Right),
        };
        buffer.set_rich_text(
            parts
                .iter()
                .enumerate()
                .map(|(i, p)| (p.text, attrs(p.weight).metadata(i))),
            &attrs(style.weight),
            Shaping::Advanced,
            align,
        );
        buffer.shape_until_scroll(&mut self.fonts, false);

        // glyph byte offsets count from the start of their paragraph, so each paragraph's start is added back
        let mut bases = Vec::with_capacity(buffer.lines.len());
        let mut at = 0;
        for l in &buffer.lines {
            bases.push(at);
            at += l.text().len() + l.ending().as_str().len();
        }

        let mut out = Laid {
            glyphs: Vec::new(),
            width: 0.0,
            height: 0.0,
            lines: Vec::new(),
            rules: Vec::new(),
        };
        let mut prev_paragraph = usize::MAX;
        for (line, run) in buffer.layout_runs().enumerate() {
            let continued = std::mem::replace(&mut prev_paragraph, run.line_i) == run.line_i;
            let base = bases.get(run.line_i).copied().unwrap_or(0);
            let baseline = (run.line_y * scale).round() as i32;
            // tabular digits: every digit takes the same slot, so the line grows or shrinks by what the slots change
            let slot = DIGIT_SLOT * style.size;
            // an ellipsised wrap leaves the space it broke at in front of the next line, which css never shows
            let skip = if continued {
                let blank =
                    |g: &&cosmic_text::LayoutGlyph| run.text.get(g.start..g.end).is_some_and(|t| t.trim().is_empty());
                run.glyphs.iter().take_while(blank).count()
            } else {
                0
            };
            let mut shift = run.glyphs.get(skip).map_or(0.0, |g| run.glyphs[0].x - g.x);
            let first = out.glyphs.len();
            let mut rule: Option<(f32, f32, usize)> = None;
            for g in &run.glyphs[skip..] {
                let (mut x, mut w) = (g.x + shift, g.w);
                let digit = style.tabular
                    && !run.rtl
                    && run
                        .text
                        .get(g.start..g.end)
                        .is_some_and(|t| t.len() == 1 && t.as_bytes()[0].is_ascii_digit());
                if digit {
                    x += (slot - g.w) / 2.0;
                    shift += slot - g.w;
                    w = slot;
                }
                // whole device pixels, so a glyph is the same picture wherever it sits
                let px = ((x + g.font_size * g.x_offset) * scale).round();
                let py = ((g.y - g.font_size * g.y_offset) * scale).round();
                let (key, gx, gy) = CacheKey::new(
                    g.font_id,
                    g.glyph_id,
                    g.font_size * scale,
                    (px, 0.0),
                    g.font_weight,
                    g.cache_key_flags,
                );
                let span = g.metadata;
                out.glyphs.push(PlacedGlyph {
                    key,
                    x: gx,
                    y: baseline + gy + py as i32,
                    start: base + g.start,
                    end: base + g.end,
                    line,
                    span,
                    left: x,
                    advance: w,
                    rtl: g.level.is_rtl(),
                });
                let marked = style.underline.is_some() || parts.get(span).is_some_and(|p| p.underline);
                match (&mut rule, marked) {
                    (Some((x0, x1, _)), true) => {
                        *x0 = x0.min(x);
                        *x1 = x1.max(x + w);
                    }
                    (_, true) => rule = Some((x, x + w, span)),
                    (Some(_), false) => {
                        let (x0, x1, span) = rule.take().unwrap();
                        out.rules.push(Rule {
                            line,
                            x: x0,
                            w: x1 - x0,
                            span,
                        });
                    }
                    _ => {}
                }
            }
            if let Some((x0, x1, span)) = rule {
                out.rules.push(Rule {
                    line,
                    x: x0,
                    w: x1 - x0,
                    span,
                });
            }
            let range = &out.glyphs[first..];
            let (start, end) = match (range.iter().map(|g| g.start).min(), range.iter().map(|g| g.end).max()) {
                (Some(s), Some(e)) => (s, e),
                _ => (base, base + run.text.len()),
            };
            let width = run.line_w + shift;
            out.width = out.width.max(width);
            out.height = out.height.max(run.line_top + run.line_height);
            out.lines.push(LineInfo {
                top: run.line_top,
                baseline: run.line_y,
                width,
                start,
                end,
            });
        }
        out
    }

    fn rasterize(&mut self, key: CacheKey) -> Option<GlyphSlot> {
        let image = self.swash.get_image_uncached(&mut self.fonts, key)?;
        let (w, h) = (image.placement.width, image.placement.height);
        if w == 0 || h == 0 {
            return None;
        }
        let color = matches!(image.content, SwashContent::Color);
        let data = match image.content {
            SwashContent::Mask => image.data,
            // the gpu blends premultiplied, emoji come straight
            SwashContent::Color => premultiply(image.data),
            // we never ask for subpixel masks, but if one comes its first channel still reads as coverage
            SwashContent::SubpixelMask => image.data.chunks(4).map(|p| p[0]).collect(),
        };
        let (x, y) = self.allocate(color, w, h)?;
        self.push_upload(color, x, y, w, h, &data);
        Some(GlyphSlot {
            color,
            x,
            y,
            w,
            h,
            left: image.placement.left,
            top: image.placement.top,
        })
    }

    // uploads each glyph with its 1px transparent border explicitly zeroed so bilinear filtering never pulls stale texels
    fn push_upload(&mut self, color: bool, x: u32, y: u32, w: u32, h: u32, src: &[u8]) {
        let bpp = if color { 4 } else { 1 };
        let data = pad_border(src, w, h, bpp);
        self.uploads.push(Upload {
            color,
            x: x - 1,
            y: y - 1,
            w: w + 2,
            h: h + 2,
            data,
        });
    }

    // a pixel of gap around each glyph keeps bilinear reads from bleeding into its neighbour
    fn allocate(&mut self, color: bool, w: u32, h: u32) -> Option<(u32, u32)> {
        self.allocate_id(color, w, h).map(|(x, y, _)| (x, y))
    }

    fn allocate_id(&mut self, color: bool, w: u32, h: u32) -> Option<(u32, u32, AllocId)> {
        let size = size2(w as i32 + 2, h as i32 + 2);
        let at = |a: etagere::Allocation| (a.rectangle.min.x as u32 + 1, a.rectangle.min.y as u32 + 1, a.id);
        let alloc = if color {
            &mut self.color_alloc
        } else {
            &mut self.mask_alloc
        };
        if let Some(a) = alloc.allocate(size) {
            return Some(at(a));
        }
        // full: first give back shapes this frame has not drawn (a moving wave makes a new one each frame), so the
        // glyphs on screen aren't wiped and the text doesn't blink
        if !color {
            let alloc = &mut self.mask_alloc;
            self.masks.retain(|_, m| {
                let stale = m.used < self.frame_began;
                if stale && let Some(id) = m.alloc {
                    alloc.deallocate(id);
                }
                !stale
            });
            if let Some(a) = alloc.allocate(size) {
                return Some(at(a));
            }
        }
        // still full, so it starts over, and anything already placed this frame redraws right on the next one
        let alloc = if color {
            &mut self.color_alloc
        } else {
            &mut self.mask_alloc
        };
        alloc.clear();
        if color {
            self.clear_color = true;
        } else {
            self.clear_mask = true;
        }
        self.uploads.retain(|u| u.color != color);
        self.glyphs.retain(|_, slot| slot.is_some_and(|s| s.color != color));
        if !color {
            self.masks.clear();
        }
        let alloc = if color {
            &mut self.color_alloc
        } else {
            &mut self.mask_alloc
        };
        alloc.allocate(size).map(at)
    }
}

fn plain<'a>(s: &'a str, style: &TextStyle) -> Part<'a> {
    Part {
        text: s,
        weight: style.weight,
        underline: false,
    }
}

fn pad_border(src: &[u8], w: u32, h: u32, bpp: usize) -> Vec<u8> {
    let (w, h) = (w as usize, h as usize);
    let (pw, ph) = (w + 2, h + 2);
    let mut out = vec![0u8; pw * ph * bpp];
    let row_bytes = w * bpp;
    let dst_stride = pw * bpp;
    for row in 0..h {
        let src_start = row * row_bytes;
        let Some(line) = src.get(src_start..src_start + row_bytes) else {
            break;
        };
        let dst_start = (row + 1) * dst_stride + bpp;
        out[dst_start..dst_start + row_bytes].copy_from_slice(line);
    }
    out
}

// the pieces a word can break into, each cjk character alone and everything else kept together
fn break_units(word: &str) -> Vec<&str> {
    let cjk = |c: char| matches!(c as u32, 0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF);
    let mut out = Vec::new();
    let mut run_start = None;
    for (at, c) in word.char_indices() {
        if cjk(c) {
            if let Some(s) = run_start.take() {
                out.push(&word[s..at]);
            }
            out.push(&word[at..at + c.len_utf8()]);
        } else if run_start.is_none() {
            run_start = Some(at);
        }
    }
    if let Some(s) = run_start {
        out.push(&word[s..]);
    }
    out
}

// a fast multiply-and-xor hash, cheaper than siphash on the hot layout probes
struct Fx(u64);

impl Hasher for Fx {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut v = 0u64;
            for (i, &b) in chunk.iter().enumerate() {
                v |= (b as u64) << (i * 8);
            }
            self.0 = (self.0 ^ v).wrapping_mul(0x517c_c1b7_2722_0a95).rotate_left(5);
        }
    }

    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 32)
    }
}

fn layout_key(texts: &[&str], spans: &[Span], style: &TextStyle, scale: f32) -> u64 {
    let mut h = Fx(0xcbf2_9ce4_8422_2325);
    for t in texts {
        t.hash(&mut h);
    }
    for s in spans {
        (s.weight, s.underline).hash(&mut h);
    }
    (
        style.family,
        style.weight,
        style.italic,
        style.align,
        style.max_lines,
        style.tabular,
    )
        .hash(&mut h);
    [style.size, style.line_px(), style.tracking, scale]
        .map(f32::to_bits)
        .hash(&mut h);
    style.max_width.map(f32::to_bits).hash(&mut h);
    style.underline.map(|(a, b)| (a.to_bits(), b.to_bits())).hash(&mut h);
    h.finish()
}

// the embedded fonts first, then every system font as fallback for what they lack
fn load_full_fonts() -> FontSystem {
    let mut fonts = FontSystem::new_with_fonts(EMBEDDED.iter().map(|b| fontdb::Source::Binary(Arc::new(*b))));
    fonts.db_mut().set_sans_serif_family(ALBERT);
    fonts
}

fn premultiply(mut rgba: Vec<u8>) -> Vec<u8> {
    for p in rgba.chunks_mut(4) {
        let a = p[3] as u32;
        for c in &mut p[..3] {
            *c = ((*c as u32 * a + 127) / 255) as u8;
        }
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_and_mask_uploads_zero_their_one_pixel_border() {
        let mut ts = TextSystem::new_fast(Arc::new(|| {}));
        let slot = ts
            .custom_mask(42, 4, 3, || vec![255u8; 12])
            .expect("custom mask should allocate");
        let upload = ts.uploads.last().expect("upload should be queued");
        assert_eq!(
            (upload.x, upload.y, upload.w, upload.h),
            (slot.x - 1, slot.y - 1, slot.w + 2, slot.h + 2)
        );
        for py in 0..upload.h as usize {
            for px in 0..upload.w as usize {
                let v = upload.data[py * upload.w as usize + px];
                let border = px == 0 || py == 0 || px + 1 == upload.w as usize || py + 1 == upload.h as usize;
                assert_eq!(v, if border { 0 } else { 255 });
            }
        }
        ts.trim_background();
        assert!(ts.clear_mask && ts.clear_color && ts.uploads.is_empty());
    }

    #[test]
    fn a_full_atlas_gives_back_old_shapes_before_wiping_the_glyphs() {
        let mut ts = TextSystem::new_fast(Arc::new(|| {}));
        let big = |ts: &mut TextSystem, key: u64| ts.custom_mask(key, 1000, 1000, || vec![255u8; 1_000_000]);
        for key in 0..4 {
            assert!(big(&mut ts, key).is_some());
        }
        ts.clear_mask = false;
        // the very next frame, as a graph that changes shape every frame does
        ts.end_frame();
        // a fifth shape doesn't fit: the old four make room and the atlas isn't started over
        assert!(big(&mut ts, 99).is_some());
        assert!(!ts.clear_mask);
        assert_eq!(ts.masks.len(), 1);
    }
}
