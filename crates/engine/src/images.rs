// Adapted from Mochy Desktop (https://github.com/ryukeicii/Mochy-Desktop), GPL-3.0.
// pictures by source and size, asked for once, decoded off the UI thread, turned into gpu textures as they land,
// let go when nothing has drawn them for a while

use crate::color;
use crate::gfx::renderer::Renderer;
use crate::gfx::{Color, Gpu, ImageId, Rect};
use resvg::{tiny_skia, usvg};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

// pictures come in sizes rounded up to this, so a window that changes scale a pixel doesn't fetch everything again
const PIXEL_STEP: f32 = 32.0;
// a picture not drawn for this long before the last drawn frame goes back to the gpu; time the window sits
// still or hidden doesn't count, so covers on screen survive switching to another app
const IDLE_AGE: Duration = Duration::from_secs(120);
const LOADING_TTL: Duration = Duration::from_secs(45);
const FAILED_TTL: Duration = Duration::from_secs(60);
const SWEEP_EVERY: Duration = Duration::from_secs(2);
// the most one gap between frames adds to the drawn clock, so a still window doesn't age its pictures
const MAX_FRAME_GAP: Duration = Duration::from_secs(1);
// the gpu budget for decoded pictures; past it the oldest offscreen ones go first
const MAX_IMAGE_BYTES: usize = 192 * 1024 * 1024;
const MAX_IMAGE_DIM: u32 = 2048;
const MAX_COLOR_ENTRIES: usize = 512;
// the pre-blurred copy for glows
const SOFT_PX: u32 = 48;
const SOFT_BLUR: f32 = 2.5;
const FADE_IN: Duration = Duration::from_millis(150);

// where the pictures' bytes come from; the app's own implementation does the network and file reads
// (and must call `cover_allowed` before reading a file)
pub trait Fetcher: Send + Sync + 'static {
    fn fetch(&self, source: &str) -> Result<Vec<u8>, String>;
}

// runs a job on a background thread (the shared runtime's spawn_blocking)
pub type Spawner = Arc<dyn Fn(Box<dyn FnOnce() + Send>) + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Cover,
    Contain,
    Fill,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Img {
    pub id: ImageId,
    pub w: u32,
    pub h: u32,
    // 0 to 1 over 150 ms after the upload, so a picture fades in
    pub shown: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageColors {
    pub dominant: Option<Color>,
    pub average: Color,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageStatus {
    Missing,
    Loading,
    Ready,
    Failed,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    src: String,
    pw: u32,
    ph: u32,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Cover,
    Soft,
    Svg,
    Raw,
}

enum Slot {
    Loading {
        at: Instant,
    },
    Ready {
        id: ImageId,
        w: u32,
        h: u32,
        bytes: usize,
        // on the drawn clock
        used: Duration,
        at: Instant,
    },
    Failed {
        at: Instant,
    },
}

struct Decoded {
    w: u32,
    h: u32,
    premul: Vec<u8>,
    colors: Option<ImageColors>,
}

struct Done {
    key: Key,
    out: Option<Decoded>,
}

// what the cache needs from the gpu, so the logic runs without one in tests
pub(crate) trait Textures {
    fn upload(&mut self, w: u32, h: u32, premul: &[u8]) -> ImageId;
    fn remove(&mut self, id: ImageId);
}

struct OnGpu<'a>(&'a mut Renderer, &'a Gpu);

impl Textures for OnGpu<'_> {
    fn upload(&mut self, w: u32, h: u32, premul: &[u8]) -> ImageId {
        self.0.upload_image_premul(self.1, w, h, premul)
    }
    fn remove(&mut self, id: ImageId) {
        self.0.remove_image(id);
    }
}

pub struct ImageCache {
    fetcher: Arc<dyn Fetcher>,
    spawn: Spawner,
    wake: Arc<dyn Fn() + Send + Sync>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
    slots: HashMap<Key, Slot>,
    // by source, whatever size it was fetched at
    colors: HashMap<String, ImageColors>,
    ready_bytes: usize,
    last_sweep: Option<Instant>,
    // when a frame last drew, and how long frames have been drawing in all: picture ages count drawn time only
    drawn_at: Option<Instant>,
    drawn: Duration,
    reduce_motion: bool,
    // added to the real clock; tests move it instead of sleeping
    skew: Duration,
}

impl ImageCache {
    #[allow(dead_code)] // the window loop (05.8) builds it
    pub(crate) fn new(fetcher: Arc<dyn Fetcher>, spawn: Spawner, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (tx, rx) = channel();
        Self {
            fetcher,
            spawn,
            wake,
            tx,
            rx,
            slots: HashMap::new(),
            colors: HashMap::new(),
            ready_bytes: 0,
            last_sweep: None,
            drawn_at: None,
            drawn: Duration::ZERO,
            reduce_motion: false,
            skew: Duration::ZERO,
        }
    }

    fn now(&self) -> Instant {
        Instant::now() + self.skew
    }

    // under reduced motion pictures appear at once
    pub fn set_reduce_motion(&mut self, on: bool) {
        self.reduce_motion = on;
    }

    // the picture at least w by h logical pixels (cover-sized, aspect kept), or None while it is on its way
    pub fn get(&mut self, source: &str, w: f32, h: f32, scale: f32) -> Option<Img> {
        if source.is_empty() {
            return None;
        }
        let (pw, ph) = target(w, h, scale);
        let key = Key {
            src: source.to_string(),
            pw,
            ph,
            kind: Kind::Cover,
        };
        let fetcher = self.fetcher.clone();
        let src = source.to_string();
        self.lookup(key, move || load(&*fetcher, &src, pw, ph, false))
            .or_else(|| self.nearest_cover(source, pw))
    }

    // while a new size decodes (zooming, resizing), the closest size already on the gpu stands in
    fn nearest_cover(&mut self, source: &str, pw: u32) -> Option<Img> {
        let drawn = self.drawn;
        let (_, slot) = self
            .slots
            .iter_mut()
            .filter(|(k, s)| k.kind == Kind::Cover && k.src == source && matches!(s, Slot::Ready { .. }))
            .min_by_key(|(k, _)| k.pw.abs_diff(pw))?;
        let Slot::Ready { id, w, h, used, .. } = slot else {
            return None;
        };
        *used = drawn;
        Some(Img {
            id: *id,
            w: *w,
            h: *h,
            shown: 1.0,
        })
    }

    // a 48 px copy, blurred once, for glows
    pub fn soft(&mut self, source: &str) -> Option<Img> {
        if source.is_empty() {
            return None;
        }
        let key = Key {
            src: source.to_string(),
            pw: SOFT_PX,
            ph: SOFT_PX,
            kind: Kind::Soft,
        };
        let fetcher = self.fetcher.clone();
        let src = source.to_string();
        self.lookup(key, move || load(&*fetcher, &src, SOFT_PX, SOFT_PX, true))
    }

    // a full-colour svg (the logo) drawn at w by h logical pixels
    pub fn svg(&mut self, key: &str, svg: &'static str, w: f32, h: f32, scale: f32) -> Option<Img> {
        let (pw, ph) = ((w * scale).round().max(1.0) as u32, (h * scale).round().max(1.0) as u32);
        let (pw, ph) = (pw.min(MAX_IMAGE_DIM), ph.min(MAX_IMAGE_DIM));
        let key = Key {
            src: key.to_string(),
            pw,
            ph,
            kind: Kind::Svg,
        };
        self.lookup(key, move || rasterize_svg(svg, pw, ph))
    }

    // a picture the app made itself; the first one under a key wins, use another key to change it.
    // None until the next drain has uploaded it (the cache cannot reach the gpu from here)
    pub fn put_rgba(&mut self, key: &str, width: u32, height: u32, rgba: Vec<u8>) -> Option<Img> {
        if width == 0 || height == 0 || rgba.len() != width as usize * height as usize * 4 {
            return None;
        }
        self.put_with(key, width, height, move || rgba)
    }

    /// `put_rgba` for pixels that cost something to make: `make` runs once, off the UI thread, and gives
    /// `width * height * 4` bytes.
    pub fn put_with(
        &mut self,
        key: &str,
        width: u32,
        height: u32,
        make: impl FnOnce() -> Vec<u8> + Send + 'static,
    ) -> Option<Img> {
        let key = Key {
            src: key.to_string(),
            pw: 0,
            ph: 0,
            kind: Kind::Raw,
        };
        self.lookup(key, move || {
            let mut premul = make();
            premultiply(&mut premul);
            Some(Decoded {
                w: width,
                h: height,
                premul,
                colors: None,
            })
        })
    }

    pub fn colors(&self, source: &str) -> Option<ImageColors> {
        self.colors.get(source).copied()
    }

    pub fn status(&self, source: &str) -> ImageStatus {
        let mut found = ImageStatus::Missing;
        for slot in self.slots.iter().filter(|(k, _)| k.src == source).map(|(_, s)| s) {
            match slot {
                Slot::Ready { .. } => return ImageStatus::Ready,
                Slot::Loading { .. } => found = ImageStatus::Loading,
                Slot::Failed { .. } if found == ImageStatus::Missing => found = ImageStatus::Failed,
                Slot::Failed { .. } => {}
            }
        }
        found
    }

    // true while a picture is still fading in, so the window keeps asking for frames
    #[allow(dead_code)] // the window loop (05.8) asks
    pub(crate) fn animating(&self) -> bool {
        let now = self.now();
        !self.reduce_motion
            && self
                .slots
                .values()
                .any(|s| matches!(s, Slot::Ready { at, .. } if now.saturating_duration_since(*at) < FADE_IN))
    }

    fn lookup(&mut self, key: Key, work: impl FnOnce() -> Option<Decoded> + Send + 'static) -> Option<Img> {
        let now = self.now();
        let reduce = self.reduce_motion;
        match self.slots.get_mut(&key) {
            Some(Slot::Ready { id, w, h, used, at, .. }) => {
                *used = self.drawn;
                let shown = if reduce {
                    1.0
                } else {
                    (now.saturating_duration_since(*at).as_secs_f32() / FADE_IN.as_secs_f32()).min(1.0)
                };
                return Some(Img {
                    id: *id,
                    w: *w,
                    h: *h,
                    shown,
                });
            }
            Some(Slot::Loading { at }) if now.saturating_duration_since(*at) < LOADING_TTL => return None,
            Some(Slot::Failed { at }) if now.saturating_duration_since(*at) < FAILED_TTL => return None,
            _ => {}
        }
        self.slots.insert(key.clone(), Slot::Loading { at: now });
        let (tx, wake, spawn) = (self.tx.clone(), self.wake.clone(), self.spawn.clone());
        spawn(Box::new(move || {
            let out = work();
            let _ = tx.send(Done { key, out });
            wake();
        }));
        None
    }

    // uploads what the workers have finished; true when something changed
    #[allow(dead_code)] // the window loop (05.8) calls it
    pub(crate) fn drain(&mut self, renderer: &mut Renderer, gpu: &Gpu) -> bool {
        self.drain_into(&mut OnGpu(renderer, gpu))
    }

    fn drain_into(&mut self, t: &mut dyn Textures) -> bool {
        let now = self.now();
        if let Some(prev) = self.drawn_at {
            self.drawn += now.saturating_duration_since(prev).min(MAX_FRAME_GAP);
        }
        self.drawn_at = Some(now);
        let mut changed = false;
        while let Ok(Done { key, out }) = self.rx.try_recv() {
            changed = true;
            let now = self.now();
            let slot = match out {
                Some(d) => {
                    if let Some(c) = d.colors {
                        if self.colors.len() >= MAX_COLOR_ENTRIES {
                            let live: Vec<&str> = self.slots.keys().map(|k| k.src.as_str()).collect();
                            self.colors.retain(|s, _| live.contains(&s.as_str()));
                        }
                        self.colors.entry(key.src.clone()).or_insert(c);
                    }
                    let bytes = d.premul.len();
                    self.ready_bytes += bytes;
                    // a size that replaces one already on screen swaps in at once instead of fading from nothing
                    let swap = key.kind == Kind::Cover
                        && self
                            .slots
                            .iter()
                            .any(|(k, s)| k.kind == Kind::Cover && k.src == key.src && matches!(s, Slot::Ready { .. }));
                    let at = if swap {
                        now.checked_sub(FADE_IN).unwrap_or(now)
                    } else {
                        now
                    };
                    Slot::Ready {
                        id: t.upload(d.w, d.h, &d.premul),
                        w: d.w,
                        h: d.h,
                        bytes,
                        used: self.drawn,
                        at,
                    }
                }
                None => Slot::Failed { at: now },
            };
            if let Some(Slot::Ready { id, bytes, .. }) = self.slots.insert(key, slot) {
                self.ready_bytes = self.ready_bytes.saturating_sub(bytes);
                t.remove(id);
            }
        }
        changed
    }

    #[allow(dead_code)] // the window loop (05.8) calls it
    pub(crate) fn end_frame(&mut self, renderer: &mut Renderer, gpu: &Gpu) -> bool {
        self.sweep(renderer, gpu)
    }

    // frees old pictures on a timer as well as after frames, so idle windows give back vram
    #[allow(dead_code)] // the window loop (05.8) calls it
    pub(crate) fn sweep(&mut self, renderer: &mut Renderer, gpu: &Gpu) -> bool {
        self.sweep_in(&mut OnGpu(renderer, gpu))
    }

    fn sweep_in(&mut self, t: &mut dyn Textures) -> bool {
        let now = self.now();
        if self
            .last_sweep
            .is_some_and(|at| now.saturating_duration_since(at) < SWEEP_EVERY)
        {
            return false;
        }
        self.last_sweep = Some(now);
        let before = self.ready_bytes;
        let seen = self.drawn;
        let ready = &mut self.ready_bytes;
        self.slots.retain(|_, slot| match slot {
            Slot::Ready { id, bytes, used, .. } if seen.saturating_sub(*used) >= IDLE_AGE => {
                *ready = ready.saturating_sub(*bytes);
                t.remove(*id);
                false
            }
            Slot::Loading { at } if now.saturating_duration_since(*at) >= LOADING_TTL => false,
            Slot::Failed { at } if now.saturating_duration_since(*at) >= FAILED_TTL => false,
            _ => true,
        });
        // over budget: the oldest pictures that were not just drawn go first
        if self.ready_bytes > MAX_IMAGE_BYTES {
            let mut stale: Vec<(Duration, Key)> = self
                .slots
                .iter()
                .filter_map(|(k, s)| match s {
                    Slot::Ready { used, .. } if seen.saturating_sub(*used) >= SWEEP_EVERY => Some((*used, k.clone())),
                    _ => None,
                })
                .collect();
            stale.sort_by_key(|(used, _)| *used);
            for (_, key) in stale {
                if self.ready_bytes <= MAX_IMAGE_BYTES {
                    break;
                }
                if let Some(Slot::Ready { id, bytes, .. }) = self.slots.remove(&key) {
                    self.ready_bytes = self.ready_bytes.saturating_sub(bytes);
                    t.remove(id);
                }
            }
        }
        self.ready_bytes != before
    }

    // while unfocused: drops pictures not drawn for keep_recent, keeping what is on screen
    #[allow(dead_code)] // the window loop (05.8) calls it
    pub(crate) fn trim_offscreen(&mut self, renderer: &mut Renderer, gpu: &Gpu, keep_recent: Duration) -> bool {
        let t: &mut dyn Textures = &mut OnGpu(renderer, gpu);
        let now = self.drawn;
        let before = self.ready_bytes;
        let ready = &mut self.ready_bytes;
        self.slots.retain(|_, slot| match slot {
            Slot::Ready { id, bytes, used, .. } if now.saturating_sub(*used) >= keep_recent => {
                *ready = ready.saturating_sub(*bytes);
                t.remove(*id);
                false
            }
            Slot::Failed { .. } => false,
            _ => true,
        });
        self.ready_bytes != before
    }

    // while hidden: every texture goes, so gpu memory falls to near zero
    #[allow(dead_code)] // the window loop (05.8) calls it
    pub(crate) fn trim_background(&mut self, renderer: &mut Renderer, gpu: &Gpu) {
        self.trim_all(&mut OnGpu(renderer, gpu));
    }

    fn trim_all(&mut self, t: &mut dyn Textures) {
        for (_, slot) in self.slots.drain() {
            if let Slot::Ready { id, .. } = slot {
                t.remove(id);
            }
        }
        self.slots.shrink_to_fit();
        self.ready_bytes = 0;
        self.last_sweep = None;
    }

    #[cfg(test)]
    fn advance(&mut self, d: Duration) {
        self.skew += d;
    }
}

// the size to ask the worker for: w by h logical pixels at scale, rounded up to a 32 px step,
// the larger side held to 2048 with the aspect kept
fn target(w: f32, h: f32, scale: f32) -> (u32, u32) {
    let px = |v: f32| ((v * scale / PIXEL_STEP).ceil() * PIXEL_STEP) as u32;
    let (mut pw, mut ph) = (px(w).max(1), px(h).max(1));
    let big = pw.max(ph);
    if big > MAX_IMAGE_DIM {
        pw = ((pw as u64 * MAX_IMAGE_DIM as u64) / big as u64).max(1) as u32;
        ph = ((ph as u64 * MAX_IMAGE_DIM as u64) / big as u64).max(1) as u32;
    }
    (pw, ph)
}

fn premultiply(rgba: &mut [u8]) {
    for p in rgba.as_chunks_mut::<4>().0 {
        let a = p[3] as u32;
        for c in &mut p[..3] {
            *c = ((*c as u32 * a + 127) / 255) as u8;
        }
    }
}

// fetch, decode, cut off letterbox bars, shrink until the smaller side just covers pw by ph (never enlarging),
// work out the colours, premultiply; all on the worker
fn load(fetcher: &dyn Fetcher, src: &str, pw: u32, ph: u32, soft: bool) -> Option<Decoded> {
    let bytes = fetcher.fetch(src).ok()?;
    let mut img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let (x, y, w, h) = trim_bars(img.width(), img.height(), img.as_raw());
    if (w, h) != (img.width(), img.height()) {
        img = image::imageops::crop_imm(&img, x, y, w, h).to_image();
    }
    let k = (pw as f32 / w as f32).max(ph as f32 / h as f32);
    if k < 1.0 {
        let (nw, nh) = (
            ((w as f32 * k).round() as u32).max(1),
            ((h as f32 * k).round() as u32).max(1),
        );
        img = image::imageops::resize(&img, nw, nh, image::imageops::FilterType::Lanczos3);
    }
    if soft {
        img = image::imageops::blur(&img, SOFT_BLUR);
    }
    let grid = color::sample_grid(img.width(), img.height(), img.as_raw());
    let colors = (!soft && !grid.is_empty()).then(|| ImageColors {
        dominant: color::dominant_color(&grid),
        average: color::average_tint(&grid),
    });
    let (w, h) = img.dimensions();
    let mut premul = img.into_raw();
    premultiply(&mut premul);
    Some(Decoded { w, h, premul, colors })
}

fn rasterize_svg(svg: &str, w: u32, h: u32) -> Option<Decoded> {
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).ok()?;
    let mut pixmap = tiny_skia::Pixmap::new(w, h)?;
    let size = tree.size();
    let fit = (w as f32 / size.width()).min(h as f32 / size.height());
    let (dx, dy) = (
        (w as f32 - size.width() * fit) * 0.5,
        (h as f32 - size.height() * fit) * 0.5,
    );
    resvg::render(
        &tree,
        tiny_skia::Transform::from_row(fit, 0.0, 0.0, fit, dx, dy),
        &mut pixmap.as_mut(),
    );
    // tiny-skia pixels are premultiplied already
    Some(Decoded {
        w,
        h,
        premul: pixmap.take(),
        colors: None,
    })
}

// the part of the picture left once black letterbox rows and columns are cut off every side: x, y, w, h.
// a line is a bar when 3 in 4 of every 4th pixel's brightest channel is under 28 (a channel logo may sit in the bar); a result under 30% of either side keeps the whole picture
pub fn trim_bars(width: u32, height: u32, rgba: &[u8]) -> (u32, u32, u32, u32) {
    let whole = (0, 0, width, height);
    if width == 0 || height == 0 || rgba.len() < width as usize * height as usize * 4 {
        return whole;
    }
    let dark = |x: u32, y: u32| {
        let i = (y as usize * width as usize + x as usize) * 4;
        rgba[i].max(rgba[i + 1]).max(rgba[i + 2]) < 28
    };
    fn mostly(it: impl Iterator<Item = bool>) -> bool {
        let (d, n) = it.fold((0, 0), |(d, n), b| (d + b as u32, n + 1));
        d * 4 >= n * 3
    }
    let row_bar = |y: u32| mostly((0..width).step_by(4).map(|x| dark(x, y)));
    let Some(top) = (0..height).find(|&y| !row_bar(y)) else {
        return whole;
    };
    let bottom = (top..height).rev().find(|&y| !row_bar(y)).unwrap_or(top) + 1;
    let col_bar = |x: u32| mostly((top..bottom).step_by(4).map(|y| dark(x, y)));
    let Some(left) = (0..width).find(|&x| !col_bar(x)) else {
        return whole;
    };
    let right = (left..width).rev().find(|&x| !col_bar(x)).unwrap_or(left) + 1;
    let (w, h) = (right - left, bottom - top);
    if (w as f32) < width as f32 * 0.3 || (h as f32) < height as f32 * 0.3 {
        return whole;
    }
    (left, top, w, h)
}

// whether a picture source may be read: web addresses, and files only inside the given folders
// (`..` cannot climb out; percent-escapes are not decoded, the fetcher must not decode them either)
pub fn cover_allowed(source: &str, folders: &[PathBuf]) -> bool {
    let lower = source.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return true;
    }
    let path = Path::new(source.strip_prefix("file://").unwrap_or(source));
    if !path.is_absolute() {
        return false;
    }
    let path = normalise(path);
    folders.iter().any(|f| path.starts_with(normalise(f)))
}

fn normalise(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                }
            }
            c => out.push(c.as_os_str()),
        }
    }
    out
}

// the part of the picture to show (u0, v0, u1, v1) and the rectangle to draw it in
pub(crate) fn fit_uv(fit: Fit, img: (u32, u32), rect: Rect) -> ([f32; 4], Rect) {
    const ALL: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
    let (iw, ih) = (img.0.max(1) as f32, img.1.max(1) as f32);
    if rect.is_empty() {
        return (ALL, rect);
    }
    match fit {
        Fit::Fill => (ALL, rect),
        Fit::Cover => {
            let (ia, ra) = (iw / ih, rect.w / rect.h);
            if ia > ra {
                let f = ra / ia;
                ([(1.0 - f) / 2.0, 0.0, (1.0 + f) / 2.0, 1.0], rect)
            } else {
                let f = ia / ra;
                ([0.0, (1.0 - f) / 2.0, 1.0, (1.0 + f) / 2.0], rect)
            }
        }
        Fit::Contain => {
            let k = (rect.w / iw).min(rect.h / ih);
            let (w, h) = (iw * k, ih * k);
            (
                ALL,
                Rect::new(rect.x + (rect.w - w) / 2.0, rect.y + (rect.h - h) / 2.0, w, h),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::io::Cursor;
    use std::sync::Mutex;

    struct Fake(Mutex<HashMap<String, Result<Vec<u8>, String>>>);

    impl Fetcher for Fake {
        fn fetch(&self, source: &str) -> Result<Vec<u8>, String> {
            self.0
                .lock()
                .unwrap()
                .get(source)
                .cloned()
                .unwrap_or_else(|| Err("nothing there".into()))
        }
    }

    #[derive(Default)]
    struct Pool {
        next: u32,
        live: HashSet<u32>,
    }

    impl Textures for Pool {
        fn upload(&mut self, _: u32, _: u32, _: &[u8]) -> ImageId {
            self.next += 1;
            self.live.insert(self.next);
            ImageId(self.next)
        }
        fn remove(&mut self, id: ImageId) {
            self.live.remove(&id.0);
        }
    }

    fn png(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let img = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba(f(x, y)));
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    fn cache(files: Vec<(&str, Result<Vec<u8>, String>)>) -> ImageCache {
        let map = files.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        ImageCache::new(Arc::new(Fake(Mutex::new(map))), Arc::new(|job| job()), Arc::new(|| {}))
    }

    #[test]
    fn new_size_shows_nearest_loaded_size_meanwhile() {
        let mut c = cache(vec![("a", Ok(png(256, 256, |_, _| [10, 200, 30, 255])))]);
        let mut pool = Pool::default();
        c.get("a", 64.0, 64.0, 1.0);
        c.drain_into(&mut pool);
        let small = c.get("a", 64.0, 64.0, 1.0).unwrap();
        let stand_in = c.get("a", 128.0, 128.0, 1.0).unwrap();
        assert_eq!((stand_in.id, stand_in.shown), (small.id, 1.0));
        c.drain_into(&mut pool);
        let big = c.get("a", 128.0, 128.0, 1.0).unwrap();
        assert_eq!((big.w, big.shown), (128, 1.0));
    }

    #[test]
    fn first_get_is_loading_then_ready() {
        let mut c = cache(vec![("a", Ok(png(64, 64, |_, _| [10, 200, 30, 255])))]);
        let mut pool = Pool::default();
        assert!(c.get("a", 64.0, 64.0, 1.0).is_none());
        assert_eq!(c.status("a"), ImageStatus::Loading);
        assert!(c.drain_into(&mut pool));
        assert_eq!(c.status("a"), ImageStatus::Ready);
        let img = c.get("a", 64.0, 64.0, 1.0).unwrap();
        assert_eq!((img.w, img.h), (64, 64));
        assert!(img.shown < 0.01);
        c.advance(Duration::from_millis(75));
        let half = c.get("a", 64.0, 64.0, 1.0).unwrap().shown;
        assert!((half - 0.5).abs() < 0.05, "{half}");
        c.set_reduce_motion(true);
        assert_eq!(c.get("a", 64.0, 64.0, 1.0).unwrap().shown, 1.0);
    }

    #[test]
    fn size_bucket_follows_scale() {
        assert_eq!(target(100.0, 100.0, 1.0), (128, 128));
        assert_eq!(target(100.0, 100.0, 1.5), (160, 160));
        assert_eq!(target(100.0, 100.0, 2.0), (224, 224));
    }

    #[test]
    fn size_caps_at_2048() {
        assert_eq!(target(3000.0, 3000.0, 2.0), (2048, 2048));
        let (w, h) = target(4000.0, 1000.0, 1.0);
        assert_eq!(w, 2048);
        assert!(h < 600);
    }

    #[test]
    fn big_pictures_are_shrunk_on_the_worker_and_small_ones_kept() {
        let mut c = cache(vec![("big", Ok(png(400, 200, |_, _| [9, 9, 9, 255])))]);
        let mut pool = Pool::default();
        c.get("big", 100.0, 100.0, 1.0);
        c.drain_into(&mut pool);
        // the smaller side just covers 128
        let img = c.get("big", 100.0, 100.0, 1.0).unwrap();
        assert_eq!((img.w, img.h), (256, 128));
        c.get("big", 1000.0, 1000.0, 1.0);
        c.drain_into(&mut pool);
        let img = c.get("big", 1000.0, 1000.0, 1.0).unwrap();
        assert_eq!((img.w, img.h), (400, 200));
    }

    #[test]
    fn failed_retries_after_60s() {
        let mut c = cache(vec![("a", Err("offline".into()))]);
        let mut pool = Pool::default();
        c.get("a", 64.0, 64.0, 1.0);
        c.drain_into(&mut pool);
        assert_eq!(c.status("a"), ImageStatus::Failed);
        c.advance(Duration::from_secs(59));
        assert!(c.get("a", 64.0, 64.0, 1.0).is_none());
        assert_eq!(c.status("a"), ImageStatus::Failed);
        c.advance(Duration::from_secs(2));
        assert!(c.get("a", 64.0, 64.0, 1.0).is_none());
        assert_eq!(c.status("a"), ImageStatus::Loading);
    }

    #[test]
    fn unused_image_freed_after_two_drawn_minutes_but_not_while_nothing_draws() {
        let mut c = cache(vec![("a", Ok(png(64, 64, |_, _| [1, 2, 3, 255])))]);
        let mut pool = Pool::default();
        c.get("a", 64.0, 64.0, 1.0);
        c.drain_into(&mut pool);
        assert_eq!(pool.live.len(), 1);
        // the window sits still (another app in front): no frames, so the cover stays
        c.advance(Duration::from_secs(600));
        c.sweep_in(&mut pool);
        assert_eq!(c.status("a"), ImageStatus::Ready);
        // the first frame after the still spell doesn't count it
        c.drain_into(&mut pool);
        c.advance(Duration::from_secs(3));
        c.sweep_in(&mut pool);
        assert_eq!(c.status("a"), ImageStatus::Ready);
        // frames keep drawing other things: gone once it hasn't been drawn for two minutes of them
        for _ in 0..125 {
            c.advance(Duration::from_secs(1));
            c.drain_into(&mut pool);
        }
        c.advance(Duration::from_secs(3));
        c.sweep_in(&mut pool);
        assert_eq!(c.status("a"), ImageStatus::Missing);
        assert!(pool.live.is_empty());
    }

    #[test]
    fn drawing_keeps_a_picture_alive_and_trim_background_frees_all() {
        let mut c = cache(vec![("a", Ok(png(64, 64, |_, _| [1, 2, 3, 255])))]);
        let mut pool = Pool::default();
        c.get("a", 64.0, 64.0, 1.0);
        c.drain_into(&mut pool);
        for _ in 0..4 {
            c.advance(Duration::from_secs(20));
            c.get("a", 64.0, 64.0, 1.0);
            c.sweep_in(&mut pool);
        }
        assert_eq!(c.status("a"), ImageStatus::Ready);
        c.trim_all(&mut pool);
        assert!(pool.live.is_empty());
        assert_eq!(c.status("a"), ImageStatus::Missing);
    }

    #[test]
    fn colors_ready_with_image() {
        let mut c = cache(vec![("red", Ok(png(64, 64, |_, _| [255, 0, 0, 255])))]);
        assert!(c.colors("red").is_none());
        c.get("red", 64.0, 64.0, 1.0);
        c.drain_into(&mut Pool::default());
        let colors = c.colors("red").unwrap();
        assert_eq!(colors.dominant, Some(Color::rgba8(255, 0, 0, 1.0)));
    }

    #[test]
    fn app_made_pictures_and_svgs_come_through() {
        let mut c = cache(vec![]);
        let mut pool = Pool::default();
        assert!(c.put_rgba("p", 2, 2, vec![255; 16]).is_none());
        assert!(c.put_rgba("bad", 2, 2, vec![0; 3]).is_none());
        let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'><rect width='10' height='10' fill='red'/></svg>";
        assert!(c.svg("logo", svg, 20.0, 20.0, 2.0).is_none());
        c.drain_into(&mut pool);
        assert_eq!(c.put_rgba("p", 2, 2, vec![0; 16]).unwrap().w, 2);
        assert!(c.put_with("p", 2, 2, || unreachable!()).is_some());
        assert_eq!(c.svg("logo", svg, 20.0, 20.0, 2.0).unwrap().w, 40);
    }

    fn bars(w: u32, h: u32, is_bar: impl Fn(u32, u32) -> bool) -> (u32, u32, u32, u32) {
        let rgba = png_raw(w, h, |x, y| {
            if is_bar(x, y) {
                [0, 0, 0, 255]
            } else {
                [200, 120, 60, 255]
            }
        });
        trim_bars(w, h, &rgba)
    }

    fn png_raw(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        image::RgbaImage::from_fn(w, h, |x, y| image::Rgba(f(x, y))).into_raw()
    }

    #[test]
    fn trim_bars_cuts_letterbox() {
        assert_eq!(bars(100, 100, |_, y| !(10..90).contains(&y)), (0, 10, 100, 80));
        assert_eq!(bars(100, 100, |x, _| !(20..70).contains(&x)), (20, 0, 50, 100));
        // a logo across the left 20% of the bottom bar
        assert_eq!(
            bars(100, 100, |x, y| y < 80 && !(10..80).contains(&y) || y >= 80 && x >= 20),
            (0, 10, 100, 70)
        );
    }

    #[test]
    fn trim_bars_keeps_dark_picture() {
        assert_eq!(bars(100, 100, |_, _| true), (0, 0, 100, 100));
        // a thin lit strip is under 30% of the height, so it is not worth cutting to
        assert_eq!(bars(100, 100, |_, y| !(40..50).contains(&y)), (0, 0, 100, 100));
    }

    #[test]
    fn cover_allowed_rules() {
        // "/data" is not a full path on Windows, which needs a drive
        let r = if cfg!(windows) { "C:" } else { "" };
        let folders = [PathBuf::from(format!("{r}/data/spotifry"))];
        assert!(cover_allowed("https://i.ytimg.com/x.jpg", &folders));
        assert!(cover_allowed("http://x/y.png", &[]));
        assert!(cover_allowed(&format!("{r}/data/spotifry/c.jpg"), &folders));
        assert!(cover_allowed(&format!("file://{r}/data/spotifry/c.jpg"), &folders));
        assert!(!cover_allowed(&format!("{r}/data/spotifry2/c.jpg"), &folders));
        assert!(!cover_allowed(&format!("{r}/data/spotifry/../../etc/passwd"), &folders));
        assert!(!cover_allowed(&format!("{r}/etc/passwd"), &folders));
        let music = [PathBuf::from(format!("{r}/music"))];
        assert!(!cover_allowed(&format!("file://{r}/music/../etc/x"), &music));
        assert!(!cover_allowed("ftp://x", &folders));
        assert!(!cover_allowed("c.jpg", &folders));
    }

    #[test]
    fn fit_cover_crops_centre() {
        let r = Rect::new(0.0, 0.0, 100.0, 100.0);
        assert_eq!(fit_uv(Fit::Cover, (200, 100), r), ([0.25, 0.0, 0.75, 1.0], r));
        assert_eq!(fit_uv(Fit::Cover, (100, 200), r), ([0.0, 0.25, 1.0, 0.75], r));
        assert_eq!(fit_uv(Fit::Fill, (200, 100), r), ([0.0, 0.0, 1.0, 1.0], r));
        let (uv, at) = fit_uv(Fit::Contain, (200, 100), Rect::new(10.0, 10.0, 100.0, 100.0));
        assert_eq!(uv, [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(at, Rect::new(10.0, 35.0, 100.0, 50.0));
    }

    #[test]
    fn images_snapshot() {
        let Some(mut h) = crate::testing::headless() else {
            eprintln!("skipped: no GPU adapter");
            return;
        };
        let th = crate::Theme::default();
        // 400 by 200: a ramp across, a ring in the middle and a white corner mark so crops show
        let pic = png(400, 200, |x, y| {
            let (dx, dy) = (x as f32 - 200.0, y as f32 - 100.0);
            let d = (dx * dx + dy * dy).sqrt();
            if (60.0..75.0).contains(&d) || (x < 30 && y < 30) {
                return [255, 255, 255, 255];
            }
            [
                (x * 255 / 399) as u8,
                (y * 200 / 199) as u8,
                255 - (x * 200 / 399) as u8,
                255,
            ]
        });
        let mut c = cache(vec![("pic", Ok(pic))]);
        for (w, hh) in [(120.0, 120.0), (240.0, 130.0)] {
            c.get("pic", w, hh, 1.0);
        }
        h.drain_images(&mut c);
        let img = h.draw(500, 310, 1.0, |s, _| {
            s.background = th.bg;
            let small = c.get("pic", 120.0, 120.0, 1.0).unwrap();
            let wide = c.get("pic", 240.0, 130.0, 1.0).unwrap();
            let sq = Rect::new(10.0, 10.0, 120.0, 120.0);
            let (uv, at) = fit_uv(Fit::Cover, (small.w, small.h), sq);
            s.image(small.id, at, uv, [6.0; 4], 1.0);
            let ring = Rect::new(140.0, 10.0, 120.0, 120.0);
            let (uv, at) = fit_uv(Fit::Cover, (small.w, small.h), ring);
            s.image(small.id, at, uv, [60.0; 4], 1.0);
            let boxed = Rect::new(270.0, 10.0, 120.0, 120.0);
            s.fill(boxed, 6.0, th.ink(0.06));
            let (uv, at) = fit_uv(Fit::Contain, (small.w, small.h), boxed);
            s.image(small.id, at, uv, [6.0; 4], 1.0);
            let bleed = Rect::new(10.0, 150.0, 240.0, 130.0);
            let (uv, at) = fit_uv(Fit::Cover, (wide.w, wide.h), bleed);
            // clear at the left edge and the bottom edge, whole 45% in and 52% up
            s.image_ramped(
                wide.id,
                at,
                uv,
                1.0,
                [
                    Some(((at.x, 0.0), (at.x + at.w * 0.45, 0.0))),
                    Some(((0.0, at.bottom()), (0.0, at.y + at.h * 0.52))),
                ],
            );
        });
        crate::testing::assert_snapshot("images", &img);
    }
}
