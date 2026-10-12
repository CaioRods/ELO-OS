// ELO UI — Liquid Glass compositor.
// Inputs: wallpaper (full res), wallpaper at 1/4 res (blur source), UI layer.
//
// Two kinds of panels:
//   base panels (cards, dock): glass over the wallpaper, below the UI layer
//   overlay panels (a lifted slider knob): clear glass over everything, it lenses
//     the finished scene below it (wallpaper + panels + UI)
//
// Glass model: a slab with a rounded bevel. The flat center is lightly blurred and
// vivid; the bevel is a lens whose slope bends rays outward, showing the surroundings
// compressed and dispersed. Thin specular highlights come from a
// fixed light. Over dark backgrounds the glass frosts slightly for legibility.

struct Panel {
    rect: vec4<f32>,   // x0, y0, x1, y1 in physical pixels
    params: vec4<f32>, // radius, overlay (0|1), strength 0..1, _
}

struct Uniforms {
    size: vec2<f32>,
    scale: f32,
    count: u32,
    mouse: vec2<f32>,
    _pad: vec2<f32>,
    panels: array<Panel, 8>,
}

@group(0) @binding(0) var bg_tex: texture_2d<f32>;
@group(0) @binding(1) var blur_tex: texture_2d<f32>;
@group(0) @binding(2) var ui_tex: texture_2d<f32>;
@group(0) @binding(3) var samp: sampler;
@group(0) @binding(4) var<uniform> u: Uniforms;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

fn sd_rrect(p: vec2<f32>, c: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    let q = abs(p - c) - half + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn sharp(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(bg_tex, samp, uv, 0.0).rgb;
}

fn blurred(uv: vec2<f32>, radius: f32) -> vec3<f32> {
    let px = radius / u.size;
    var acc = textureSampleLevel(blur_tex, samp, uv, 0.0).rgb * 2.0;
    for (var k = 0; k < 12; k++) {
        let a = f32(k) * 0.5236;
        let r = select(1.0, 0.5, (k & 1) == 1);
        acc += textureSampleLevel(blur_tex, samp, uv + vec2<f32>(cos(a), sin(a)) * px * r, 0.0).rgb;
    }
    return acc / 14.0;
}

fn vivid(c: vec3<f32>, s: f32) -> vec3<f32> {
    let l = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    return clamp(mix(vec3<f32>(l), c, s), vec3<f32>(0.0), vec3<f32>(1.0));
}

struct Shape {
    d: f32,          // signed distance (negative inside)
    n: vec2<f32>,    // outward normal
    x: f32,          // 0 at the edge .. 1 on the flat top
    disp: f32,       // lens strength 0..1
}

fn shape(p: vec2<f32>, g: Panel, bevel_px: f32) -> Shape {
    let c = (g.rect.xy + g.rect.zw) * 0.5;
    let half = (g.rect.zw - g.rect.xy) * 0.5;
    let r = g.params.x;
    var s: Shape;
    s.d = sd_rrect(p, c, half, r);
    let e = 0.75;
    s.n = normalize(vec2<f32>(
        sd_rrect(p + vec2<f32>(e, 0.0), c, half, r) - sd_rrect(p - vec2<f32>(e, 0.0), c, half, r),
        sd_rrect(p + vec2<f32>(0.0, e), c, half, r) - sd_rrect(p - vec2<f32>(0.0, e), c, half, r)
    ) + vec2<f32>(1e-6));
    let bevel = min(bevel_px, min(half.x, half.y) * 0.85);
    s.x = clamp(-s.d / bevel, 0.0, 1.0);
    // Quarter-circle bevel: slope grows steeply toward the edge.
    let k = 1.0 - s.x;
    let slope = k / sqrt(max(1.0 - k * k, 0.015));
    s.disp = clamp(slope, 0.0, 8.0) / 8.0;
    return s;
}

/// Fixed light from the top-left, like a window above the screen.
fn light_dir(c: vec2<f32>) -> vec2<f32> {
    return normalize(vec2<f32>(-0.45, -1.0));
}

fn specular(s: Shape, l: vec2<f32>, sc: f32) -> f32 {
    let facing = dot(s.n, l);
    let line = 1.0 - smoothstep(0.0, 1.2 * sc, -s.d);
    let inner = (1.0 - smoothstep(2.0 * sc, 7.0 * sc, -s.d)) * smoothstep(0.5 * sc, 2.0 * sc, -s.d);
    let lit = pow(max(facing, 0.0), 2.5);
    let back = pow(max(-facing, 0.0), 3.0);
    return line * (0.18 + 0.82 * lit + 0.6 * back) + inner * (0.22 * lit + 0.10 * back);
}

/// Wallpaper + base glass panels at pixel p.
fn base_scene(p: vec2<f32>) -> vec3<f32> {
    let sc = u.scale;
    let uv = p / u.size;
    var col = sharp(uv);
    for (var i = 0u; i < u.count; i++) {
        let g = u.panels[i];
        if (g.params.y > 0.5) { continue; }
        let s = shape(p, g, 44.0 * sc);
        if (s.d > 0.0) {
            let c = (g.rect.xy + g.rect.zw) * 0.5;
            let half = (g.rect.zw - g.rect.xy) * 0.5;
            let sd = sd_rrect(p - vec2<f32>(0.0, 10.0 * sc), c, half, g.params.x);
            col *= 1.0 - exp(-max(sd, 0.0) / (34.0 * sc)) * 0.12 - exp(-s.d / (2.5 * sc)) * 0.08;
            continue;
        }
        let off = s.n * s.disp * 90.0 * sc / u.size;
        let ca = 1.0 + 0.16 * s.disp;
        let blur_r = mix(7.0, 3.0, s.disp) * sc;
        var glass = vec3<f32>(
            blurred(uv + off * ca, blur_r).r,
            blurred(uv + off, blur_r).g,
            blurred(uv + off / ca, blur_r).b
        );
        let crisp = vec3<f32>(sharp(uv + off * ca).r, sharp(uv + off).g, sharp(uv + off / ca).b);
        glass = mix(glass, crisp, 0.35 + 0.4 * s.disp);
        // Vivid and clear on bright backgrounds; frosts a little more over dark ones
        // so text on the panel stays readable.
        let lum = dot(blurred(uv, 24.0 * sc), vec3<f32>(0.2126, 0.7152, 0.0722));
        glass = vivid(glass, 1.25) * 1.03;
        glass = mix(glass, vec3<f32>(1.0), 0.06 + 0.42 * clamp(0.75 - lum, 0.0, 0.75));

        let c = (g.rect.xy + g.rect.zw) * 0.5;
        let l = light_dir(c);
        glass += vec3<f32>(0.08) * (1.0 - s.x) * max(dot(s.n, l), 0.0);
        glass *= 1.0 - 0.07 * (1.0 - s.x) * max(-dot(s.n, l), 0.0);
        glass = mix(glass, vec3<f32>(1.0), clamp(specular(s, l, sc), 0.0, 1.0));
        col = mix(col, glass, clamp(0.5 - s.d, 0.0, 1.0));
    }
    return col;
}

fn scene(p: vec2<f32>) -> vec3<f32> {
    let ui = textureSampleLevel(ui_tex, samp, p / u.size, 0.0);
    return mix(base_scene(p), ui.rgb, ui.a);
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let p = pos.xy;
    let sc = u.scale;
    var col = scene(p);

    // Overlay glass (the lifted knob): a clear droplet that magnifies the scene.
    for (var i = 0u; i < u.count; i++) {
        let g = u.panels[i];
        let strength = g.params.z;
        if (g.params.y < 0.5 || strength < 0.01) { continue; }
        let s = shape(p, g, 999.0);
        let c = (g.rect.xy + g.rect.zw) * 0.5;
        if (s.d > 0.0) {
            let sh = exp(-max(sd_rrect(p - vec2<f32>(0.0, 6.0 * sc), c, (g.rect.zw - g.rect.xy) * 0.5, g.params.x), 0.0) / (8.0 * sc));
            col *= 1.0 - sh * 0.18 * strength;
            continue;
        }
        // Center magnifies ~1.25x; the rim pulls in the surroundings.
        let mag = mix(0.8, 1.0, 1.0 - s.x);
        let src = c + (p - c) * mag + s.n * s.disp * 22.0 * sc;
        let ca = s.disp * 2.5 * sc * s.n;
        var glass = vec3<f32>(scene(src + ca).r, scene(src).g, scene(src - ca).b);
        glass = vivid(glass, 1.15) * 1.04;
        let l = light_dir(c);
        glass = mix(glass, vec3<f32>(1.0), clamp(specular(s, l, sc) * 1.2, 0.0, 1.0));
        col = mix(col, glass, clamp(0.5 - s.d, 0.0, 1.0) * strength);
    }
    return vec4<f32>(col, 1.0);
}
