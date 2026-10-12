// ELO UI — Liquid Glass compositor.
// Inputs: wallpaper (2x), wallpaper at 1/4 res (blur source), UI layer (2x).
//
// Glass shapes are not drawn one by one: all panels of a group form a single distance
// field joined with a smooth union, so when two pieces of glass get close they stretch
// toward each other and fuse like drops of water — bevel, lens and highlights included.
//
// Groups:
//   base     (cards, dock)                 glass over the wallpaper, below the UI layer, merged
//   solo     (glass buttons inside a card) drawn individually so they keep their own rim
//   overlay  (knobs, window controls)      clear droplets over everything, merged, can be tinted

struct Panel {
    rect: vec4<f32>,   // x0, y0, x1, y1 in physical pixels
    params: vec4<f32>, // radius, group (0 base | 1 solo | 2 overlay), strength 0..1, shape (0 rrect | 1 triangle)
    tint: vec4<f32>,   // rgb, amount
}

struct Uniforms {
    size: vec2<f32>,
    scale: f32,
    count: u32,
    mouse: vec2<f32>,
    _pad: vec2<f32>,
    panels: array<Panel, 16>,
}

@group(0) @binding(0) var bg_tex: texture_2d<f32>;
@group(0) @binding(1) var blur_tex: texture_2d<f32>;
@group(0) @binding(2) var ui_tex: texture_2d<f32>;
@group(0) @binding(3) var samp: sampler;
@group(0) @binding(4) var<uniform> u: Uniforms;

const GROUP_BASE: u32 = 0u;
const GROUP_SOLO: u32 = 1u;
const GROUP_OVERLAY: u32 = 2u;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

// Equilateral triangle (iq). With y pointing down on screen, the apex points down.
fn sd_tri(p: vec2<f32>, r: f32) -> f32 {
    let k = sqrt(3.0);
    var q = vec2<f32>(abs(p.x) - r, p.y + r / k);
    if (q.x + k * q.y > 0.0) {
        q = vec2<f32>(q.x - k * q.y, -k * q.x - q.y) / 2.0;
    }
    q.x -= clamp(q.x, -2.0 * r, 0.0);
    return -length(q) * sign(q.y);
}

fn sd_panel(p: vec2<f32>, g: Panel) -> f32 {
    let c = (g.rect.xy + g.rect.zw) * 0.5;
    let half = (g.rect.zw - g.rect.xy) * 0.5;
    let r = g.params.x;
    if (g.params.w > 0.5) {
        let round = r;
        return sd_tri(p - c - vec2<f32>(0.0, half.y * 0.12), half.x - round) - round;
    }
    let q = abs(p - c) - half + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

// Polynomial smooth minimum: within k pixels the two shapes blend into one.
fn smin(a: f32, b: f32, k: f32) -> f32 {
    let h = max(k - abs(a - b), 0.0) / k;
    return min(a, b) - h * h * k * 0.25;
}

fn group_of(g: Panel) -> u32 {
    return u32(g.params.y + 0.5);
}

/// Merge distance: big panels fuse from far away, small droplets only when close.
fn merge_k(g: Panel) -> f32 {
    let half = (g.rect.zw - g.rect.xy) * 0.5;
    return clamp(min(half.x, half.y) * 0.9, 6.0 * u.scale, 56.0 * u.scale);
}

/// Merged distance field of a group. Overlay droplets shrink as they fade out.
fn field(p: vec2<f32>, group: u32) -> f32 {
    var d = 1e6;
    for (var i = 0u; i < u.count; i++) {
        let g = u.panels[i];
        if (group_of(g) != group || g.params.z < 0.01) { continue; }
        var di = sd_panel(p, g);
        if (group == GROUP_OVERLAY) { di += (1.0 - g.params.z) * 10.0 * u.scale; }
        d = smin(d, di, merge_k(g));
    }
    return d;
}

fn field_normal(p: vec2<f32>, group: u32) -> vec2<f32> {
    let e = 1.0;
    let n = vec2<f32>(
        field(p + vec2<f32>(e, 0.0), group) - field(p - vec2<f32>(e, 0.0), group),
        field(p + vec2<f32>(0.0, e), group) - field(p - vec2<f32>(0.0, e), group)
    );
    return normalize(n + vec2<f32>(1e-6));
}

/// Tint of the overlay at p: each droplet colors the glass around it, blending where they merge.
fn overlay_tint(p: vec2<f32>) -> vec4<f32> {
    var acc = vec4<f32>(0.0);
    var wsum = 0.0;
    for (var i = 0u; i < u.count; i++) {
        let g = u.panels[i];
        if (group_of(g) != GROUP_OVERLAY || g.params.z < 0.01) { continue; }
        let w = exp(-max(sd_panel(p, g), 0.0) / (6.0 * u.scale)) + 1e-4;
        acc += g.tint * w;
        wsum += w;
    }
    return acc / max(wsum, 1e-4);
}

// 2x supersampled layer: one bilinear tap at the pixel center averages its 2x2 block.
fn ss(tex: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(tex, samp, uv, 0.0);
}

fn sharp(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(bg_tex, samp, uv, 0.0).rgb;
}

fn blurred(uv: vec2<f32>, radius: f32) -> vec3<f32> {
    let px = radius / u.size;
    // Quarter-res source + bilinear already blurs; 5 taps smooth the rest.
    var acc = textureSampleLevel(blur_tex, samp, uv, 0.0).rgb;
    acc += textureSampleLevel(blur_tex, samp, uv + vec2<f32>(px.x, 0.0), 0.0).rgb;
    acc += textureSampleLevel(blur_tex, samp, uv - vec2<f32>(px.x, 0.0), 0.0).rgb;
    acc += textureSampleLevel(blur_tex, samp, uv + vec2<f32>(0.0, px.y), 0.0).rgb;
    acc += textureSampleLevel(blur_tex, samp, uv - vec2<f32>(0.0, px.y), 0.0).rgb;
    return acc / 5.0;
}

fn vivid(c: vec3<f32>, s: f32) -> vec3<f32> {
    let l = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    return clamp(mix(vec3<f32>(l), c, s), vec3<f32>(0.0), vec3<f32>(1.0));
}

const LIGHT: vec2<f32> = vec2<f32>(-0.41, -0.91);

/// Bevel lens strength from the distance to the edge: 0 on the flat top, 1 at the rim.
fn lens(d: f32, bevel: f32) -> vec2<f32> {
    let x = clamp(-d / bevel, 0.0, 1.0);
    let k = 1.0 - x;
    let slope = k / sqrt(max(1.0 - k * k, 0.015));
    return vec2<f32>(x, clamp(slope, 0.0, 8.0) / 8.0);
}

fn specular(d: f32, n: vec2<f32>, sc: f32) -> f32 {
    let facing = dot(n, LIGHT);
    let line = 1.0 - smoothstep(0.0, 1.2 * sc, -d);
    let inner = (1.0 - smoothstep(2.0 * sc, 7.0 * sc, -d)) * smoothstep(0.5 * sc, 2.0 * sc, -d);
    let lit = pow(max(facing, 0.0), 2.5);
    let back = pow(max(-facing, 0.0), 3.0);
    return line * (0.18 + 0.82 * lit + 0.6 * back) + inner * (0.22 * lit + 0.10 * back);
}

/// Anti-aliased coverage of an edge at signed distance d (in output pixels).
fn cover(d: f32) -> f32 {
    return 1.0 - smoothstep(-0.7, 0.7, d);
}

/// Glass over the wallpaper at p, given the shape's distance and normal there.
fn wall_glass(p: vec2<f32>, d: f32, n: vec2<f32>) -> vec3<f32> {
    let sc = u.scale;
    let uv = p / u.size;
    let l = lens(d, 44.0 * sc);
    let x = l.x;
    let disp = l.y;
    let off = n * disp * 90.0 * sc / u.size;
    let ca = 1.0 + 0.16 * disp;
    let blur_r = mix(7.0, 3.0, disp) * sc;
    var glass = vec3<f32>(
        blurred(uv + off * ca, blur_r).r,
        blurred(uv + off, blur_r).g,
        blurred(uv + off / ca, blur_r).b
    );
    let crisp = vec3<f32>(sharp(uv + off * ca).r, sharp(uv + off).g, sharp(uv + off / ca).b);
    glass = mix(glass, crisp, 0.35 + 0.4 * disp);
    // Light mode frosts toward white (more over dark backgrounds), dark mode toward graphite
    // (more over bright ones), so text on the glass stays readable. Config's translucency
    // scales the frost: u.mouse.x = dark mode (0|1), u.mouse.y = translucency (0..1).
    let lum = dot(textureSampleLevel(blur_tex, samp, uv, 0.0).rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    let dark = u.mouse.x;
    let clear = u.mouse.y;
    glass = vivid(glass, 1.25) * mix(1.03, 0.92, dark);
    let light_frost = 0.06 + 0.42 * clamp(0.75 - lum, 0.0, 0.75);
    let dark_frost = 0.30 + 0.45 * clamp(lum - 0.25, 0.0, 0.75);
    let frost = clamp(mix(light_frost, dark_frost, dark) * (1.55 - 1.3 * clear), 0.0, 0.92);
    glass = mix(glass, mix(vec3<f32>(1.0), vec3<f32>(0.10, 0.10, 0.12), dark), frost);
    let facing = dot(n, LIGHT);
    glass += vec3<f32>(0.08) * (1.0 - x) * max(facing, 0.0);
    glass *= 1.0 - 0.07 * (1.0 - x) * max(-facing, 0.0);
    return mix(glass, vec3<f32>(1.0), clamp(specular(d, n, sc), 0.0, 1.0));
}

/// Wallpaper + base glass (merged) + solo glass at p.
fn base_scene(p: vec2<f32>, wall: vec3<f32>) -> vec3<f32> {
    let sc = u.scale;
    var col = wall;

    let d = field(p, GROUP_BASE);
    if (d > 0.7) {
        // Soft ambient + contact shadow of the merged shape.
        let sd = field(p - vec2<f32>(0.0, 10.0 * sc), GROUP_BASE);
        col *= 1.0 - exp(-max(sd, 0.0) / (34.0 * sc)) * 0.12 - exp(-d / (2.5 * sc)) * 0.08;
    } else {
        col = mix(col, wall_glass(p, d, field_normal(p, GROUP_BASE)), cover(d));
    }

    for (var i = 0u; i < u.count; i++) {
        let g = u.panels[i];
        if (group_of(g) != GROUP_SOLO) { continue; }
        let ds = sd_panel(p, g);
        if (ds > 0.7) { continue; }
        let e = 1.0;
        let n = normalize(vec2<f32>(
            sd_panel(p + vec2<f32>(e, 0.0), g) - sd_panel(p - vec2<f32>(e, 0.0), g),
            sd_panel(p + vec2<f32>(0.0, e), g) - sd_panel(p - vec2<f32>(0.0, e), g)
        ) + vec2<f32>(1e-6));
        col = mix(col, wall_glass(p, ds, n), cover(ds));
    }
    return col;
}

fn scene(p: vec2<f32>) -> vec3<f32> {
    let ui = textureSampleLevel(ui_tex, samp, p / u.size, 0.0);
    return mix(base_scene(p, sharp(p / u.size)), ui.rgb, ui.a);
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let p = pos.xy;
    let uv = p / u.size;
    let sc = u.scale;
    // Final pixels use the box-filtered layers for the smoothest edges.
    let ui = ss(ui_tex, uv);
    var col = mix(base_scene(p, ss(bg_tex, uv).rgb), ui.rgb, ui.a);

    // Overlay droplets: clear (or tinted) glass that lenses the finished scene; they merge too.
    var strength = 0.0;
    for (var i = 0u; i < u.count; i++) {
        let g = u.panels[i];
        if (group_of(g) == GROUP_OVERLAY) { strength = max(strength, g.params.z); }
    }
    if (strength > 0.01) {
        let d = field(p, GROUP_OVERLAY);
        if (d > 0.7) {
            col *= 1.0 - exp(-max(field(p - vec2<f32>(0.0, 3.0 * sc), GROUP_OVERLAY), 0.0) / (5.0 * sc)) * 0.16;
        } else {
            let n = field_normal(p, GROUP_OVERLAY);
            let l = lens(d, 16.0 * sc);
            // Magnify toward the inside, pull in the surroundings at the rim.
            let src = p + n * (l.y * 22.0 - (1.0 - l.x) * 6.0) * sc;
            let ca = l.y * 2.5 * sc * n;
            var glass = vec3<f32>(scene(src + ca).r, scene(src).g, scene(src - ca).b);
            glass = vivid(glass, 1.15) * 1.04;
            let tint = overlay_tint(p);
            // Colored glass: tint the body, keep a lighter, see-through rim.
            glass = mix(glass, tint.rgb * (0.85 + 0.25 * (1.0 - l.y)), tint.a * (0.82 - 0.35 * l.y));
            glass = mix(glass, vec3<f32>(1.0), clamp(specular(d, n, sc) * 1.2, 0.0, 1.0));
            col = mix(col, glass, cover(d));
        }
    }
    return vec4<f32>(col, 1.0);
}
