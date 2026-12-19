// Adapted from Mochy Desktop (https://github.com/ryukeicii/Mochy-Desktop), GPL-3.0.
// every flat thing on screen, rounded rects, borders, gradients, images and glyphs, one instanced quad each so draw order holds

struct View {
    origin: vec2<f32>,
    size: vec2<f32>,
};

@group(0) @binding(0) var<uniform> view: View;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct Quad {
    @location(0) rect: vec4<f32>,
    @location(1) radii: vec4<f32>,
    @location(2) color: vec4<f32>,
    @location(3) color2: vec4<f32>,
    @location(4) grad: vec4<f32>,
    @location(5) uv: vec4<f32>,
    @location(6) clip: vec4<f32>,
    @location(7) params: vec4<f32>,
};

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) p: vec2<f32>,
    @location(1) @interpolate(flat) rect: vec4<f32>,
    @location(2) @interpolate(flat) radii: vec4<f32>,
    @location(3) @interpolate(flat) color: vec4<f32>,
    @location(4) @interpolate(flat) color2: vec4<f32>,
    @location(5) @interpolate(flat) grad: vec4<f32>,
    @location(6) @interpolate(flat) uv: vec4<f32>,
    @location(7) @interpolate(flat) clip: vec4<f32>,
    @location(8) @interpolate(flat) params: vec4<f32>,
};

const KIND_SOLID: f32 = 0.0;
const KIND_LINEAR: f32 = 1.0;
const KIND_RADIAL: f32 = 2.0;
const KIND_RADIAL_EASED: f32 = 3.0;
const KIND_IMAGE: f32 = 4.0;
const KIND_GLYPH: f32 = 5.0;
const KIND_COLOR_GLYPH: f32 = 6.0;
// a glyph whose colour runs from color to color2 across grad, the lyrics' karaoke sweep
const KIND_GLYPH_SWEEP: f32 = 7.0;
// an image faded in along up to two ramps (grad and color2 each hold a from and a to point), the hero's haze and wipe without a layer
const KIND_IMAGE_RAMP: f32 = 8.0;
// a css box-shadow: params.w is its sigma and uv holds the rect that casts it, the quad itself is that rect grown by 3 sigma
const KIND_SHADOW: f32 = 9.0;
// a ring segment with round caps: grad is from turn, to turn, full circle flag; params.y is the stroke width
const KIND_ARC: f32 = 10.0;
// the colour wheel of the custom-colour dot, clipped to the circle in the quad
const KIND_HUE: f32 = 11.0;
const TAU: f32 = 6.28318530718;

@vertex
fn vs(@builtin(vertex_index) vi: u32, q: Quad) -> VOut {
    let corner = vec2<f32>(f32(vi & 1u), f32(vi >> 1u));
    let kind = q.params.x;
    let rounded = max(max(q.radii.x, q.radii.y), max(q.radii.z, q.radii.w)) > 0.0;
    let needs_sdf = rounded || q.params.y > 0.0 || q.params.w > 0.0;
    // only shapes with soft edges or rounded corners need padding, plain rects and glyphs stay tight
    let edge = kind == KIND_ARC || kind == KIND_HUE;
    let pad = select(0.0, 1.0 + q.params.w, (kind < KIND_IMAGE && needs_sdf) || (kind == KIND_IMAGE && rounded) || edge);
    var lo = max(q.rect.xy - vec2(pad), q.clip.xy);
    var hi = min(q.rect.xy + q.rect.zw + vec2(pad), q.clip.zw);
    hi = max(hi, lo);
    let p = mix(lo, hi, corner);
    var out: VOut;
    out.pos = vec4<f32>((p - view.origin) / view.size * vec2(2.0, -2.0) + vec2(-1.0, 1.0), 0.0, 1.0);
    out.p = p;
    out.rect = q.rect;
    out.radii = q.radii;
    out.color = q.color;
    out.color2 = q.color2;
    out.grad = q.grad;
    out.uv = q.uv;
    out.clip = q.clip;
    out.params = q.params;
    return out;
}

// distance to a box with its own radius per corner (tl, tr, br, bl), y grows down
fn sd_round_box(p: vec2<f32>, half: vec2<f32>, r4: vec4<f32>) -> f32 {
    let side = select(r4.xw, r4.yz, p.x > 0.0);
    let r = min(select(side.x, side.y, p.y > 0.0), min(half.x, half.y));
    let q = abs(p) - half + vec2(r);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2(0.0))) - r;
}

// 0 at a ramp's from point and 1 at its to point, eased, and a ramp with both points together isn't there
fn ramp(p: vec2<f32>, g: vec4<f32>) -> f32 {
    let d = g.zw - g.xy;
    let dd = dot(d, d);
    if (dd < 1e-3) {
        return 1.0;
    }
    let t = clamp(dot(p - g.xy, d) / dd, 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

// interleaved gradient noise, smoother than a sin hash and it skips a sin() per pixel
fn dither(p: vec2<f32>) -> f32 {
    let n = fract(52.9829189 * fract(dot(p, vec2(0.06711056, 0.00583715))));
    return (n - 0.5) / 255.0;
}

// Evan Wallace's fast rounded rectangle shadows: an erf approximation of a gaussian, integrated along x per row and summed over y
fn erf2(x: vec2<f32>) -> vec2<f32> {
    let s = sign(x);
    let a = abs(x);
    var y = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    y = y * y;
    return s - s / (y * y);
}

fn gauss(x: f32, sigma: f32) -> f32 {
    return exp(-(x * x) / (2.0 * sigma * sigma)) / (2.5066283 * sigma);
}

fn shadow_row(x: f32, y: f32, sigma: f32, corner: f32, half: vec2<f32>) -> f32 {
    let delta = min(half.y - corner - abs(y), 0.0);
    let curved = half.x - corner + sqrt(max(0.0, corner * corner - delta * delta));
    let integral = 0.5 + 0.5 * erf2((x + vec2(-curved, curved)) * (0.70710678 / sigma));
    return integral.y - integral.x;
}

fn rounded_shadow(shape: vec4<f32>, r4: vec4<f32>, point: vec2<f32>, sigma: f32) -> f32 {
    let half = shape.zw * 0.5;
    let p = point - (shape.xy + half);
    let side = select(r4.xw, r4.yz, p.x > 0.0);
    let corner = min(select(side.x, side.y, p.y > 0.0), min(half.x, half.y));
    let low = p.y - half.y;
    let high = p.y + half.y;
    let start = clamp(-3.0 * sigma, low, high);
    let end = clamp(3.0 * sigma, low, high);
    let step = (end - start) / 4.0;
    var y = start + step * 0.5;
    var value = 0.0;
    for (var i = 0; i < 4; i++) {
        value += shadow_row(p.x, p.y - y, sigma, corner, half) * gauss(y, sigma) * step;
        y += step;
    }
    return value;
}

// 0 at 12 o'clock, growing clockwise, in turns
fn turn_of(d: vec2<f32>) -> f32 {
    return atan2(d.x, -d.y) / TAU;
}

fn on_ring(turn: f32, r: f32) -> vec2<f32> {
    return r * vec2(sin(turn * TAU), -cos(turn * TAU));
}

fn hue_color(t: f32) -> vec3<f32> {
    var wheel = array<vec3<f32>, 7>(
        vec3(1.0, 0.2667, 0.2667),
        vec3(1.0, 0.8667, 0.2),
        vec3(0.2667, 0.9333, 0.4),
        vec3(0.2, 0.8667, 0.9333),
        vec3(0.2667, 0.4, 1.0),
        vec3(0.9333, 0.2667, 0.9333),
        vec3(1.0, 0.2667, 0.2667),
    );
    let x = clamp(t, 0.0, 1.0) * 6.0;
    let i = min(u32(floor(x)), 5u);
    return mix(wheel[i], wheel[i + 1u], x - f32(i));
}

@fragment
fn fs(in: VOut) -> @location(0) vec4<f32> {
    let kind = in.params.x;
    let border = in.params.y;
    let feather = in.params.w;
    let local = (in.p - in.rect.xy) / max(in.rect.zw, vec2(1e-4));

    var color = in.color;
    if (kind == KIND_LINEAR) {
        let d = in.grad.zw - in.grad.xy;
        let t = clamp(dot(in.p - in.grad.xy, d) / max(dot(d, d), 1e-4), 0.0, 1.0);
        color = mix(in.color, in.color2, t) + vec4(dither(in.p));
    } else if (kind == KIND_RADIAL || kind == KIND_RADIAL_EASED) {
        var t = clamp(length((in.p - in.grad.xy) / max(in.grad.zw, vec2(1e-4))), 0.0, 1.0);
        if (kind == KIND_RADIAL_EASED) {
            // the falloff home's top glow uses, so the wash never ends on a visible line
            let rest = 1.0 - t;
            t = 1.0 - rest * rest * (3.0 - 2.0 * rest);
        }
        color = mix(in.color, in.color2, t) + vec4(dither(in.p));
    } else if (kind == KIND_IMAGE || kind == KIND_COLOR_GLYPH) {
        let uv = mix(in.uv.xy, in.uv.zw, clamp(local, vec2(0.0), vec2(1.0)));
        color = textureSampleLevel(tex, samp, uv, 0.0) * in.color.a;
    } else if (kind == KIND_GLYPH) {
        let uv = mix(in.uv.xy, in.uv.zw, clamp(local, vec2(0.0), vec2(1.0)));
        color = in.color * textureSampleLevel(tex, samp, uv, 0.0).r;
    } else if (kind == KIND_IMAGE_RAMP) {
        let uv = mix(in.uv.xy, in.uv.zw, clamp(local, vec2(0.0), vec2(1.0)));
        color = textureSampleLevel(tex, samp, uv, 0.0) * in.color.a * ramp(in.p, in.grad) * ramp(in.p, in.color2);
    } else if (kind == KIND_GLYPH_SWEEP) {
        let uv = mix(in.uv.xy, in.uv.zw, clamp(local, vec2(0.0), vec2(1.0)));
        let d = in.grad.zw - in.grad.xy;
        let t = clamp(dot(in.p - in.grad.xy, d) / max(dot(d, d), 1e-4), 0.0, 1.0);
        color = mix(in.color, in.color2, t) * textureSampleLevel(tex, samp, uv, 0.0).r;
    }

    var coverage = 1.0;
    var shaped = true;
    if (kind == KIND_SHADOW) {
        shaped = false;
        coverage = clamp(rounded_shadow(in.uv, in.radii, in.p, max(feather, 1e-3)), 0.0, 1.0);
    } else if (kind == KIND_ARC) {
        shaped = false;
        let center = in.rect.xy + in.rect.zw * 0.5;
        let d = in.p - center;
        let ring_r = in.rect.z * 0.5 - border * 0.5;
        var dist = abs(length(d) - ring_r);
        if (in.grad.z < 0.5) {
            let mid = (in.grad.x + in.grad.y) * 0.5;
            let half_turns = (in.grad.y - in.grad.x) * 0.5;
            let off = fract(turn_of(d) - mid + 0.5) - 0.5;
            if (abs(off) > half_turns) {
                dist = min(length(d - on_ring(in.grad.x, ring_r)), length(d - on_ring(in.grad.y, ring_r)));
            }
        }
        coverage = clamp(0.5 - (dist - border * 0.5), 0.0, 1.0);
    } else if (kind == KIND_HUE) {
        shaped = false;
        let center = in.rect.xy + in.rect.zw * 0.5;
        let d = in.p - center;
        let t = fract(turn_of(d));
        color = vec4(hue_color(t), 1.0) * in.color.a;
        coverage = clamp(0.5 - (length(d) - min(in.rect.z, in.rect.w) * 0.5), 0.0, 1.0);
    }
    let rounded = max(max(in.radii.x, in.radii.y), max(in.radii.z, in.radii.w)) > 0.0;
    if (shaped && (rounded || (kind < KIND_IMAGE && (border > 0.0 || feather > 0.0)))) {
        let center = in.rect.xy + in.rect.zw * 0.5;
        var d = sd_round_box(in.p - center, in.rect.zw * 0.5, in.radii);
        if (border > 0.0) {
            d = abs(d + border * 0.5) - border * 0.5;
        }
        if (feather > 0.0) {
            coverage = 1.0 - smoothstep(-feather, feather, d);
        } else {
            coverage = clamp(0.5 - d, 0.0, 1.0);
        }
    }

    // rectangular clips are already clamped in the vertex shader, so only rounded clips need an sdf
    if (in.params.z > 0.0) {
        let clip_center = (in.clip.xy + in.clip.zw) * 0.5;
        let clip_half = (in.clip.zw - in.clip.xy) * 0.5;
        let dc = sd_round_box(in.p - clip_center, clip_half, vec4(in.params.z));
        coverage *= clamp(0.5 - dc, 0.0, 1.0);
    }

    return clamp(color, vec4(0.0), vec4(1.0)) * coverage;
}
