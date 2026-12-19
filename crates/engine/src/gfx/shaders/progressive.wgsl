// Adapted from Mochy Desktop (https://github.com/ryukeicii/Mochy-Desktop), GPL-3.0.
// the phone's variable blur, one separable pass whose radius grows along the box (max * t^2), and taps past the picture get no weight

// taps a side, up to 3.0 px apart with bilinear reads filling the gaps, and past 48 px of sigma the band leans on a pre-blur
const MAX_TAPS: i32 = 48;
const TAP_SPACING: f32 = 3.0;

struct Params {
    dst: vec4<f32>,
    target_size: vec4<f32>,
    // the band picture inside its texture, x0 y0 x1 y1
    src: vec4<f32>,
    // texture size, then the pass direction
    tex: vec4<f32>,
    // the band's place in the whole blur (band pixels), then the whole blur's size (band pixels)
    band: vec4<f32>,
    // max radius (band pixels), grow down, across, ramp
    blur: vec4<f32>,
    // blur already in the picture (pre sigma)
    misc: vec4<f32>,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) p: vec2<f32>,
};

@vertex
fn vs(@builtin(vertex_index) vi: u32) -> VOut {
    let corner = vec2<f32>(f32(vi & 1u), f32(vi >> 1u));
    let p = params.dst.xy + params.dst.zw * corner;
    var out: VOut;
    out.pos = vec4<f32>(p / params.target_size.xy * vec2(2.0, -2.0) + vec2(-1.0, 1.0), 0.0, 1.0);
    out.p = p;
    return out;
}

fn fetch(q: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(tex, samp, (q + params.src.xy) / params.tex.xy, 0.0);
}

@fragment
fn fs(in: VOut) -> @location(0) vec4<f32> {
    let p = in.p - params.dst.xy;
    let size = params.src.zw - params.src.xy;
    let g = (p + params.band.xy) / params.band.zw;
    var along = clamp(mix(g.y, g.x, params.blur.z), 0.0, 1.0);
    if (params.blur.y < 0.5) {
        along = 1.0 - along;
    }
    let t = clamp(along / params.blur.w, 0.0, 1.0);
    let r = params.blur.x * t * t;
    let sigma = 0.57735 * r + 0.5;
    let pre = params.misc.x;
    let rest = sigma * sigma - pre * pre;
    if (r < 0.5 || rest < 0.25) {
        return fetch(p);
    }
    // incremental gaussian recurrence computes exact weights with two multiplies per tap instead of exp() in the loop
    let sigma_rest = sqrt(rest);
    let n = clamp(i32(ceil(3.0 * sigma_rest / TAP_SPACING)), 1, MAX_TAPS);
    let step_px = 3.0 * sigma_rest / f32(n);
    let step_sq_falloff = (step_px * step_px) / (2.0 * sigma_rest * sigma_rest);
    let decay = exp(-2.0 * step_sq_falloff);
    var step_mul = exp(-step_sq_falloff);
    var g_w = 1.0;
    let delta = params.tex.zw * step_px;
    var q1 = p;
    var q2 = p;
    var sum = fetch(p);
    var total = 1.0;
    for (var i = 1; i <= n; i++) {
        g_w *= step_mul;
        step_mul *= decay;
        q1 += delta;
        q2 -= delta;
        let in1 = step(0.0, q1.x) * step(q1.x, size.x) * step(0.0, q1.y) * step(q1.y, size.y);
        let in2 = step(0.0, q2.x) * step(q2.x, size.x) * step(0.0, q2.y) * step(q2.y, size.y);
        let w1 = g_w * in1;
        let w2 = g_w * in2;
        sum += fetch(q1) * w1 + fetch(q2) * w2;
        total += w1 + w2;
    }
    return sum / max(total, 0.0001);
}
