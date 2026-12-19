// Adapted from Mochy Desktop (https://github.com/ryukeicii/Mochy-Desktop), GPL-3.0.
// turns a recorded scene into gpu passes (layers, blurs, glows, glass), then runs them all from one command buffer

use super::arena::Arena;
use super::blur::{self, BlurQuality, MAX_PAIRS};
use super::geom::Rect;
use super::pipelines::Pipelines;
use super::pool::{Pool, texture_bind};
use super::progressive::{BandPlan, MAX_BANDS};
use super::scene::{Backdrop, BackdropBlur, Cmd, Edge, Glow, GlowMode, ImageId, Layer, Mask, QuadTex, Scene};
use super::schedule::{PassInfo, schedule};
use super::{Gpu, LAYER_FORMAT};
use crate::text::TextSystem;
use std::ops::Range;

const NO_CLIP: Rect = Rect::new(-1.0e6, -1.0e6, 2.0e6, 2.0e6);

// how soft the bloom threshold is, in colour units either side of it
const BLOOM_KNEE: f32 = 0.12;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Tex {
    Root,
    Pool(usize),
    Image(ImageId),
    GlyphMask,
    GlyphColor,
    Blank,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fx {
    Down,
    Gauss,
    Variable,
    Composite,
    CompositeAdd,
}

enum Draw {
    Quads { view: u32, tex: Tex, range: Range<u32> },
    Fx { pipe: Fx, params: u32, src: Tex },
}

struct Pass {
    target: Tex,
    clear: Option<wgpu::Color>,
    draws: Range<usize>,
}

// a picture inside a texture and the scene rect it stands for
#[derive(Clone, Copy, Debug)]
struct Img {
    tex: Tex,
    size: [f32; 2],
    area: [f32; 4],
    scene: Rect,
    owned: bool,
}

impl Img {
    fn width(&self) -> f32 {
        self.area[2] - self.area[0]
    }

    fn height(&self) -> f32 {
        self.area[3] - self.area[1]
    }

    // scene pixels per texture pixel
    fn k(&self) -> f32 {
        self.scene.w / self.width().max(1.0)
    }
}

// somewhere being drawn into, the frame itself or a layer's own texture
#[derive(Clone, Copy)]
struct Surface {
    tex: Tex,
    origin: [f32; 2],
    size: [f32; 2],
    area: Rect,
    view: u32,
}

// how a finished picture goes back onto its parent
struct Look {
    clip: Rect,
    radii: [f32; 4],
    opacity: f32,
    saturation: f32,
    brightness: f32,
    masks: [Option<Mask>; 2],
    tint: Option<[f32; 4]>,
    overlay: Option<[f32; 4]>,
    gain: f32,
    add: bool,
    dither: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            clip: NO_CLIP,
            radii: [0.0; 4],
            opacity: 1.0,
            saturation: 1.0,
            brightness: 1.0,
            masks: [None; 2],
            tint: None,
            overlay: None,
            gain: 1.0,
            add: false,
            dither: false,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ViewParams {
    origin: [f32; 2],
    size: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BlurParams {
    dst: [f32; 4],
    target_size: [f32; 4],
    src: [f32; 4],
    map: [f32; 4],
    tex: [f32; 4],
    misc: [f32; 4],
    kernel: [[f32; 4]; MAX_PAIRS / 2],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct VariableParams {
    dst: [f32; 4],
    target_size: [f32; 4],
    src: [f32; 4],
    tex: [f32; 4],
    band: [f32; 4],
    blur: [f32; 4],
    misc: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct CompositeParams {
    dst: [f32; 4],
    view: [f32; 4],
    src: [f32; 4],
    tex: [f32; 4],
    clip: [f32; 4],
    radii: [f32; 4],
    tint: [f32; 4],
    mask: [f32; 4],
    mask_alpha: [f32; 4],
    adjust: [f32; 4],
    mask2: [f32; 4],
    mask2_alpha: [f32; 4],
    overlay: [f32; 4],
}

struct OwnedTex {
    view: wgpu::TextureView,
    bind: wgpu::BindGroup,
    width: u32,
    height: u32,
    texture: wgpu::Texture,
}

pub(crate) struct Renderer {
    pipes: Pipelines,
    pool: Pool,
    arena: Arena,
    quad_buffer: Option<wgpu::Buffer>,
    images: Vec<Option<OwnedTex>>,
    root: Option<OwnedTex>,
    glyph_mask: OwnedTex,
    glyph_color: OwnedTex,
    blank: OwnedTex,
    present: Option<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    passes: Vec<Pass>,
    draws: Vec<Draw>,
    split_passes: bool,
    blur_quality: BlurQuality,
}

// the image, pool and memory calls are made by the image cache (05.7) and the window loop (05.8)
#[allow(dead_code)]
impl Renderer {
    pub fn new(gpu: &Gpu) -> Self {
        let pipes = Pipelines::new(gpu);
        // both glyph atlases start as 1x1 placeholders and grow to full size when a glyph is first uploaded
        let glyph_mask = owned_texture(
            gpu,
            &pipes,
            1,
            1,
            wgpu::TextureFormat::R8Unorm,
            wgpu::TextureUsages::COPY_DST,
        );
        let glyph_color = owned_texture(gpu, &pipes, 1, 1, LAYER_FORMAT, wgpu::TextureUsages::COPY_DST);
        let blank = owned_texture(gpu, &pipes, 1, 1, LAYER_FORMAT, wgpu::TextureUsages::COPY_DST);
        let info = gpu.adapter.get_info();
        // only amd metal drivers leak uncommitted passes, apple silicon shares ram and bloats when every pass submits alone
        let split_passes = info.backend == wgpu::Backend::Metal
            && (info.vendor == 0x1002 || info.name.contains("AMD") || info.name.contains("Radeon"));
        Self {
            arena: Arena::new(gpu),
            pipes,
            pool: Pool::default(),
            quad_buffer: None,
            images: Vec::new(),
            root: None,
            glyph_mask,
            glyph_color,
            blank,
            present: None,
            passes: Vec::new(),
            draws: Vec::new(),
            split_passes,
            blur_quality: BlurQuality::default(),
        }
    }

    pub fn set_blur_quality(&mut self, quality: BlurQuality) {
        self.blur_quality = quality;
    }

    // premultiplied rgba8 pixels already prepared off-thread, uploaded straight with no main-thread copy
    pub fn upload_image_premul(&mut self, gpu: &Gpu, width: u32, height: u32, premul_rgba: &[u8]) -> ImageId {
        let tex = owned_texture(
            gpu,
            &self.pipes,
            width,
            height,
            LAYER_FORMAT,
            wgpu::TextureUsages::COPY_DST,
        );
        write_pixels(gpu, &tex.texture, 0, 0, width, height, 4, premul_rgba);
        let slot = self.images.iter().position(Option::is_none).unwrap_or_else(|| {
            self.images.push(None);
            self.images.len() - 1
        });
        self.images[slot] = Some(tex);
        ImageId(slot as u32)
    }

    // updates an existing premultiplied rgba image in place, false when the size no longer matches
    pub fn update_image_premul(&mut self, gpu: &Gpu, id: ImageId, width: u32, height: u32, pixels: &[u8]) -> bool {
        let Some(Some(tex)) = self.images.get(id.0 as usize) else {
            return false;
        };
        if tex.width != width || tex.height != height {
            return false;
        }
        write_pixels(gpu, &tex.texture, 0, 0, width, height, 4, pixels);
        true
    }

    pub fn remove_image(&mut self, id: ImageId) {
        if let Some(slot) = self.images.get_mut(id.0 as usize) {
            if let Some(old) = slot.take() {
                old.texture.destroy();
            }
            while self.images.last().is_some_and(Option::is_none) {
                self.images.pop();
            }
        }
    }

    // sweeps expired offscreen textures even while no frames are drawing so idle windows give back vram
    pub fn sweep_idle(&mut self, gpu: &Gpu) -> bool {
        let freed = self.pool.sweep_idle();
        if freed {
            retire_metal_work(gpu, false);
        }
        freed
    }

    // releases transient blur and layer textures while unfocused without dropping the main window frame
    pub fn clear_pool(&mut self, gpu: &Gpu) {
        self.pool.clear();
        retire_metal_work(gpu, true);
    }

    // frees offscreen targets, glyph atlases and staging buffers while hidden so metal, dx12 and vulkan return ram right away
    // call alongside the text system's own trim so the glyph cache resets to match the shrunk placeholder atlases
    pub fn trim_background(&mut self, gpu: &Gpu) {
        self.pool.clear();
        if let Some(old) = self.root.take() {
            old.texture.destroy();
        }
        if let Some(old) = self.quad_buffer.take() {
            old.destroy();
        }
        if self.glyph_mask.width > 1 {
            let tiny = owned_texture(
                gpu,
                &self.pipes,
                1,
                1,
                wgpu::TextureFormat::R8Unorm,
                wgpu::TextureUsages::COPY_DST,
            );
            std::mem::replace(&mut self.glyph_mask, tiny).texture.destroy();
        }
        if self.glyph_color.width > 1 {
            let tiny = owned_texture(gpu, &self.pipes, 1, 1, LAYER_FORMAT, wgpu::TextureUsages::COPY_DST);
            std::mem::replace(&mut self.glyph_color, tiny).texture.destroy();
        }
        self.arena.trim_background();
        self.passes.clear();
        self.passes.shrink_to_fit();
        self.draws.clear();
        self.draws.shrink_to_fit();
        while self.images.last().is_some_and(Option::is_none) {
            self.images.pop();
        }
        self.images.shrink_to_fit();
        retire_metal_work(gpu, true);
    }

    // draws the scene into the frame picture, then into the window when one is given
    pub fn render(
        &mut self,
        gpu: &Gpu,
        scene: &mut Scene,
        text: &mut TextSystem,
        target: Option<(&wgpu::TextureView, wgpu::TextureFormat, wgpu::SurfaceColorSpace)>,
    ) {
        // drain metal autoreleased command encoders every frame on macos so driver resource managers never accumulate
        with_metal_pool(|| self.render_inner(gpu, scene, text, target));
    }

    fn render_inner(
        &mut self,
        gpu: &Gpu,
        scene: &mut Scene,
        text: &mut TextSystem,
        target: Option<(&wgpu::TextureView, wgpu::TextureFormat, wgpu::SurfaceColorSpace)>,
    ) {
        scene.finish();
        let s = scene.scale();
        let (width, height) = ((scene.width() * s).round() as u32, (scene.height() * s).round() as u32);
        self.ensure_root(gpu, width.max(1), height.max(1));
        self.flush_glyphs(gpu, text);
        self.upload_quads(gpu, scene);
        self.plan(gpu, scene);
        let present_params = target.map(|(_, format, color_space)| self.push_present(format, color_space));
        self.arena.upload(gpu, &self.pipes.params_layout);

        if self.split_passes {
            self.encode_and_submit_split(gpu);
            if let (Some((view, format, _)), Some(params)) = (target, present_params) {
                let mut encoder = gpu
                    .device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("present") });
                self.encode_present(gpu, &mut encoder, view, format, params);
                gpu.queue.submit([encoder.finish()]);
            }
        } else {
            let mut encoder = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame") });
            self.encode(&mut encoder);
            if let (Some((view, format, _)), Some(params)) = (target, present_params) {
                self.encode_present(gpu, &mut encoder, view, format, params);
            }
            gpu.queue.submit([encoder.finish()]);
        }
        self.pool.end_frame();
        text.end_frame();
    }

    // the last rendered frame as straight rgba8, for snapshots and pictures
    pub fn read_pixels(&self, gpu: &Gpu) -> Option<(u32, u32, Vec<u8>)> {
        let root = self.root.as_ref()?;
        let row = (root.width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (row * root.height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("readback"),
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &root.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(root.height),
                },
            },
            wgpu::Extent3d {
                width: root.width,
                height: root.height,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue.submit([encoder.finish()]);
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        gpu.device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        let data = slice.get_mapped_range().ok()?;
        let mut out = Vec::with_capacity((root.width * root.height * 4) as usize);
        for y in 0..root.height {
            let start = (y * row) as usize;
            for p in data[start..start + (root.width * 4) as usize].chunks(4) {
                let a = p[3] as f32 / 255.0;
                let un = |c: u8| {
                    if a > 0.0 {
                        (c as f32 / a).round().min(255.0) as u8
                    } else {
                        0
                    }
                };
                out.extend_from_slice(&[un(p[0]), un(p[1]), un(p[2]), p[3]]);
            }
        }
        drop(data);
        buffer.unmap();
        buffer.destroy();
        Some((root.width, root.height, out))
    }

    fn ensure_root(&mut self, gpu: &Gpu, width: u32, height: u32) {
        if self
            .root
            .as_ref()
            .is_some_and(|r| r.width == width && r.height == height)
        {
            return;
        }
        if let Some(old) = self.root.take() {
            old.texture.destroy();
        }
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
        self.root = Some(owned_texture(gpu, &self.pipes, width, height, LAYER_FORMAT, usage));
    }

    fn flush_glyphs(&mut self, gpu: &Gpu, text: &mut TextSystem) {
        let need_mask = text.uploads.iter().any(|u| !u.color);
        let need_color = text.uploads.iter().any(|u| u.color);
        let (mask_size, color_size) = (text.mask_size(), text.color_size());
        let mask_fmt = wgpu::TextureFormat::R8Unorm;
        // a cleared atlas starts over at full size if glyphs are coming, or shrinks back to its placeholder if not
        if std::mem::take(&mut text.clear_mask) || (need_mask && self.glyph_mask.width != mask_size) {
            let size = if need_mask { mask_size } else { 1 };
            let fresh = owned_texture(gpu, &self.pipes, size, size, mask_fmt, wgpu::TextureUsages::COPY_DST);
            std::mem::replace(&mut self.glyph_mask, fresh).texture.destroy();
        }
        if std::mem::take(&mut text.clear_color) || (need_color && self.glyph_color.width != color_size) {
            let size = if need_color { color_size } else { 1 };
            let fresh = owned_texture(
                gpu,
                &self.pipes,
                size,
                size,
                LAYER_FORMAT,
                wgpu::TextureUsages::COPY_DST,
            );
            std::mem::replace(&mut self.glyph_color, fresh).texture.destroy();
        }
        for u in text.uploads.drain(..) {
            let (tex, bpp) = if u.color {
                (&self.glyph_color.texture, 4)
            } else {
                (&self.glyph_mask.texture, 1)
            };
            write_pixels(gpu, tex, u.x, u.y, u.w, u.h, bpp, &u.data);
        }
    }

    fn upload_quads(&mut self, gpu: &Gpu, scene: &Scene) {
        let bytes: &[u8] = bytemuck::cast_slice(&scene.quads);
        if bytes.is_empty() {
            return;
        }
        if self.quad_buffer.as_ref().is_none_or(|b| b.size() < bytes.len() as u64) {
            if let Some(old) = self.quad_buffer.take() {
                old.destroy();
            }
            self.quad_buffer = Some(gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("quads"),
                size: (bytes.len() as u64).next_power_of_two().max(64 * 1024),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        if let Some(b) = &self.quad_buffer {
            gpu.queue.write_buffer(b, 0, bytes);
        }
    }

    // planning

    fn plan(&mut self, gpu: &Gpu, scene: &Scene) {
        self.passes.clear();
        self.draws.clear();
        self.arena.reset();
        let (w, h) = self
            .root
            .as_ref()
            .map(|r| (r.width as f32, r.height as f32))
            .unwrap_or((1.0, 1.0));
        let view = self.arena.push(&ViewParams {
            origin: [0.0, 0.0],
            size: [w, h],
        });
        let root = Surface {
            tex: Tex::Root,
            origin: [0.0, 0.0],
            size: [w, h],
            area: Rect::new(0.0, 0.0, w, h),
            view,
        };
        let bg = premul(scene.background);
        let clear = wgpu::Color {
            r: bg[0] as f64,
            g: bg[1] as f64,
            b: bg[2] as f64,
            a: bg[3] as f64,
        };
        self.passes.push(Pass {
            target: Tex::Root,
            clear: Some(clear),
            draws: 0..0,
        });

        let scale = scene.scale();
        let mut stack: Vec<(Option<Surface>, usize)> = Vec::new();
        for cmd in &scene.cmds {
            let active = match stack.last() {
                Some((s, _)) => *s,
                None => Some(root),
            };
            match cmd {
                Cmd::Quads { start, end, tex } => {
                    if let Some(top) = active {
                        let draw = Draw::Quads {
                            view: top.view,
                            tex: quad_tex(*tex),
                            range: *start..*end,
                        };
                        self.draw(top.tex, draw);
                    }
                }
                Cmd::PushLayer(i) => {
                    let surface = active.and_then(|top| self.open_layer(gpu, &scene.layers[*i], &top, scale));
                    stack.push((surface, *i));
                }
                Cmd::PopLayer => {
                    if let Some((Some(surface), i)) = stack.pop() {
                        let parent = stack.last().and_then(|(s, _)| *s).unwrap_or(root);
                        self.close_layer(gpu, &scene.layers[i], surface, &parent, scale);
                    }
                }
                Cmd::Backdrop(i) => {
                    if let Some(top) = active {
                        self.backdrop(gpu, &scene.backdrops[*i], &top, scale);
                    }
                }
            }
        }
    }

    fn draw(&mut self, target: Tex, draw: Draw) {
        let index = self.draws.len();
        self.draws.push(draw);
        if let Some(last) = self.passes.last_mut()
            && last.target == target
            && last.draws.end == index
        {
            last.draws.end = index + 1;
            return;
        }
        self.passes.push(Pass {
            target,
            clear: None,
            draws: index..index + 1,
        });
    }

    // a fresh pool texture, cleared, ready to draw into
    fn begin(&mut self, gpu: &Gpu, w: f32, h: f32) -> (Tex, [f32; 2]) {
        let i = self.pool.acquire(
            gpu,
            &self.pipes.texture_layout,
            &self.pipes.linear,
            w.ceil() as u32,
            h.ceil() as u32,
        );
        let t = &self.pool.items[i];
        let size = [t.width as f32, t.height as f32];
        self.passes.push(Pass {
            target: Tex::Pool(i),
            clear: Some(wgpu::Color::TRANSPARENT),
            draws: self.draws.len()..self.draws.len(),
        });
        (Tex::Pool(i), size)
    }

    fn release(&mut self, img: &Img) {
        if let (true, Tex::Pool(i)) = (img.owned, img.tex) {
            self.pool.release(i);
        }
    }

    fn open_layer(&mut self, gpu: &Gpu, layer: &Layer, parent: &Surface, scale: f32) -> Option<Surface> {
        let reach = layer_reach(layer, scale);
        let bounds = layer.bounds.scaled(scale);
        let clip = edges_rect(layer.clip);
        // intersect with both parent and active clip (plus blur reach) so scrolled/clipped layers skip offscreen pixels
        let visible = parent.area.intersect(&clip).outset(reach);
        let area = bounds.outset(reach).intersect(&visible).snapped_out();
        if area.is_empty() {
            return None;
        }
        let (tex, size) = self.begin(gpu, area.w, area.h);
        let view = self.arena.push(&ViewParams {
            origin: [area.x, area.y],
            size,
        });
        Some(Surface {
            tex,
            origin: [area.x, area.y],
            size,
            area,
            view,
        })
    }

    fn close_layer(&mut self, gpu: &Gpu, layer: &Layer, surface: Surface, parent: &Surface, scale: f32) {
        let mut img = Img {
            tex: surface.tex,
            size: surface.size,
            area: [0.0, 0.0, surface.area.w, surface.area.h],
            scene: surface.area,
            owned: true,
        };
        let bounds = layer.bounds.scaled(scale);
        if layer.blur > 0.5 {
            img = self.blur(gpu, img, layer.blur * scale, 0.0);
        }
        let glow = layer.glow.map(|g| (g, self.glow_image(gpu, &img, &g, scale)));

        let pivot = (bounds.x + bounds.w * 0.5, bounds.y + bounds.h * 0.5);
        let (s, t) = (layer.scale, (layer.translate.0 * scale, layer.translate.1 * scale));
        let place = |r: Rect| {
            Rect::new(
                (r.x - pivot.0) * s + pivot.0 + t.0,
                (r.y - pivot.1) * s + pivot.1 + t.1,
                r.w * s,
                r.h * s,
            )
        };
        let rounded = layer.radii.iter().any(|r| *r > 0.0);
        let clip = if rounded { place(bounds) } else { NO_CLIP };
        let radii = if rounded {
            layer.radii.map(|r| r * scale * s)
        } else {
            [0.0; 4]
        };
        let masks = layer.masks.map(|m| m.map(|m| scale_mask(m, scale)));
        let glow_dst = |g: &Glow, gimg: &Img| place(gimg.scene.translate(g.offset.0 * scale, g.offset.1 * scale));

        if let Some((g, gimg)) = &glow
            && matches!(g.mode, GlowMode::Under)
        {
            let look = Look {
                opacity: layer.opacity,
                tint: Some(premul(g.color)),
                gain: g.strength,
                masks,
                dither: true,
                ..Look::default()
            };
            self.composite(parent, gimg, glow_dst(g, gimg), &look);
        }
        let look = Look {
            clip,
            radii,
            opacity: layer.opacity,
            saturation: layer.saturation,
            brightness: layer.brightness,
            masks,
            ..Look::default()
        };
        self.composite(parent, &img, place(img.scene), &look);
        if let Some((g, gimg)) = &glow {
            let look = match g.mode {
                GlowMode::Under => None,
                GlowMode::Add => Some(Look {
                    opacity: layer.opacity,
                    tint: Some(premul(g.color)),
                    gain: g.strength,
                    masks,
                    add: true,
                    dither: true,
                    ..Look::default()
                }),
                GlowMode::Bloom { .. } => Some(Look {
                    opacity: layer.opacity * g.strength,
                    masks,
                    add: true,
                    dither: true,
                    ..Look::default()
                }),
            };
            if let Some(look) = look {
                self.composite(parent, gimg, glow_dst(g, gimg), &look);
            }
            self.release(gimg);
        }
        self.release(&img);
    }

    // the soft copy a glow is made of, blurred from the layer's finished picture without using it up
    fn glow_image(&mut self, gpu: &Gpu, img: &Img, glow: &Glow, scale: f32) -> Img {
        let source = Img { owned: false, ..*img };
        let threshold = match glow.mode {
            GlowMode::Bloom { threshold } => threshold.max(0.001),
            _ => 0.0,
        };
        let radius = (glow.radius * scale).max(1.0);
        self.blur(gpu, source, radius, threshold)
    }

    fn backdrop(&mut self, gpu: &Gpu, b: &Backdrop, surface: &Surface, scale: f32) {
        if b.opacity <= 0.001 {
            return;
        }
        match b.blur {
            BackdropBlur::Gaussian(radius) => {
                let shape = b.rect.scaled(scale);
                let r = radius * scale;
                let area = shape.outset(blur::reach(r)).intersect(&surface.area).snapped_out();
                if area.is_empty() {
                    return;
                }
                let src = surface_img(surface, area);
                // even with no blur it's copied, so the surface is never read while it's being drawn into
                let img = if r > 0.5 {
                    self.blur(gpu, src, r, 0.0)
                } else {
                    self.downsample(gpu, src, 1, 0.0)
                };
                let look = Look {
                    clip: shape.intersect(&edges_rect(b.clip)),
                    radii: b.radii.map(|r| r * scale),
                    opacity: b.opacity,
                    saturation: b.saturation,
                    brightness: b.brightness,
                    masks: [b.mask.map(|m| scale_mask(m, scale)), None],
                    overlay: b.tint.map(premul),
                    dither: true,
                    ..Look::default()
                };
                self.composite(surface, &img, img.scene, &look);
                self.release(&img);
            }
            BackdropBlur::Progressive { radius, toward, ramp } => {
                self.progressive(gpu, b, surface, scale, radius * scale, toward, ramp)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn progressive(
        &mut self,
        gpu: &Gpu,
        b: &Backdrop,
        surface: &Surface,
        scale: f32,
        radius: f32,
        toward: Edge,
        ramp: f32,
    ) {
        let shape = b.rect.scaled(scale).snapped_out();
        let across = matches!(toward, Edge::Left | Edge::Right);
        let grow_down = matches!(toward, Edge::Bottom | Edge::Right);
        let length = if across { shape.w } else { shape.h };
        if length <= 0.0 || shape.is_empty() {
            return;
        }
        // rounded the way the blur cache rounds, at the coarsest resolution the blur reaches
        let coarsest = self.blur_quality.finer(blur::glass_downscale(radius, false)) as f32;
        let max_radius = if radius > 0.5 {
            blur::quantize(radius / coarsest) * coarsest
        } else {
            0.0
        };
        let plan = BandPlan::new(length, max_radius, ramp, false, self.blur_quality);
        let masks = [b.mask.map(|m| scale_mask(m, scale)), None];
        let along = |a: f32, z: f32| {
            if across {
                Rect::from_edges(shape.x + a, shape.y, shape.x + z, shape.bottom())
            } else {
                Rect::from_edges(shape.x, shape.y + a, shape.right(), shape.y + z)
            }
        };

        // every band reads the untouched picture first, and k=1 skips a needless copy by running its horizontal pass straight off the surface
        let mut captures: [Option<(Rect, Img, bool)>; MAX_BANDS] = [None; MAX_BANDS];
        for (band, slot) in plan.bands[..plan.count].iter().zip(captures.iter_mut()) {
            let from = if grow_down {
                band.capture_start
            } else {
                length - band.capture_end
            }
            .round();
            let to = if grow_down {
                band.capture_end
            } else {
                length - band.capture_start
            };
            let capture = along(from, to).intersect(&surface.area).snapped_out();
            if capture.is_empty() {
                continue;
            }
            let src = surface_img(surface, capture);
            if band.k == 1 && band.pre_sigma <= 0.0 {
                let band_origin = [capture.x - shape.x, capture.y - shape.y];
                let shape_of = [
                    max_radius,
                    grow_down as u8 as f32,
                    across as u8 as f32,
                    ramp.clamp(0.01, 1.0),
                ];
                let band_rect = [band_origin[0], band_origin[1], shape.w, shape.h];
                let img = self.variable_pass(gpu, src, [1.0, 0.0], band_rect, shape_of, 0.0);
                *slot = Some((capture, img, true));
            } else {
                *slot = Some((capture, self.downsample(gpu, src, band.k, 0.0), false));
            }
        }

        for (band, slot) in plan.bands[..plan.count].iter().zip(captures) {
            let Some((capture, mut img, did_horiz)) = slot else {
                continue;
            };
            let k = band.k as f32;
            let shown_from = if grow_down { band.start } else { length - band.end };
            let shown_to = if grow_down { band.end } else { length - band.start };
            if band.pre_sigma > 0.0 {
                let kernel = blur::gaussian(band.pre_sigma);
                img = self.gauss_pass(gpu, img, &kernel, [1.0, 0.0]);
                img = self.gauss_pass(gpu, img, &kernel, [0.0, 1.0]);
            }
            let band_rect = [
                (capture.x - shape.x) / k,
                (capture.y - shape.y) / k,
                shape.w / k,
                shape.h / k,
            ];
            let shape_of = [
                max_radius / k,
                grow_down as u8 as f32,
                across as u8 as f32,
                ramp.clamp(0.01, 1.0),
            ];
            if !did_horiz {
                img = self.variable_pass(gpu, img, [1.0, 0.0], band_rect, shape_of, band.pre_sigma);
            }
            img = self.variable_pass(gpu, img, [0.0, 1.0], band_rect, shape_of, band.pre_sigma);
            let look = Look {
                clip: along(shown_from, shown_to).intersect(&edges_rect(b.clip)),
                opacity: b.opacity,
                saturation: b.saturation,
                brightness: b.brightness,
                masks,
                overlay: b.tint.map(premul),
                dither: true,
                ..Look::default()
            };
            self.composite(surface, &img, img.scene, &look);
            self.release(&img);
        }
    }

    // a full gaussian, shrink to the right resolution (thresholding for bloom on the way), then across and down
    fn blur(&mut self, gpu: &Gpu, src: Img, radius: f32, threshold: f32) -> Img {
        let sigma = blur::sigma_for(radius);
        let extra = ((blur::downscale_for(radius, self.blur_quality) as f32 / src.k())
            .round()
            .max(1.0) as u32)
            .next_power_of_two();
        let mut img = src;
        let mut downsampled = false;
        let first = extra.min(8);
        if first > 1 || threshold > 0.0 {
            img = self.downsample(gpu, img, first, threshold);
            downsampled = first > 1;
        }
        let mut left = extra / first;
        while left > 1 {
            let f = left.min(8);
            img = self.downsample(gpu, img, f, 0.0);
            left /= f;
        }
        let ks = blur::kernel_sigma(sigma, img.k(), downsampled);
        if ks < 0.3 {
            return img;
        }
        let kernel = blur::gaussian(ks);
        img = self.gauss_pass(gpu, img, &kernel, [1.0, 0.0]);
        self.gauss_pass(gpu, img, &kernel, [0.0, 1.0])
    }

    fn downsample(&mut self, gpu: &Gpu, img: Img, factor: u32, threshold: f32) -> Img {
        let f = factor.max(1) as f32;
        let (w, h) = ((img.width() / f).ceil().max(1.0), (img.height() / f).ceil().max(1.0));
        let (tex, size) = self.begin(gpu, w, h);
        let params = BlurParams {
            dst: [0.0, 0.0, w, h],
            target_size: [size[0], size[1], 0.0, 0.0],
            src: img.area,
            map: [f, f, img.area[0], img.area[1]],
            tex: [img.size[0], img.size[1], 0.0, 0.0],
            misc: [0.0, 0.0, threshold, BLOOM_KNEE],
            kernel: [[0.0; 4]; MAX_PAIRS / 2],
        };
        let params = self.arena.push(&params);
        self.draw(
            tex,
            Draw::Fx {
                pipe: Fx::Down,
                params,
                src: img.tex,
            },
        );
        self.release(&img);
        let scene = Rect::new(
            img.scene.x,
            img.scene.y,
            img.scene.w * (w * f) / img.width().max(1.0),
            img.scene.h * (h * f) / img.height().max(1.0),
        );
        Img {
            tex,
            size,
            area: [0.0, 0.0, w, h],
            scene,
            owned: true,
        }
    }

    fn gauss_pass(&mut self, gpu: &Gpu, img: Img, kernel: &blur::Kernel, dir: [f32; 2]) -> Img {
        let (w, h) = (img.width(), img.height());
        let (tex, size) = self.begin(gpu, w, h);
        let mut packed = [[0.0f32; 4]; MAX_PAIRS / 2];
        for (i, pair) in kernel.pairs[..kernel.count].iter().enumerate() {
            packed[i / 2][(i % 2) * 2] = pair[0];
            packed[i / 2][(i % 2) * 2 + 1] = pair[1];
        }
        let params = BlurParams {
            dst: [0.0, 0.0, w, h],
            target_size: [size[0], size[1], 0.0, 0.0],
            src: img.area,
            map: [1.0, 1.0, img.area[0], img.area[1]],
            tex: [img.size[0], img.size[1], dir[0], dir[1]],
            misc: [kernel.count as f32, kernel.center, 0.0, 0.0],
            kernel: packed,
        };
        let params = self.arena.push(&params);
        self.draw(
            tex,
            Draw::Fx {
                pipe: Fx::Gauss,
                params,
                src: img.tex,
            },
        );
        self.release(&img);
        Img {
            tex,
            size,
            area: [0.0, 0.0, w, h],
            scene: img.scene,
            owned: true,
        }
    }

    fn variable_pass(
        &mut self,
        gpu: &Gpu,
        img: Img,
        dir: [f32; 2],
        band: [f32; 4],
        shape: [f32; 4],
        pre_sigma: f32,
    ) -> Img {
        let (w, h) = (img.width(), img.height());
        let (tex, size) = self.begin(gpu, w, h);
        let params = VariableParams {
            dst: [0.0, 0.0, w, h],
            target_size: [size[0], size[1], 0.0, 0.0],
            src: img.area,
            tex: [img.size[0], img.size[1], dir[0], dir[1]],
            band,
            blur: shape,
            misc: [pre_sigma, 0.0, 0.0, 0.0],
        };
        let params = self.arena.push(&params);
        self.draw(
            tex,
            Draw::Fx {
                pipe: Fx::Variable,
                params,
                src: img.tex,
            },
        );
        self.release(&img);
        Img {
            tex,
            size,
            area: [0.0, 0.0, w, h],
            scene: img.scene,
            owned: true,
        }
    }

    fn composite(&mut self, target: &Surface, img: &Img, dst: Rect, look: &Look) {
        let mask = |m: Option<Mask>| match m {
            Some(m) => (
                [m.from.0, m.from.1, m.to.0, m.to.1],
                [m.alpha_from, m.alpha_to, 1.0, m.eased as u8 as f32],
            ),
            None => ([0.0; 4], [1.0, 1.0, 0.0, 0.0]),
        };
        let (mask1, mask1_alpha) = mask(look.masks[0]);
        let (mask2, mask2_alpha) = mask(look.masks[1]);
        let gain = if look.tint.is_some() { look.gain.max(0.001) } else { 0.0 };
        let params = CompositeParams {
            dst: xywh(dst),
            view: [target.origin[0], target.origin[1], target.size[0], target.size[1]],
            src: img.area,
            tex: [img.size[0], img.size[1], look.opacity, gain],
            clip: edges(look.clip),
            radii: look.radii,
            tint: look.tint.unwrap_or([0.0; 4]),
            mask: mask1,
            mask_alpha: mask1_alpha,
            adjust: [look.saturation, look.brightness, 0.0, look.dither as u8 as f32],
            mask2,
            mask2_alpha,
            overlay: look.overlay.unwrap_or([0.0; 4]),
        };
        let params = self.arena.push(&params);
        let pipe = if look.add { Fx::CompositeAdd } else { Fx::Composite };
        self.draw(
            target.tex,
            Draw::Fx {
                pipe,
                params,
                src: img.tex,
            },
        );
    }

    fn push_present(&mut self, format: wgpu::TextureFormat, color_space: wgpu::SurfaceColorSpace) -> u32 {
        let (w, h) = self
            .root
            .as_ref()
            .map(|r| (r.width as f32, r.height as f32))
            .unwrap_or((1.0, 1.0));
        let params = CompositeParams {
            dst: [0.0, 0.0, w, h],
            view: [0.0, 0.0, w, h],
            src: [0.0, 0.0, w, h],
            tex: [w, h, 1.0, 0.0],
            clip: edges(NO_CLIP),
            radii: [0.0; 4],
            tint: [0.0; 4],
            mask: [0.0; 4],
            mask_alpha: [1.0, 1.0, 0.0, 0.0],
            // convert to linear only when the surface applies srgb encoding or expects linear scrgb
            adjust: [1.0, 1.0, present_needs_linear(format, color_space) as u8 as f32, 0.0],
            mask2: [0.0; 4],
            mask2_alpha: [1.0, 1.0, 0.0, 0.0],
            overlay: [0.0; 4],
        };
        self.arena.push(&params)
    }

    // encoding

    fn encode(&self, encoder: &mut wgpu::CommandEncoder) {
        let Some(params_bind) = &self.arena.bind else {
            return;
        };
        for group in &self.order() {
            self.encode_group(encoder, params_bind, group);
        }
    }

    // submits each metal render pass right after encoding so uncommitted command buffers never pile up in the driver
    fn encode_and_submit_split(&self, gpu: &Gpu) {
        let Some(params_bind) = &self.arena.bind else {
            return;
        };
        for group in &self.order() {
            with_metal_pool(|| {
                let mut encoder = gpu
                    .device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
                self.encode_group(&mut encoder, params_bind, group);
                gpu.queue.submit([encoder.finish()]);
            });
        }
    }

    fn encode_group(&self, encoder: &mut wgpu::CommandEncoder, params_bind: &wgpu::BindGroup, group: &[usize]) {
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum ActivePipe {
            Quad,
            Fx(Fx),
        }

        let pass = &self.passes[group[0]];
        let load = match pass.clear {
            Some(c) => wgpu::LoadOp::Clear(c),
            None => wgpu::LoadOp::Load,
        };
        let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: self.view_of(pass.target),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let mut active_pipe: Option<ActivePipe> = None;
        let mut vb_bound = false;
        for index in group.iter().flat_map(|&p| self.passes[p].draws.clone()) {
            match &self.draws[index] {
                Draw::Quads { view, tex, range } => {
                    let Some(quads) = &self.quad_buffer else {
                        continue;
                    };
                    if active_pipe != Some(ActivePipe::Quad) {
                        rp.set_pipeline(&self.pipes.quad);
                        active_pipe = Some(ActivePipe::Quad);
                    }
                    if !vb_bound {
                        rp.set_vertex_buffer(0, quads.slice(..));
                        vb_bound = true;
                    }
                    rp.set_bind_group(0, params_bind, &[*view]);
                    rp.set_bind_group(1, self.bind_of(*tex), &[]);
                    rp.draw(0..4, range.clone());
                }
                Draw::Fx { pipe, params, src } => {
                    if active_pipe != Some(ActivePipe::Fx(*pipe)) {
                        let pipeline = match pipe {
                            Fx::Down => &self.pipes.down,
                            Fx::Gauss => &self.pipes.gauss,
                            Fx::Variable => &self.pipes.variable,
                            Fx::Composite => &self.pipes.composite,
                            Fx::CompositeAdd => &self.pipes.composite_add,
                        };
                        rp.set_pipeline(pipeline);
                        active_pipe = Some(ActivePipe::Fx(*pipe));
                    }
                    rp.set_bind_group(0, params_bind, &[*params]);
                    rp.set_bind_group(1, self.bind_of(*src), &[]);
                    rp.draw(0..4, 0..1);
                }
            }
        }
    }

    // what each pass draws into and reads, handed to the scheduler so independent work can move and frame passes can merge
    fn order(&self) -> Vec<Vec<usize>> {
        let info: Vec<PassInfo<Tex>> = self
            .passes
            .iter()
            .map(|p| {
                let reads = self.draws[p.draws.clone()]
                    .iter()
                    .map(|d| match d {
                        Draw::Quads { tex, .. } => *tex,
                        Draw::Fx { src, .. } => *src,
                    })
                    .filter(|t| matches!(t, Tex::Root | Tex::Pool(_)))
                    .collect();
                PassInfo {
                    target: p.target,
                    clears: p.clear.is_some(),
                    reads,
                }
            })
            .collect();
        schedule(&info, |t| t == Tex::Root)
    }

    fn encode_present(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        params: u32,
    ) {
        if self.present.as_ref().is_none_or(|(f, _)| *f != format) {
            self.present = Some((format, self.pipes.present_pipeline(gpu, format)));
        }
        let (Some((_, pipeline)), Some(params_bind), Some(root)) = (&self.present, &self.arena.bind, &self.root) else {
            return;
        };
        let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("present"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        rp.set_pipeline(pipeline);
        rp.set_bind_group(0, params_bind, &[params]);
        rp.set_bind_group(1, &root.bind, &[]);
        rp.draw(0..4, 0..1);
    }

    fn owned_of(&self, t: Tex) -> &OwnedTex {
        match t {
            Tex::Root => self.root.as_ref().unwrap_or(&self.blank),
            Tex::Image(id) => self
                .images
                .get(id.0 as usize)
                .and_then(Option::as_ref)
                .unwrap_or(&self.blank),
            Tex::GlyphMask => &self.glyph_mask,
            Tex::GlyphColor => &self.glyph_color,
            Tex::Blank | Tex::Pool(_) => &self.blank,
        }
    }

    fn view_of(&self, t: Tex) -> &wgpu::TextureView {
        match t {
            Tex::Pool(i) => &self.pool.items[i].view,
            _ => &self.owned_of(t).view,
        }
    }

    fn bind_of(&self, t: Tex) -> &wgpu::BindGroup {
        match t {
            Tex::Pool(i) => &self.pool.items[i].bind,
            _ => &self.owned_of(t).bind,
        }
    }
}

fn premul(c: super::Color) -> [f32; 4] {
    [c.r * c.a, c.g * c.a, c.b * c.a, c.a]
}

fn edges(r: Rect) -> [f32; 4] {
    [r.x, r.y, r.right(), r.bottom()]
}

fn xywh(r: Rect) -> [f32; 4] {
    [r.x, r.y, r.w, r.h]
}

// a clip the way the scene keeps it, edges in physical pixels, back as a rect
fn edges_rect(e: [f32; 4]) -> Rect {
    Rect::from_edges(e[0], e[1], e[2], e[3])
}

fn quad_tex(t: QuadTex) -> Tex {
    match t {
        QuadTex::None => Tex::Blank,
        QuadTex::Image(id) => Tex::Image(id),
        QuadTex::GlyphMask => Tex::GlyphMask,
        QuadTex::GlyphColor => Tex::GlyphColor,
    }
}

// a part of a surface (in scene pixels) as a picture that can be read, but never released, since the surface owns it
fn surface_img(surface: &Surface, area: Rect) -> Img {
    let (ox, oy) = (surface.origin[0], surface.origin[1]);
    Img {
        tex: surface.tex,
        size: surface.size,
        area: [area.x - ox, area.y - oy, area.right() - ox, area.bottom() - oy],
        scene: area,
        owned: false,
    }
}

// how far a layer's effects reach past its bounds, so its texture has room for the blur and glow to fade out
fn layer_reach(layer: &Layer, scale: f32) -> f32 {
    let blur = blur::reach(layer.blur * scale);
    let glow = layer
        .glow
        .map(|g| blur::reach(g.radius * scale) + g.offset.0.abs().max(g.offset.1.abs()) * scale)
        .unwrap_or(0.0);
    blur + glow + 1.0
}

fn scale_mask(m: Mask, scale: f32) -> Mask {
    Mask {
        from: (m.from.0 * scale, m.from.1 * scale),
        to: (m.to.0 * scale, m.to.1 * scale),
        ..m
    }
}

fn owned_texture(
    gpu: &Gpu,
    pipes: &Pipelines,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    extra: wgpu::TextureUsages,
) -> OwnedTex {
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | extra,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let bind = texture_bind(gpu, &pipes.texture_layout, &pipes.linear, &view);
    OwnedTex {
        view,
        bind,
        width,
        height,
        texture,
    }
}

#[cfg(target_os = "macos")]
fn with_metal_pool<R>(f: impl FnOnce() -> R) -> R {
    objc2::rc::autoreleasepool(|_| f())
}

#[cfg(not(target_os = "macos"))]
fn with_metal_pool<R>(f: impl FnOnce() -> R) -> R {
    f()
}

// wgpu-hal's metal backend retains every submitted MTLCommandBuffer (and every texture it touched) until queue.submit()
// runs signal_fence.maintain(); submitting an empty encoder after polling frees destroyed textures back to unified ram immediately
fn retire_metal_work(gpu: &Gpu, wait: bool) {
    with_metal_pool(|| {
        let mode = if wait {
            wgpu::PollType::wait_indefinitely()
        } else {
            wgpu::PollType::Poll
        };
        let _ = gpu.device.poll(mode.clone());
        #[cfg(target_os = "macos")]
        {
            let enc = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("retire") });
            gpu.queue.submit([enc.finish()]);
            let _ = gpu.device.poll(mode);
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn write_pixels(gpu: &Gpu, texture: &wgpu::Texture, x: u32, y: u32, w: u32, h: u32, bpp: u32, data: &[u8]) {
    gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x, y, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * bpp),
            rows_per_image: Some(h),
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
}

// srgb views and linear scrgb surfaces both expect linear light from our already srgb root texture
pub(crate) fn present_needs_linear(format: wgpu::TextureFormat, color_space: wgpu::SurfaceColorSpace) -> bool {
    format.is_srgb()
        || color_space == wgpu::SurfaceColorSpace::ExtendedSrgbLinear
        || (color_space == wgpu::SurfaceColorSpace::Auto && format == wgpu::TextureFormat::Rgba16Float)
}
