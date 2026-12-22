// Adapted from Mochy Desktop (https://github.com/ryukeicii/Mochy-Desktop), GPL-3.0.
// the window and its event loop: input in, frames out only when something changed, and the window's own controls

mod chrome;
mod clipboard;

pub use chrome::Chrome;
pub use clipboard::Clipboard;

use crate::gfx::renderer::Renderer;
use crate::gfx::surface::{pick_alpha_mode, pick_color_space, pick_see_through_mode, pick_surface_format};
use crate::gfx::{Color, Gpu, GpuPrefs, Rect, Scene};
use crate::images::{Fetcher, ImageCache, Spawner};
use crate::text::TextSystem;
use crate::ui::input::{Button, ButtonEvent, Input, Key, KeyPress, Mods, Wheel};
use crate::ui::{Cursor, El, Ui};
use chrome::{edge_at, edge_cursor, is_double};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WKey, ModifiersState, NamedKey};
use winit::window::{CursorIcon, Fullscreen, ResizeDirection, Window, WindowId, WindowLevel};

// on linux a redraw still missing this long after it was asked for is asked for again
const FRAME_STALL: Duration = Duration::from_millis(250);

// how often an idle visible window sweeps expired textures and text layouts
const IDLE_SWEEP: Duration = Duration::from_secs(5);

// its own title, so a tiling script can be told to leave the mini player floating
const MINI_TITLE: &str = "Spotifry mini";

// a wheel notch in logical pixels
const LINE: f32 = 48.0;

// wayland touchpads report small unaccelerated pixel deltas, so they are scaled up on linux
pub(crate) const LINUX_PIXEL_SCROLL_SCALE: f32 = 3.3;

pub struct WindowOptions {
    pub title: String,
    pub app_id: String,
    pub size: (f32, f32),
    pub min_size: (f32, f32),
    // straight rgba8 for the taskbar and window switcher (not macos, which uses the bundle's)
    pub icon: Option<(u32, u32, Vec<u8>)>,
    pub gpu: GpuPrefs,
    // a second launch's XDG_ACTIVATION_TOKEN, so wayland lets the first window take focus
    pub activation_token: Option<String>,
}

impl Default for WindowOptions {
    fn default() -> Self {
        Self {
            title: "Spotifry".into(),
            app_id: "spotifry".into(),
            size: (1280.0, 800.0),
            min_size: (900.0, 600.0),
            icon: None,
            gpu: GpuPrefs::default(),
            activation_token: None,
        }
    }
}

pub struct RunOptions {
    pub window: WindowOptions,
    pub fetcher: Arc<dyn Fetcher>,
    pub spawn: Spawner,
}

pub trait App: 'static {
    // every drawn frame
    fn frame<'a>(&'a mut self, ui: &mut Ui, win: &mut WindowCtl) -> El<'a>;
    // after Waker::wake, also while the window is hidden
    fn wake(&mut self, _win: &mut WindowCtl) {}
    // true = quit, false = keep running (tray)
    fn close_requested(&mut self, _win: &mut WindowCtl) -> bool {
        true
    }
}

// wakes the ui thread from any thread
#[derive(Clone)]
pub struct Waker(Arc<dyn Fn() + Send + Sync>);

impl Waker {
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Waker(wake)
    }

    pub fn wake(&self) {
        (self.0)()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error("{0}")]
    Gpu(String),
    #[error("{0}")]
    Window(String),
}

// a wheel or touchpad delta in logical pixels, and whether it moves the view directly (touchpad) instead of gliding (notch)
pub(crate) fn map_scroll_delta(delta: MouseScrollDelta, scale: f64, linux: bool) -> (f32, f32, bool) {
    match delta {
        MouseScrollDelta::LineDelta(x, y) => (-x * LINE, -y * LINE, false),
        MouseScrollDelta::PixelDelta(p) => {
            let (dx, dy) = (-(p.x / scale) as f32, -(p.y / scale) as f32);
            if linux {
                // linux touchpads send small uneven steps: glide toward them like a wheel notch so scrolling feels smooth
                (dx * LINUX_PIXEL_SCROLL_SCALE, dy * LINUX_PIXEL_SCROLL_SCALE, false)
            } else {
                (dx, dy, true)
            }
        }
    }
}

// a plain mouse wheel moves sideways while shift is held, like in a browser
pub(crate) fn sideways(dx: f32, dy: f32, shift: bool) -> (f32, f32) {
    if shift && dx == 0.0 { (dy, 0.0) } else { (dx, dy) }
}

// what decides whether the loop draws, waits, or sleeps until a time
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FrameState {
    // an input event or a Waker::wake arrived
    pub dirty: bool,
    // the last frame reported something still moving
    pub moving: bool,
    // the soonest time the last frame asked to be woken (caret blink, timers)
    pub wake_at: Option<Instant>,
    pub sweep_at: Option<Instant>,
    // a redraw was asked for and not yet delivered, and whether it was asked again already
    pub redraw_pending_since: Option<Instant>,
    pub stall_retried: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Flow {
    Wait,
    Redraw,
    WaitUntil(Instant),
}

pub(crate) fn next_flow(s: &FrameState, now: Instant) -> Flow {
    if s.dirty || s.moving || s.wake_at.is_some_and(|at| at <= now) {
        return Flow::Redraw;
    }
    let stall = s
        .redraw_pending_since
        .filter(|_| cfg!(target_os = "linux") && !s.stall_retried)
        .map(|at| at + FRAME_STALL);
    match [s.wake_at, s.sweep_at, stall].into_iter().flatten().min() {
        Some(at) => Flow::WaitUntil(at),
        None => Flow::Wait,
    }
}

// a show or raise that needs the event loop, which alone can build the window wayland dropped
struct PendingShow {
    token: Option<String>,
}

pub struct WindowCtl {
    // none while wayland has the window dropped for hide()
    window: Option<Arc<Window>>,
    surface: Option<wgpu::Surface<'static>>,
    config: Option<wgpu::SurfaceConfiguration>,
    gpu: Gpu,
    renderer: Renderer,
    waker: Waker,
    options: WindowOptions,
    // hidden by hide() (set_visible(false), or dropped on wayland)
    hidden: bool,
    minimized: bool,
    occluded: bool,
    focused: bool,
    maximized: bool,
    fullscreen: bool,
    // the mini player's size while it is up, and the size and maximised state to go back to
    mini: Option<(f32, f32)>,
    full: Option<((f32, f32), bool)>,
    scale: f32,
    // the unmaximised size and maximised state a dropped wayland window comes back with
    restore_size: Option<LogicalSize<f32>>,
    restore_maximized: bool,
    pending_show: Option<PendingShow>,
    exit: bool,
    // a close asked for from inside the window, treated like the title bar's close
    close: bool,
    trimmed: bool,
    pub(crate) input: Input,
    pub(crate) state: FrameState,
    // the caret of a focused text field, copied from the Ui each frame, or none to turn the input method off
    pub(crate) ime_request: Option<Rect>,
    ime_allowed: bool,
}

impl WindowCtl {
    // a controller with no window or surface, for tests
    pub(crate) fn without_window(gpu: Gpu) -> Self {
        let renderer = Renderer::new(&gpu);
        WindowCtl {
            window: None,
            surface: None,
            config: None,
            gpu,
            renderer,
            waker: Waker::new(Arc::new(|| {})),
            options: WindowOptions::default(),
            hidden: false,
            minimized: false,
            occluded: false,
            focused: true,
            maximized: false,
            fullscreen: false,
            mini: None,
            full: None,
            scale: 1.0,
            restore_size: None,
            restore_maximized: false,
            pending_show: None,
            exit: false,
            close: false,
            trimmed: false,
            input: Input::default(),
            state: FrameState::default(),
            ime_request: None,
            ime_allowed: false,
        }
    }

    pub fn waker(&self) -> Waker {
        self.waker.clone()
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    // the Windows HWND, which the system media controls attach to; None elsewhere or before the window exists
    pub fn hwnd(&self) -> Option<*mut std::ffi::c_void> {
        #[cfg(windows)]
        {
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            let handle = self.window.as_ref()?.window_handle().ok()?;
            if let RawWindowHandle::Win32(h) = handle.as_raw() {
                return Some(h.hwnd.get() as *mut std::ffi::c_void);
            }
        }
        None
    }

    pub fn chrome(&self) -> Chrome {
        Chrome::for_os(cfg!(target_os = "macos"), self.fullscreen)
    }

    // logical size of the window's content
    pub fn size(&self) -> (f32, f32) {
        match &self.window {
            Some(w) => {
                let s = w.inner_size();
                (s.width as f32 / self.scale, s.height as f32 / self.scale)
            }
            None => self
                .restore_size
                .map(|s| (s.width, s.height))
                .unwrap_or(self.options.size),
        }
    }

    pub fn show(&mut self) {
        self.bring_back(None, false);
    }

    pub fn hide(&mut self) {
        let Some(window) = self.window.clone() else { return };
        self.hidden = true;
        self.input = Input::default();
        self.state.redraw_pending_since = None;
        if !chrome::is_wayland(&window) {
            window.set_visible(false);
        }
    }

    // an invisible wayland window stays mapped, so it goes: between frames, since a frame still holds its texture
    fn drop_hidden(&mut self) {
        let Some(window) = self.window.clone() else { return };
        if self.hidden && chrome::is_wayland(&window) {
            self.remember(&window);
            // the surface first so wgpu lets go of the window
            self.surface = None;
            self.window = None;
        }
    }

    // un-minimise, show and focus; on wayland the activation token lets the compositor hand over focus
    pub fn raise(&mut self, activation_token: Option<String>) {
        self.bring_back(activation_token, true);
    }

    fn bring_back(&mut self, token: Option<String>, focus: bool) {
        if let Some(window) = self.window.clone() {
            // a wayland window can't take focus once minimised, but a new one carrying the token can
            let rebuild = focus && token.is_some() && chrome::is_wayland(&window) && self.minimized;
            if !rebuild {
                window.set_visible(true);
                if focus {
                    window.set_minimized(false);
                    window.focus_window();
                    if chrome::is_wayland(&window) {
                        window.request_user_attention(Some(winit::window::UserAttentionType::Critical));
                    }
                }
                self.shown();
                return;
            }
            self.remember(&window);
        }
        self.pending_show = Some(PendingShow { token });
    }

    fn shown(&mut self) {
        self.hidden = false;
        self.minimized = false;
        self.occluded = false;
        self.state.dirty = true;
        self.state.redraw_pending_since = None;
        self.state.stall_retried = false;
    }

    fn remember(&mut self, window: &Window) {
        self.restore_maximized = window.is_maximized();
        let s = window.inner_size();
        if !self.restore_maximized && s.width > 0 && s.height > 0 {
            let k = window.scale_factor() as f32;
            self.restore_size = Some(LogicalSize::new(s.width as f32 / k, s.height as f32 / k));
        }
    }

    pub fn is_visible(&self) -> bool {
        self.window.is_some() && !self.hidden
    }

    pub fn is_focused(&self) -> bool {
        self.focused
    }

    pub fn minimize(&mut self) {
        if let Some(w) = &self.window {
            w.set_minimized(true);
        }
    }

    pub fn toggle_maximize(&mut self) {
        let Some(w) = &self.window else { return };
        if w.fullscreen().is_some() {
            w.set_fullscreen(None);
        } else {
            w.set_maximized(!w.is_maximized());
        }
    }

    pub fn is_maximized(&self) -> bool {
        self.maximized
    }

    // borderless on the current monitor; leaving it brings back the maximised state or earlier size (winit keeps them)
    pub fn set_fullscreen(&mut self, on: bool) {
        let Some(w) = &self.window else { return };
        w.set_fullscreen(on.then_some(Fullscreen::Borderless(None)));
        self.fullscreen = on;
        self.state.dirty = true;
    }

    pub fn is_fullscreen(&self) -> bool {
        self.fullscreen
    }

    /// The height of the screen the window is on, in its own pixels.
    pub fn screen_height(&self) -> Option<u32> {
        Some(self.window.as_ref()?.current_monitor()?.size().height)
    }

    // shrinks to a small fixed window that stays on top, or brings the full one back
    pub fn set_mini(&mut self, size: Option<(f32, f32)>) {
        if size.is_some() && self.mini.is_none() {
            self.full = Some((self.size(), self.maximized));
        }
        if size.is_none() && self.mini.is_none() {
            return;
        }
        self.mini = size;
        let Some(window) = self.window.clone() else { return };
        // wayland ignores a size asked of a tiled or maximised window, so it gets a new one
        if chrome::is_wayland(&window) {
            if size.is_some() {
                self.fullscreen = false;
                self.maximized = false;
                self.restore_size = None;
                self.restore_maximized = false;
            } else {
                let (full, maximized) = self.full.take().unwrap_or((self.options.size, false));
                self.restore_size = Some(LogicalSize::new(full.0, full.1));
                self.restore_maximized = maximized;
            }
            self.pending_show = Some(PendingShow { token: None });
            return;
        }
        if size.is_some() {
            window.set_fullscreen(None);
            window.set_maximized(false);
            self.fullscreen = false;
            self.maximized = false;
            self.apply_mini(&window);
        } else {
            let min = self.options.min_size;
            window.set_title(&self.options.title);
            window.set_transparent(false);
            window.set_window_level(WindowLevel::Normal);
            window.set_max_inner_size(None::<LogicalSize<f32>>);
            window.set_min_inner_size(Some(LogicalSize::new(min.0, min.1)));
            let (full, maximized) = self.full.take().unwrap_or((self.options.size, false));
            let _ = window.request_inner_size(LogicalSize::new(full.0, full.1));
            window.set_maximized(maximized);
        }
        // wayland resizes at once and sends no event for it
        self.configure();
    }

    // wayland ignores the window level: the desktop's own "keep above" does it there
    fn apply_mini(&self, window: &Window) {
        let Some((w, h)) = self.mini else { return };
        let size = LogicalSize::new(w, h);
        window.set_title(MINI_TITLE);
        window.set_transparent(true);
        window.set_window_level(WindowLevel::AlwaysOnTop);
        window.set_min_inner_size(Some(size));
        window.set_max_inner_size(Some(size));
        let _ = window.request_inner_size(size);
    }

    // whether pixels with no alpha show what is behind the window, so the mini player can round its corners
    pub fn see_through(&self) -> bool {
        self.config.as_ref().is_some_and(|c| {
            self.mini.is_some()
                && matches!(
                    c.alpha_mode,
                    wgpu::CompositeAlphaMode::PreMultiplied | wgpu::CompositeAlphaMode::PostMultiplied
                )
        })
    }

    pub fn set_title(&mut self, title: &str) {
        self.options.title = title.to_string();
        if let Some(w) = &self.window {
            w.set_title(title);
        }
    }

    pub fn exit(&mut self) {
        self.exit = true;
    }

    // as if the window's close button was pressed: the app's close_requested decides whether to quit
    pub fn request_close(&mut self) {
        self.close = true;
    }

    // lays build out at (w / scale) x (h / scale) logical px and draws it into an offscreen picture w x h,
    // on the window's gpu; its boxes take no pointer. None if the gpu refuses
    pub fn render_to_image<'a>(
        &mut self,
        ui: &mut Ui,
        w: u32,
        h: u32,
        scale: f32,
        build: impl FnOnce(&mut Ui) -> El<'a>,
    ) -> Option<image::RgbaImage> {
        let mut scene = offscreen_scene(&self.gpu, w, h, scale)?;
        let root = build(ui);
        let area = Rect::new(0.0, 0.0, scene.width(), scene.height());
        ui.paint_offscreen(root, &mut scene, area);
        ui.images.drain(&mut self.renderer, &self.gpu);
        let img = read_back(&self.gpu, &mut self.renderer, &mut scene, &mut ui.text);
        // the window's frame picture was swapped for this one, so the next frame draws in full
        self.state.dirty = true;
        img
    }

    fn not_drawing(&self) -> bool {
        self.window.is_none() || self.surface.is_none() || self.hidden || self.minimized || self.occluded
    }

    fn configure(&mut self) {
        let (Some(window), Some(surface), Some(config)) = (&self.window, &self.surface, &mut self.config) else {
            return;
        };
        let size = window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        config.width = size.width;
        config.height = size.height;
        let caps = surface.get_capabilities(&self.gpu.adapter);
        config.alpha_mode = self
            .mini
            .and_then(|_| pick_see_through_mode(&caps))
            .unwrap_or_else(|| pick_alpha_mode(&caps));
        surface.configure(&self.gpu.device, config);
        self.scale = window.scale_factor() as f32;
        self.state.dirty = true;
    }

    // a surface for a window that has none yet (the first one, or one rebuilt on wayland)
    fn attach_surface(&mut self) -> Result<(), String> {
        let Some(window) = self.window.clone() else {
            return Ok(());
        };
        let surface = self
            .gpu
            .instance
            .create_surface(window.clone())
            .map_err(|e| format!("Couldn't draw into the window ({e})."))?;
        self.config = Some(surface_config(&surface, &self.gpu.adapter, &window)?);
        self.surface = Some(surface);
        self.configure();
        Ok(())
    }

    // gives back gpu and text memory while nothing is shown
    fn trim(&mut self, ui: &mut Ui) {
        if self.trimmed {
            return;
        }
        self.trimmed = true;
        ui.images.trim_background(&mut self.renderer, &self.gpu);
        self.renderer.trim_background(&self.gpu);
        ui.text.trim_background();
        self.state.sweep_at = None;
    }

    fn sweep(&mut self, ui: &mut Ui, now: Instant) {
        let freed =
            self.renderer.sweep_idle(&self.gpu) | ui.text.sweep_idle() | ui.images.sweep(&mut self.renderer, &self.gpu);
        let more = freed || ui.text.has_cached_layouts() || ui.text.has_loaded_fonts();
        self.state.sweep_at = more.then_some(now + IDLE_SWEEP);
    }

    fn sync_ime(&mut self) {
        let Some(window) = &self.window else { return };
        let wanted = self.ime_request.is_some();
        if wanted != self.ime_allowed {
            self.ime_allowed = wanted;
            window.set_ime_allowed(wanted);
        }
        if let Some(r) = self.ime_request {
            window.set_ime_cursor_area(LogicalPosition::new(r.x, r.y), LogicalSize::new(r.w.max(1.0), r.h));
        }
    }
}

// a scene for one picture w x h drawn off screen, shared by WindowCtl::render_to_image and the tests;
// None for a size the gpu can't draw
pub(crate) fn offscreen_scene(gpu: &Gpu, w: u32, h: u32, scale: f32) -> Option<Scene> {
    let max = gpu.device.limits().max_texture_dimension_2d;
    if w == 0 || h == 0 || w > max || h > max || scale.is_nan() || scale <= 0.0 {
        return None;
    }
    let mut scene = Scene::new();
    scene.begin(w as f32 / scale, h as f32 / scale, scale);
    Some(scene)
}

pub(crate) fn read_back(
    gpu: &Gpu,
    renderer: &mut Renderer,
    scene: &mut Scene,
    text: &mut TextSystem,
) -> Option<image::RgbaImage> {
    renderer.render(gpu, scene, text, None);
    let (pw, ph, pixels) = renderer.read_pixels(gpu)?;
    image::RgbaImage::from_raw(pw, ph, pixels)
}

fn cursor_icon(c: Cursor) -> CursorIcon {
    match c {
        Cursor::Default => CursorIcon::Default,
        Cursor::Pointer => CursorIcon::Pointer,
        Cursor::Text => CursorIcon::Text,
        Cursor::Grab => CursorIcon::Grab,
        Cursor::Grabbing => CursorIcon::Grabbing,
        Cursor::NotAllowed => CursorIcon::NotAllowed,
    }
}

fn surface_config(
    surface: &wgpu::Surface<'_>,
    adapter: &wgpu::Adapter,
    window: &Window,
) -> Result<wgpu::SurfaceConfiguration, String> {
    let caps = surface.get_capabilities(adapter);
    let format = pick_surface_format(&caps).ok_or("This window can't be drawn into.")?;
    let size = window.inner_size();
    Ok(wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format,
        color_space: pick_color_space(&caps, format),
        width: size.width.max(1),
        height: size.height.max(1),
        present_mode: wgpu::PresentMode::AutoVsync,
        // double buffering on macos and linux keeps a third full-size drawable out of memory
        desired_maximum_frame_latency: if cfg!(any(target_os = "macos", target_os = "linux")) {
            1
        } else {
            2
        },
        alpha_mode: pick_alpha_mode(&caps),
        view_formats: vec![],
    })
}

struct Runner<A, M> {
    options: Option<RunOptions>,
    make: Option<M>,
    app: Option<A>,
    ctl: Option<WindowCtl>,
    ui: Option<Ui>,
    scene: Scene,
    started: Instant,
    // what the window shows now: a resize edge's arrows win over the app's cursor
    cursor: CursorIcon,
    app_cursor: Cursor,
    proxy: Arc<Mutex<EventLoopProxy<()>>>,
    error: Option<RunError>,
    modifiers: ModifiersState,
    edge: Option<ResizeDirection>,
    drag_pressed: Option<(Instant, (f32, f32))>,
    // a macos ctrl-click went down as a right press, so its release is a right release too
    ctrl_click: bool,
    // the screen reader link, made before the window is first shown
    a11y: Option<(accesskit_winit::Adapter, Arc<crate::a11y::Shared>)>,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
}

pub fn run<A: App>(options: RunOptions, make: impl FnOnce(&mut WindowCtl, &mut Ui) -> A) -> Result<(), RunError> {
    let event_loop =
        EventLoop::new().map_err(|e| RunError::Window(format!("Couldn't start the window system ({e}).")))?;
    let mut runner = Runner {
        options: Some(options),
        make: Some(make),
        app: None,
        ctl: None,
        ui: None,
        scene: Scene::new(),
        started: Instant::now(),
        cursor: CursorIcon::Default,
        app_cursor: Cursor::Default,
        proxy: Arc::new(Mutex::new(event_loop.create_proxy())),
        error: None,
        modifiers: ModifiersState::empty(),
        edge: None,
        drag_pressed: None,
        ctrl_click: false,
        a11y: None,
        wake: None,
    };
    event_loop
        .run_app(&mut runner)
        .map_err(|e| RunError::Window(format!("The window closed unexpectedly ({e}).")))?;
    runner.error.map_or(Ok(()), Err)
}

impl<A: App, M: FnOnce(&mut WindowCtl, &mut Ui) -> A> Runner<A, M> {
    fn open(&mut self, event_loop: &ActiveEventLoop) -> Result<(), RunError> {
        let RunOptions {
            window: mut options,
            fetcher,
            spawn,
        } = self.options.take().expect("opened once");
        let mut attrs = chrome::attributes(&options).with_visible(false);
        if let Some(token) = options.activation_token.take() {
            attrs = with_token(attrs, token);
        }
        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .map_err(|e| RunError::Window(format!("Couldn't open the window ({e}).")))?,
        );
        chrome::style_macos_window(&window);
        let log: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(|_| {});
        let (gpu, surface) = Gpu::open_window(window.clone(), &options.gpu, log).map_err(RunError::Gpu)?;
        let config = surface_config(&surface, &gpu.adapter, &window).map_err(RunError::Gpu)?;
        let proxy = self.proxy.clone();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            if let Ok(p) = proxy.lock() {
                let _ = p.send_event(());
            }
        });
        let renderer = Renderer::new(&gpu);
        let mut ui = Ui::new(
            TextSystem::new_fast(wake.clone()),
            ImageCache::new(fetcher, spawn, wake.clone()),
            cfg!(target_os = "macos"),
        );
        let mut ctl = WindowCtl {
            scale: window.scale_factor() as f32,
            waker: Waker(wake.clone()),
            window: Some(window.clone()),
            surface: Some(surface),
            config: Some(config),
            gpu,
            renderer,
            options,
            hidden: false,
            minimized: false,
            occluded: false,
            focused: true,
            maximized: false,
            fullscreen: false,
            mini: None,
            full: None,
            restore_size: None,
            restore_maximized: false,
            pending_show: None,
            exit: false,
            close: false,
            trimmed: false,
            input: Input::default(),
            state: FrameState {
                dirty: true,
                ..FrameState::default()
            },
            ime_request: None,
            ime_allowed: false,
        };
        ctl.configure();
        self.a11y = crate::a11y::attach(event_loop, &window, wake.clone());
        self.wake = Some(wake);
        window.set_visible(true);
        let make = self.make.take().expect("made once");
        self.app = Some(make(&mut ctl, &mut ui));
        self.ctl = Some(ctl);
        self.ui = Some(ui);
        Ok(())
    }

    // builds the window again after wayland dropped it, with its old size and maximised state
    fn rebuild(&mut self, event_loop: &ActiveEventLoop, token: Option<String>) {
        let Some(ctl) = &mut self.ctl else { return };
        ctl.surface = None;
        ctl.window = None;
        // hidden until the adapter exists (winit requirement), like the first window
        let mut attrs = chrome::attributes(&ctl.options)
            .with_maximized(ctl.restore_maximized)
            .with_visible(false);
        if let Some(size) = ctl.restore_size {
            attrs = attrs.with_inner_size(size);
        }
        if let Some(token) = token {
            attrs = with_token(attrs, token);
        }
        if let Some((w, h)) = ctl.mini {
            let size = LogicalSize::new(w, h);
            attrs = attrs
                .with_title(MINI_TITLE)
                .with_inner_size(size)
                .with_min_inner_size(size)
                .with_max_inner_size(size)
                .with_transparent(true);
        }
        match event_loop.create_window(attrs) {
            Ok(w) => {
                if let Some(wake) = self.wake.clone() {
                    self.a11y = crate::a11y::attach(event_loop, &w, wake);
                }
                w.set_visible(true);
                ctl.apply_mini(&w);
                ctl.window = Some(Arc::new(w));
            }
            Err(e) => return eprintln!("couldn't bring the window back ({e})"),
        }
        if let Err(e) = ctl.attach_surface() {
            eprintln!("{e}");
        }
        ctl.ime_allowed = false;
        ctl.trimmed = false;
        ctl.shown();
    }

    fn pointer_button(&mut self, window: &Window, state: ElementState, button: MouseButton) {
        let (Some(ctl), Some(ui)) = (&mut self.ctl, &self.ui) else {
            return;
        };
        let down = state == ElementState::Pressed;
        let mods = Mods::from_winit(self.modifiers);
        let Some(mut button) = Button::from_winit(button) else {
            return;
        };
        // ctrl-click is the mac's right click
        if cfg!(target_os = "macos") && button == Button::Left {
            if down && mods.ctrl {
                self.ctrl_click = true;
            }
            if self.ctrl_click {
                button = Button::Right;
                self.ctrl_click &= down;
            }
        }
        let at = ctl.input.pointer.unwrap_or((0.0, 0.0));
        if down && button == Button::Left && !ctl.fullscreen {
            let mini = ctl.mini.is_some();
            if let Some(edge) = self.edge {
                let _ = window.drag_resize_window(edge);
                return;
            }
            if ui.drag_at(at.0, at.1) {
                let now = Instant::now();
                if !mini && !cfg!(target_os = "macos") && is_double(self.drag_pressed, now, at) {
                    self.drag_pressed = None;
                    ctl.toggle_maximize();
                } else {
                    self.drag_pressed = Some((now, at));
                    let _ = window.drag_window();
                }
                return;
            }
        }
        ctl.input.buttons.push(ButtonEvent { button, down, at, mods });
    }

    fn update_edge(&mut self, window: &Window, x: f32, y: f32) {
        let Some(ctl) = &self.ctl else { return };
        let edge = if cfg!(target_os = "macos") || ctl.maximized || ctl.fullscreen || ctl.mini.is_some() {
            None
        } else {
            let (w, h) = ctl.size();
            edge_at(x, y, w, h)
        };
        self.edge = edge;
        self.show_cursor(window);
    }

    fn show_cursor(&mut self, window: &Window) {
        let icon = match self.edge {
            Some(_) => edge_cursor(self.edge),
            None => cursor_icon(self.app_cursor),
        };
        if icon != self.cursor {
            self.cursor = icon;
            window.set_cursor(icon);
        }
    }

    fn key(&mut self, window: &Window, event: winit::event::KeyEvent) {
        let Some(ctl) = &mut self.ctl else { return };
        let mods = Mods::from_winit(self.modifiers);
        // f11, and ctrl+cmd+f on macos, toggle full screen even while typing; they never reach the app
        let full_screen = match &event.logical_key {
            WKey::Named(NamedKey::F11) => true,
            WKey::Character(c) => cfg!(target_os = "macos") && mods.logo && mods.ctrl && c.eq_ignore_ascii_case("f"),
            _ => false,
        };
        if full_screen {
            if !event.repeat {
                let on = window.fullscreen().is_none();
                ctl.set_fullscreen(on);
            }
            return;
        }
        if let Some(key) = Key::from_winit(&event.logical_key) {
            ctl.input.keys.push(KeyPress {
                key,
                mods,
                repeat: event.repeat,
                used: false,
            });
        }
        if let Some(text) = event.text.as_deref() {
            ctl.input.typed(text, mods);
        }
    }

    fn frame(&mut self) {
        #[cfg(target_os = "macos")]
        objc2::rc::autoreleasepool(|_| self.frame_inner());
        #[cfg(not(target_os = "macos"))]
        self.frame_inner();
    }

    fn frame_inner(&mut self) {
        let (Some(ctl), Some(app), Some(ui)) = (&mut self.ctl, &mut self.app, &mut self.ui) else {
            return;
        };
        ctl.state.redraw_pending_since = None;
        ctl.state.stall_retried = false;
        let Some(window) = ctl.window.clone() else { return };
        let size = window.inner_size();
        // x11 can restore a minimised window with nothing but a redraw, so this is checked here too
        ctl.minimized = size.width == 0 || size.height == 0 || window.is_minimized() == Some(true);
        if ctl.not_drawing() {
            return;
        }
        let Some(surface) = &ctl.surface else { return };
        let (texture, suboptimal) = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) => (t, false),
            wgpu::CurrentSurfaceTexture::Suboptimal(t) => (t, true),
            wgpu::CurrentSurfaceTexture::Occluded => {
                ctl.occluded = true;
                return;
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                ctl.configure();
                return;
            }
            _ => return,
        };
        ctl.trimmed = false;
        ctl.scale = window.scale_factor() as f32;
        ctl.maximized = window.is_maximized();
        ctl.fullscreen = window.fullscreen().is_some();
        ui.text.poll_fonts();
        ui.images.drain(&mut ctl.renderer, &ctl.gpu);

        let (lw, lh) = (size.width as f32 / ctl.scale, size.height as f32 / ctl.scale);
        self.scene.begin(lw, lh, ctl.scale);
        self.scene.background = if ctl.see_through() {
            Color::TRANSPARENT
        } else {
            ui.theme().bg
        };
        ui.input.clone_from(&ctl.input);
        ctl.input.end_frame();
        let reader = self
            .a11y
            .as_ref()
            .map(|(_, s)| s.clone())
            .filter(|s| s.active.load(Ordering::Relaxed));
        match &reader {
            Some(_) => ui.a11y_on(ctl.scale),
            None => ui.a11y_off(),
        }
        ui.begin(self.started.elapsed().as_secs_f32(), (lw, lh));
        if let Some(shared) = &reader {
            for req in shared.take() {
                crate::a11y::act(ui, req);
            }
        }
        let root = app.frame(ui, ctl);
        ui.paint(root, &mut self.scene, Rect::new(0.0, 0.0, lw, lh));
        if let (true, Some((adapter, _))) = (reader.is_some(), &mut self.a11y) {
            adapter.update_if_active(|| crate::a11y::tree(ui).expect("collector is on"));
        }
        if ctl.fullscreen && ui.input.unused_escape() {
            ctl.set_fullscreen(false);
        }
        ctl.ime_request = ui.ime_area;
        ctl.sync_ime();

        let Some((format, color_space)) = ctl.config.as_ref().map(|c| (c.format, c.color_space)) else {
            return;
        };
        let view = texture.texture.create_view(&wgpu::TextureViewDescriptor::default());
        ctl.renderer.render(
            &ctl.gpu,
            &mut self.scene,
            &mut ui.text,
            Some((&view, format, color_space)),
        );
        drop(view);
        window.pre_present_notify();
        ctl.gpu.queue.present(texture);
        if suboptimal {
            ctl.configure();
        }
        ui.images.end_frame(&mut ctl.renderer, &ctl.gpu);
        let _ = ctl.gpu.device.poll(wgpu::PollType::Poll);
        let end = ui.end();
        let now = Instant::now();
        ctl.state.moving = end.moving || ui.images.animating();
        ctl.state.wake_at = end.wake.map(|d| now + d);
        ctl.state.sweep_at.get_or_insert(now + IDLE_SWEEP);
        self.app_cursor = ui.cursor();
        self.show_cursor(&window);
    }
}

#[cfg(target_os = "linux")]
fn with_token(attrs: winit::window::WindowAttributes, token: String) -> winit::window::WindowAttributes {
    use winit::platform::startup_notify::WindowAttributesExtStartupNotify;
    attrs.with_activation_token(winit::window::ActivationToken::from_raw(token))
}

#[cfg(not(target_os = "linux"))]
fn with_token(attrs: winit::window::WindowAttributes, _token: String) -> winit::window::WindowAttributes {
    attrs
}

impl<A: App, M: FnOnce(&mut WindowCtl, &mut Ui) -> A> ApplicationHandler for Runner<A, M> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.options.is_none() {
            return;
        }
        if let Err(e) = self.open(event_loop) {
            self.error = Some(e);
            event_loop.exit();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(ctl) = &mut self.ctl else { return };
        // events still queued for a window wayland dropped are ignored
        let Some(window) = ctl.window.clone().filter(|w| w.id() == id) else {
            return;
        };
        let scale = window.scale_factor();
        if let Some((adapter, _)) = &mut self.a11y {
            adapter.process_event(&window, &event);
        }
        match event {
            WindowEvent::CloseRequested => {
                if let Some(app) = &mut self.app
                    && app.close_requested(ctl)
                {
                    event_loop.exit();
                }
                return;
            }
            WindowEvent::Moved(_) => self.drag_pressed = None,
            WindowEvent::Resized(size) => {
                ctl.minimized = size.width == 0 || size.height == 0;
                ctl.configure();
            }
            WindowEvent::ScaleFactorChanged { .. } => ctl.configure(),
            WindowEvent::Occluded(hidden) => ctl.occluded = hidden,
            WindowEvent::Focused(focused) => {
                ctl.focused = focused;
                if focused {
                    ctl.occluded = false;
                    let s = window.inner_size();
                    ctl.minimized = s.width == 0 || s.height == 0 || window.is_minimized() == Some(true);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let (x, y) = ((position.x / scale) as f32, (position.y / scale) as f32);
                ctl.input.pointer = Some((x, y));
                self.update_edge(&window, x, y);
            }
            WindowEvent::CursorLeft { .. } => ctl.input.pointer = None,
            WindowEvent::MouseInput { state, button, .. } => self.pointer_button(&window, state, button),
            WindowEvent::MouseWheel { delta, phase, .. } => {
                let (dx, dy, direct) = map_scroll_delta(delta, scale, cfg!(target_os = "linux"));
                let shift = self.modifiers.shift_key();
                let (dx, dy) = sideways(dx, dy, shift);
                ctl.input.wheel.push(Wheel {
                    dx,
                    dy,
                    direct,
                    phase,
                    shift,
                });
            }
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::Ime(ime) => match ime {
                Ime::Preedit(text, cursor) => ctl.input.preedit(text, cursor),
                Ime::Commit(text) => ctl.input.committed(&text),
                Ime::Disabled => ctl.input.ime = None,
                Ime::Enabled => {}
            },
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                self.key(&window, event)
            }
            WindowEvent::RedrawRequested => {
                self.frame();
                return;
            }
            _ => return,
        }
        if let Some(ctl) = &mut self.ctl {
            ctl.state.dirty = true;
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, _event: ()) {
        let (Some(ctl), Some(app)) = (&mut self.ctl, &mut self.app) else {
            return;
        };
        app.wake(ctl);
        ctl.state.dirty = true;
    }

    // draws only on input, a wake, motion or a due timer; otherwise sleeps
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(ctl) = &mut self.ctl {
            ctl.drop_hidden();
        }
        if let Some(show) = self.ctl.as_mut().and_then(|c| c.pending_show.take()) {
            self.rebuild(event_loop, show.token);
        }
        if self.ctl.as_mut().is_some_and(|c| std::mem::take(&mut c.close))
            && let (Some(app), Some(ctl)) = (&mut self.app, &mut self.ctl)
            && app.close_requested(ctl)
        {
            event_loop.exit();
            return;
        }
        let (Some(ctl), Some(ui)) = (&mut self.ctl, &mut self.ui) else {
            return;
        };
        if ctl.exit {
            event_loop.exit();
            return;
        }
        let now = Instant::now();
        if ctl.window.is_none() || ctl.hidden || ctl.minimized {
            // nothing is drawn, but App::wake keeps running from user_event
            ctl.trim(ui);
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }
        if ctl.state.sweep_at.is_some_and(|at| now >= at) {
            ctl.sweep(ui, now);
        }
        if ctl.occluded {
            event_loop.set_control_flow(match ctl.state.sweep_at {
                Some(at) => ControlFlow::WaitUntil(at),
                None => ControlFlow::Wait,
            });
            return;
        }
        // linux asks once more for a redraw the compositor never delivered
        let stalled = ctl.state.redraw_pending_since.is_some_and(|at| now >= at + FRAME_STALL);
        if cfg!(target_os = "linux") && stalled && !ctl.state.stall_retried {
            ctl.state.stall_retried = true;
            if let Some(w) = &ctl.window {
                w.request_redraw();
            }
        }
        match next_flow(&ctl.state, now) {
            Flow::Redraw => {
                ctl.state.dirty = false;
                ctl.state.redraw_pending_since.get_or_insert(now);
                if let Some(w) = &ctl.window {
                    w.request_redraw();
                }
                let flow = next_flow(&ctl.state, now);
                event_loop.set_control_flow(match flow {
                    Flow::WaitUntil(at) => ControlFlow::WaitUntil(at),
                    _ => ControlFlow::Wait,
                });
            }
            Flow::WaitUntil(at) => event_loop.set_control_flow(ControlFlow::WaitUntil(at)),
            Flow::Wait => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::dpi::PhysicalPosition;

    #[test]
    fn line_delta_is_48px() {
        assert_eq!(
            map_scroll_delta(MouseScrollDelta::LineDelta(0.0, 1.0), 1.0, false),
            (0.0, -48.0, false)
        );
    }

    #[test]
    fn linux_pixel_delta_scaled() {
        let (_, dy, direct) = map_scroll_delta(
            MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, 10.0)),
            1.0,
            true,
        );
        assert!((dy + 33.0).abs() < 1e-4, "{dy}");
        assert!(!direct, "linux pixel scrolls glide");
        let (_, dy, direct) = map_scroll_delta(
            MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, 10.0)),
            2.0,
            false,
        );
        assert_eq!((dy, direct), (-5.0, true));
    }

    #[test]
    fn shift_turns_wheel_sideways() {
        assert_eq!(sideways(0.0, -48.0, true), (-48.0, 0.0));
        assert_eq!(sideways(0.0, -48.0, false), (0.0, -48.0));
        assert_eq!(sideways(5.0, -48.0, true), (5.0, -48.0));
    }

    #[test]
    fn idle_waits() {
        assert_eq!(next_flow(&FrameState::default(), Instant::now()), Flow::Wait);
    }

    #[test]
    fn animation_polls_next_frame() {
        let s = FrameState {
            moving: true,
            ..FrameState::default()
        };
        assert_eq!(next_flow(&s, Instant::now()), Flow::Redraw);
    }

    #[test]
    fn wake_in_waits_until() {
        let now = Instant::now();
        let s = FrameState {
            wake_at: Some(now + Duration::from_millis(530)),
            ..FrameState::default()
        };
        assert_eq!(next_flow(&s, now), Flow::WaitUntil(now + Duration::from_millis(530)));
        assert_eq!(next_flow(&s, now + Duration::from_millis(530)), Flow::Redraw);
    }

    #[test]
    fn input_or_wake_draws() {
        let s = FrameState {
            dirty: true,
            ..FrameState::default()
        };
        assert_eq!(next_flow(&s, Instant::now()), Flow::Redraw);
    }
}
