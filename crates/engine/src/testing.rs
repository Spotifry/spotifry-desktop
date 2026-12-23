// drawing without a window for tests: a headless gpu, and snapshot images compared with a little tolerance

use crate::gfx::renderer::Renderer;
use crate::gfx::{Gpu, GpuPrefs, Rect, Scene};
use crate::images::{Fetcher, ImageCache};
use crate::text::TextSystem;
use crate::ui::input::{Button, ButtonEvent, Wheel};
use crate::ui::{El, FrameEnd, Mods, Ui};
use image::RgbaImage;
use std::path::PathBuf;
use std::sync::Arc;

// how far apart two pictures may be and still count as the same
const MAX_MEAN: f32 = 1.0;
const MAX_OVER: f32 = 0.002;
const OVER_LEVEL: u8 = 16;

// a frame of the fake clock while settling
const SETTLE_STEP: u32 = 16;

pub struct Headless {
    pub ui: Ui,
    gpu: Gpu,
    renderer: Renderer,
    scene: Scene,
    last: FrameEnd,
}

// the software adapter where there is one, so pictures come out the same on every machine; None without any adapter
pub fn headless() -> Option<Headless> {
    headless_with(true)
}

// the same on the machine's own adapter when `software` is off, which the speed checks use
pub fn headless_with(software: bool) -> Option<Headless> {
    let gpu = Gpu::open_headless(&GpuPrefs {
        software,
        ..GpuPrefs::default()
    })
    .ok()?;
    let renderer = Renderer::new(&gpu);
    Some(Headless {
        ui: ui_only(),
        gpu,
        renderer,
        scene: Scene::new(),
        last: FrameEnd::default(),
    })
}

impl Headless {
    // one frame of the element tree, w x h logical pixels at scale; the picture is w*scale x h*scale
    pub fn frame<'a>(&mut self, w: u32, h: u32, scale: f32, build: impl FnOnce(&mut Ui) -> El<'a>) -> RgbaImage {
        self.paint(w, h, scale, build);
        let img = self.render_scene();
        self.ui.images.end_frame(&mut self.renderer, &self.gpu);
        img
    }

    // the same frame drawn and waited on but not read back, as a window pays for it; the speed checks time this
    pub fn frame_unread<'a>(&mut self, w: u32, h: u32, scale: f32, build: impl FnOnce(&mut Ui) -> El<'a>) {
        self.paint(w, h, scale, build);
        self.renderer
            .render(&self.gpu, &mut self.scene, &mut self.ui.text, None);
        let _ = self.gpu.device.poll(wgpu::PollType::wait_indefinitely());
        self.ui.images.end_frame(&mut self.renderer, &self.gpu);
    }

    // which graphics card the frames are drawn on, so a speed number says what it measured
    pub fn adapter(&self) -> wgpu::AdapterInfo {
        self.gpu.adapter.get_info()
    }

    fn paint<'a>(&mut self, w: u32, h: u32, scale: f32, build: impl FnOnce(&mut Ui) -> El<'a>) {
        self.ui.images.drain(&mut self.renderer, &self.gpu);
        self.scene.begin(w as f32, h as f32, scale);
        self.scene.background = self.ui.theme().bg;
        self.ui.begin(self.ui.fake_clock, (w as f32, h as f32));
        let root = build(&mut self.ui);
        self.ui
            .paint(root, &mut self.scene, Rect::new(0.0, 0.0, w as f32, h as f32));
        self.last = self.ui.end();
    }

    // frames 16 ms apart on the fake clock until nothing moves, at most 120
    pub fn settle<'a>(&mut self, w: u32, h: u32, scale: f32, mut build: impl FnMut(&mut Ui) -> El<'a>) -> RgbaImage {
        let mut img = self.frame(w, h, scale, &mut build);
        for _ in 1..120 {
            if !self.last.moving {
                break;
            }
            self.advance(SETTLE_STEP);
            img = self.frame(w, h, scale, &mut build);
        }
        img
    }

    pub fn pointer(&mut self, x: f32, y: f32) {
        pointer(&mut self.ui, x, y);
    }

    pub fn press(&mut self) {
        press(&mut self.ui, Mods::default());
    }

    pub fn release(&mut self) {
        release(&mut self.ui);
    }

    pub fn right_click(&mut self) {
        right_click(&mut self.ui);
    }

    pub fn advance(&mut self, ms: u32) {
        advance(&mut self.ui, ms);
    }

    // mouse wheel notches, as winit's LineDelta (y = -1 is one notch down)
    pub fn wheel(&mut self, dx: f32, dy: f32) {
        wheel(&mut self.ui, dx, dy);
    }

    pub fn key(&mut self, key: crate::ui::Key, mods: Mods) {
        key_press(&mut self.ui, key, mods);
    }

    pub fn type_text(&mut self, s: &str) {
        type_text(&mut self.ui, s);
    }

    // one frame drawn by build straight into the scene, on black
    pub fn draw(&mut self, w: u32, h: u32, scale: f32, build: impl FnOnce(&mut Scene, &mut TextSystem)) -> RgbaImage {
        self.scene.begin(w as f32, h as f32, scale);
        self.scene.background = crate::Color::BLACK;
        build(&mut self.scene, &mut self.ui.text);
        self.render_scene()
    }

    // a picture w x h drawn off screen at scale, through the same path as WindowCtl::render_to_image
    pub fn render_to_image(
        &mut self,
        w: u32,
        h: u32,
        scale: f32,
        build: impl FnOnce(&mut Scene, &mut TextSystem),
    ) -> Option<RgbaImage> {
        let mut scene = crate::window::offscreen_scene(&self.gpu, w, h, scale)?;
        build(&mut scene, &mut self.ui.text);
        crate::window::read_back(&self.gpu, &mut self.renderer, &mut scene, &mut self.ui.text)
    }

    #[allow(dead_code)] // the image snapshot test uses it
    pub(crate) fn drain_images(&mut self, cache: &mut crate::images::ImageCache) -> bool {
        cache.drain(&mut self.renderer, &self.gpu)
    }

    pub(crate) fn render_scene(&mut self) -> RgbaImage {
        self.renderer
            .render(&self.gpu, &mut self.scene, &mut self.ui.text, None);
        let (w, h, pixels) = self
            .renderer
            .read_pixels(&self.gpu)
            .expect("the gpu gave no pixels back");
        RgbaImage::from_raw(w, h, pixels).expect("read_pixels returns w * h * 4 bytes")
    }
}

// pictures from files on disk, fetched on the calling thread
struct Files;

impl Fetcher for Files {
    fn fetch(&self, source: &str) -> Result<Vec<u8>, String> {
        std::fs::read(source.strip_prefix("file://").unwrap_or(source)).map_err(|e| e.to_string())
    }
}

// a WindowCtl with no window, on the software adapter; None without any adapter, so callers skip
pub fn fake_window() -> Option<crate::WindowCtl> {
    let gpu = Gpu::open_headless(&GpuPrefs {
        software: true,
        ..GpuPrefs::default()
    })
    .ok()?;
    Some(crate::WindowCtl::without_window(gpu))
}

// a Ui with the embedded fonts and an image cache that loads files inline, no gpu
pub fn ui_only() -> Ui {
    let noop: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
    let images = ImageCache::new(Arc::new(Files), Arc::new(|job| job()), noop.clone());
    Ui::new(TextSystem::new_fast(noop), images, cfg!(target_os = "macos"))
}

// wait for the system's fonts, which only a real window takes in by itself
pub fn system_fonts(ui: &mut Ui) {
    while !ui.text.poll_fonts() {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

// collect the screen reader's tree from the next frame on, for `clickables` and `words`
pub fn tree_on(ui: &mut Ui) {
    ui.a11y_on(1.0);
}

// the boxes of the last frame that take clicks, with their label or the words inside; empty without `tree_on`
pub fn clickables(ui: &Ui) -> Vec<(crate::ui::Id, String)> {
    ui.a11y.as_ref().map(|c| c.clickables()).unwrap_or_default()
}

// every label, value and text of the last frame, in tree order; empty without `tree_on`
pub fn words(ui: &Ui) -> Vec<String> {
    ui.a11y.as_ref().map(|c| c.words()).unwrap_or_default()
}

// the toast the app put up, while it shows
pub fn toast_text(ui: &Ui) -> Option<&str> {
    ui.toast_text()
}

// one cpu frame w x h: input, build, layout and hits, no render; gives back what the frame needs next
pub fn layout<'a>(ui: &mut Ui, w: f32, h: f32, build: impl FnOnce(&mut Ui) -> El<'a>) -> FrameEnd {
    let mut scene = Scene::new();
    scene.begin(w, h, 1.0);
    ui.begin(ui.fake_clock, (w, h));
    let root = build(ui);
    ui.paint(root, &mut scene, Rect::new(0.0, 0.0, w, h));
    ui.end()
}

// input for the next frame, as the window would gather it
pub fn pointer(ui: &mut Ui, x: f32, y: f32) {
    ui.input.pointer = Some((x, y));
}

fn button(ui: &mut Ui, button: Button, down: bool, mods: Mods) {
    let at = ui.input.pointer.unwrap_or((0.0, 0.0));
    ui.input.buttons.push(ButtonEvent { button, down, at, mods });
}

// the left button down, with these modifiers held
pub fn press(ui: &mut Ui, mods: Mods) {
    button(ui, Button::Left, true, mods);
}

pub fn release(ui: &mut Ui) {
    button(ui, Button::Left, false, Mods::default());
}

// the mouse's back button, pressed
pub fn back_click(ui: &mut Ui) {
    button(ui, Button::Back, true, Mods::default());
    button(ui, Button::Back, false, Mods::default());
}

pub fn right_click(ui: &mut Ui) {
    button(ui, Button::Right, true, Mods::default());
    button(ui, Button::Right, false, Mods::default());
}

fn push_wheel(ui: &mut Ui, delta: winit::event::MouseScrollDelta, shift: bool, phase: winit::event::TouchPhase) {
    let (dx, dy, direct) = crate::window::map_scroll_delta(delta, 1.0, false);
    let (dx, dy) = crate::window::sideways(dx, dy, shift);
    ui.input.wheel.push(Wheel {
        dx,
        dy,
        direct,
        phase,
        shift,
    });
}

// mouse wheel notches, as winit's LineDelta (y = -1 is one notch down)
pub fn wheel(ui: &mut Ui, x: f32, y: f32) {
    let delta = winit::event::MouseScrollDelta::LineDelta(x, y);
    push_wheel(ui, delta, false, winit::event::TouchPhase::Moved);
}

// the same with shift held, which turns a vertical wheel sideways
pub fn wheel_shift(ui: &mut Ui, x: f32, y: f32) {
    let delta = winit::event::MouseScrollDelta::LineDelta(x, y);
    push_wheel(ui, delta, true, winit::event::TouchPhase::Moved);
}

// touchpad fingers moving the content by dx, dy logical px (positive scrolls down and right)
pub fn touchpad(ui: &mut Ui, dx: f32, dy: f32) {
    let delta = winit::event::MouseScrollDelta::PixelDelta((-dx as f64, -dy as f64).into());
    push_wheel(ui, delta, false, winit::event::TouchPhase::Moved);
}

// the fingers leave the touchpad
pub fn touchpad_end(ui: &mut Ui) {
    let delta = winit::event::MouseScrollDelta::PixelDelta((0.0, 0.0).into());
    push_wheel(ui, delta, false, winit::event::TouchPhase::Ended);
}

// characters typed, for the next frame
pub fn type_text(ui: &mut Ui, s: &str) {
    ui.input.text.push_str(s);
}

// a key press with these modifiers held, for the next frame
pub fn key(ui: &mut Ui, key: crate::ui::Key, mods: Mods) {
    key_press(ui, key, mods);
}

fn key_press(ui: &mut Ui, key: crate::ui::Key, mods: Mods) {
    ui.input.keys.push(crate::ui::input::KeyPress {
        key,
        mods,
        repeat: false,
        used: false,
    });
}

// moves the fake clock the next frames read
pub fn advance(ui: &mut Ui, ms: u32) {
    ui.fake_clock += ms as f32 / 1000.0;
}

// acts as the mac build does (ctrl-click is a right click)
pub fn set_mac(ui: &mut Ui, on: bool) {
    ui.mac = on;
}

#[derive(Clone, Copy, Debug)]
pub struct Diff {
    // mean absolute channel difference, 0 to 255
    pub mean: f32,
    // share of pixels where some channel is more than OVER_LEVEL apart
    pub over: f32,
}

fn passes(d: &Diff) -> bool {
    d.mean <= MAX_MEAN && d.over <= MAX_OVER
}

// None if the sizes differ
pub fn compare(a: &RgbaImage, b: &RgbaImage) -> Option<Diff> {
    if a.dimensions() != b.dimensions() {
        return None;
    }
    let (mut sum, mut over) = (0u64, 0u64);
    for (p, q) in a.pixels().zip(b.pixels()) {
        let mut worst = 0;
        for (x, y) in p.0.iter().zip(q.0) {
            let d = x.abs_diff(y);
            sum += d as u64;
            worst = worst.max(d);
        }
        over += (worst > OVER_LEVEL) as u64;
    }
    let pixels = (a.width() as u64 * a.height() as u64).max(1);
    Some(Diff {
        mean: sum as f32 / (pixels * 4) as f32,
        over: over as f32 / pixels as f32,
    })
}

fn engine_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

// checks img against tests/snapshots/<name>.png; UPDATE_SNAPSHOTS=1 writes it instead.
// references are made with the linux software adapter, so other systems only check something was drawn
pub fn assert_snapshot(name: &str, img: &RgbaImage) {
    if !cfg!(target_os = "linux") {
        let first = img.pixels().next();
        assert!(
            first.is_some_and(|f| img.pixels().any(|p| p != f)),
            "snapshot {name} is empty"
        );
        return;
    }
    let reference = engine_dir().join("tests/snapshots").join(format!("{name}.png"));
    if std::env::var("UPDATE_SNAPSHOTS").is_ok_and(|v| v == "1") {
        std::fs::create_dir_all(reference.parent().unwrap()).unwrap();
        img.save(&reference).unwrap();
        return;
    }
    let want = image::open(&reference)
        .unwrap_or_else(|e| {
            panic!(
                "no snapshot {} ({e}), run with UPDATE_SNAPSHOTS=1 to make it",
                reference.display()
            )
        })
        .to_rgba8();
    let diff = compare(img, &want);
    if diff.as_ref().is_some_and(passes) {
        return;
    }
    let out = engine_dir().join("../../target/snapshots");
    std::fs::create_dir_all(&out).unwrap();
    img.save(out.join(format!("{name}.actual.png"))).unwrap();
    match diff {
        None => panic!(
            "snapshot {name}: size {:?}, reference {:?}",
            img.dimensions(),
            want.dimensions()
        ),
        Some(d) => {
            // red where a pixel is past the level, its old picture dimmed elsewhere
            let marks = RgbaImage::from_fn(img.width(), img.height(), |x, y| {
                let (p, q) = (img.get_pixel(x, y).0, want.get_pixel(x, y).0);
                if p.iter().zip(q).any(|(a, b)| a.abs_diff(b) > OVER_LEVEL) {
                    image::Rgba([255, 0, 0, 255])
                } else {
                    image::Rgba([q[0] / 4, q[1] / 4, q[2] / 4, 255])
                }
            });
            marks.save(out.join(format!("{name}.diff.png"))).unwrap();
            panic!(
                "snapshot {name} differs: mean {:.3} (max {MAX_MEAN}), over {:.4} (max {MAX_OVER}); see {}",
                d.mean,
                d.over,
                out.display()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grey(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_pixel(w, h, image::Rgba([90, 90, 90, 255]))
    }

    #[test]
    fn identical_images_match() {
        let d = compare(&grey(50, 50), &grey(50, 50)).unwrap();
        assert_eq!((d.mean, d.over), (0.0, 0.0));
        assert!(passes(&d));
    }

    #[test]
    fn one_pixel_off_in_10k_passes() {
        let a = RgbaImage::from_pixel(100, 100, image::Rgba([0, 0, 0, 255]));
        let mut b = a.clone();
        b.put_pixel(7, 7, image::Rgba([255, 0, 0, 255]));
        let d = compare(&a, &b).unwrap();
        assert!((d.over - 0.0001).abs() < 1e-6, "{d:?}");
        assert!(passes(&d));
    }

    #[test]
    fn one_percent_off_fails() {
        let a = RgbaImage::from_pixel(100, 100, image::Rgba([0, 0, 0, 255]));
        let mut b = a.clone();
        for x in 0..100 {
            b.put_pixel(x, 3, image::Rgba([255, 255, 255, 255]));
        }
        let d = compare(&a, &b).unwrap();
        assert!(!passes(&d), "{d:?}");
    }

    #[test]
    fn different_sizes_do_not_compare() {
        assert!(compare(&grey(10, 10), &grey(10, 11)).is_none());
    }
}
