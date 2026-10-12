// ELO UI — Liquid Glass compositor.
// Inputs: wallpaper (full res), wallpaper rendered at 1/4 res (blur source), UI layer.
// Every glass panel blurs, bends (refracts) and lights what is behind it.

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

// Soft blur: 12-tap disk over the quarter-res wallpaper (bilinear does the rest).
fn blurred(uv: vec2<f32>) -> vec3<f32> {
    let px = 1.0 / u.size * 14.0 * u.scale;
    var acc = textureSampleLevel(blur_tex, samp, uv, 0.0).rgb * 2.0;
    for (var k = 0; k < 12; k++) {
        let a = f32(k) * 0.5236;
        let r = select(1.0, 0.55, (k & 1) == 1);
        acc += textureSampleLevel(blur_tex, samp, uv + vec2<f32>(cos(a), sin(a)) * px * r, 0.0).rgb;
    }
    return acc / 14.0;
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let p = pos.xy;
    let uv = p / u.size;
    var col = textureSampleLevel(bg_tex, samp, uv, 0.0).rgb;

    for (var i = 0u; i < u.count; i++) {
        let g = u.panels[i];
        let c = (g.rect.xy + g.rect.zw) * 0.5;
        let half = (g.rect.zw - g.rect.xy) * 0.5;
        let r = g.params.x;
        let d = sd_rrect(p, c, half, r);

        // Soft contact shadow under the panel.
        if (d > 0.0) {
            let sd = sd_rrect(p - vec2<f32>(0.0, 10.0 * u.scale), c, half, r);
            let s = exp(-max(sd, 0.0) / (22.0 * u.scale)) * 0.22;
            col *= 1.0 - s;
            continue;
        }

        // Surface normal from the distance field.
        let e = 1.0;
        let n = normalize(vec2<f32>(
            sd_rrect(p + vec2<f32>(e, 0.0), c, half, r) - sd_rrect(p - vec2<f32>(e, 0.0), c, half, r),
            sd_rrect(p + vec2<f32>(0.0, e), c, half, r) - sd_rrect(p - vec2<f32>(0.0, e), c, half, r)
        ) + vec2<f32>(1e-5));

        // Lens: the bezel bends light inward, the flat center barely distorts.
        let bezel = 26.0 * u.scale;
        let t = clamp(-d / bezel, 0.0, 1.0);
        let bend = pow(1.0 - t, 2.2);
        let off = -n * bend * 34.0 * u.scale / u.size;

        // Slight chromatic dispersion at the rim.
        let rr = blurred(uv + off * 1.06).r;
        let gg = blurred(uv + off).g;
        let bb = blurred(uv + off * 0.94).b;
        var glass = vec3<f32>(rr, gg, bb);

        // Light frosting and a gentle top-to-bottom sheen.
        let v = clamp((p.y - g.rect.y) / (g.rect.w - g.rect.y), 0.0, 1.0);
        glass = mix(glass, vec3<f32>(1.0), 0.20 + 0.10 * (1.0 - v));
        glass = glass * 1.03;

        // Specular rim: bright where the edge faces the light (top-left), faint opposite.
        let rim = 1.0 - smoothstep(0.0, 2.2 * u.scale, -d);
        let light = normalize(vec2<f32>(-0.6, -1.0));
        let facing = dot(n, light);
        let spec = rim * (0.25 + 0.75 * max(facing, 0.0)) + rim * 0.35 * max(-facing, 0.0);
        let inner = (1.0 - smoothstep(0.0, 14.0 * u.scale, -d)) * max(facing, 0.0) * 0.10;
        glass += vec3<f32>(spec * 0.9 + inner);

        let aa = clamp(0.5 - d, 0.0, 1.0);
        col = mix(col, glass, aa);
    }

    let ui = textureSampleLevel(ui_tex, samp, uv, 0.0);
    col = mix(col, ui.rgb, ui.a);
    return vec4<f32>(col, 1.0);
}
