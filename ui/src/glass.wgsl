// ELO UI — Liquid Glass compositor.
// Inputs: wallpaper (full res), wallpaper at 1/4 res (blur source), UI layer.
//
// Each panel is modeled as a slab of glass with a rounded bevel:
//   - flat center: lightly blurred, more vivid (saturation boost), barely tinted
//   - bevel: behaves like a lens; the profile's slope bends rays outward, so the rim
//     shows the surroundings compressed and sharper, with slight color dispersion
//   - thin specular highlights on the edges that face the light (and its opposite)
//   - soft inner shading at the bottom for thickness, wide soft shadow outside

struct Panel {
    rect: vec4<f32>,   // x0, y0, x1, y1 in physical pixels
    params: vec4<f32>, // radius, _, _, _
}

struct Uniforms {
    size: vec2<f32>,
    scale: f32,
    count: u32,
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

// Smooth blur: 12-tap disk over the quarter-res wallpaper.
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

fn saturate_color(c: vec3<f32>, s: f32) -> vec3<f32> {
    let l = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    return clamp(mix(vec3<f32>(l), c, s), vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let p = pos.xy;
    let uv = p / u.size;
    let s = u.scale;
    var col = sharp(uv);

    for (var i = 0u; i < u.count; i++) {
        let g = u.panels[i];
        let c = (g.rect.xy + g.rect.zw) * 0.5;
        let half = (g.rect.zw - g.rect.xy) * 0.5;
        let r = g.params.x;
        let d = sd_rrect(p, c, half, r);

        if (d > 0.0) {
            // Wide, faint ambient shadow + tighter contact shadow.
            let sd = sd_rrect(p - vec2<f32>(0.0, 8.0 * s), c, half, r);
            let amb = exp(-max(sd, 0.0) / (30.0 * s)) * 0.10;
            let contact = exp(-max(d, 0.0) / (3.0 * s)) * 0.10;
            col *= 1.0 - (amb + contact);
            continue;
        }

        // Outward normal from the distance field.
        let e = 0.75;
        let n = normalize(vec2<f32>(
            sd_rrect(p + vec2<f32>(e, 0.0), c, half, r) - sd_rrect(p - vec2<f32>(e, 0.0), c, half, r),
            sd_rrect(p + vec2<f32>(0.0, e), c, half, r) - sd_rrect(p - vec2<f32>(0.0, e), c, half, r)
        ) + vec2<f32>(1e-6));

        // Bevel profile: quarter circle. x = 0 at the edge, 1 where the flat top starts.
        let bevel = min(30.0 * s, min(half.x, half.y) * 0.5);
        let x = clamp(-d / bevel, 0.0, 1.0);
        let slope = (1.0 - x) / sqrt(max(1.0 - (1.0 - x) * (1.0 - x), 0.02));
        let disp = clamp(slope, 0.0, 6.0) / 6.0;
        let off = n * disp * 46.0 * s / u.size;

        // Flat center is blurred; the bevel shows the refracted, sharper surroundings.
        let rim_mix = smoothstep(0.0, 1.0, disp * 1.4);
        let blur_r = mix(18.0, 8.0, rim_mix) * s;
        let ca = 1.0 + 0.10 * disp;
        let refr = vec3<f32>(
            blurred(uv + off * ca, blur_r).r,
            blurred(uv + off, blur_r).g,
            blurred(uv + off / ca, blur_r).b
        );
        let crisp = vec3<f32>(sharp(uv + off * ca).r, sharp(uv + off).g, sharp(uv + off / ca).b);
        var glass = mix(refr, crisp, rim_mix * 0.55);

        // Vibrancy instead of a milky wash: more saturation, a touch brighter.
        glass = saturate_color(glass, 1.35);
        glass = mix(glass, vec3<f32>(1.0), 0.10);
        glass = glass * 1.04;

        // Thickness: bevel catches light at the top, darkens slightly at the bottom.
        let light = normalize(vec2<f32>(-0.45, -1.0));
        let facing = dot(n, light);
        glass += vec3<f32>(0.10) * (1.0 - x) * max(facing, 0.0);
        glass *= 1.0 - 0.06 * (1.0 - x) * max(-facing, 0.0);

        // Thin specular line on the lit edge and the opposite corner.
        let line = 1.0 - smoothstep(0.0, 1.4 * s, -d);
        let spec = line * (0.15 + 0.85 * pow(max(facing, 0.0), 2.0) + 0.55 * pow(max(-facing, 0.0), 3.0));
        glass = mix(glass, vec3<f32>(1.0), clamp(spec, 0.0, 1.0));

        let aa = clamp(0.5 - d, 0.0, 1.0);
        col = mix(col, glass, aa);
    }

    let ui = textureSampleLevel(ui_tex, samp, uv, 0.0);
    col = mix(col, ui.rgb, ui.a);
    return vec4<f32>(col, 1.0);
}
