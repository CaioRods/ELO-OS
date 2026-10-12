//! Procedural vector landscape: golden-hour mountains over a still lake.
//! Pure vector, so it stays crisp at any resolution (4K and beyond).

use vello::Scene;
use vello::kurbo::{Affine, BezPath, Rect, Stroke};
use vello::peniko::{Color, Fill, Gradient};

use crate::view::{mix, rgb, white};

fn hash(n: u32) -> f64 {
    let mut x = n.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    (x & 0xFFFF) as f64 / 65535.0
}

/// Fractal ridge line in 0..~1 for x in 0..1: smooth swells plus sharp peaks.
fn ridge(x: f64, seed: u32, sharp: f64) -> f64 {
    let mut v = 0.0;
    let mut amp = 0.55;
    let mut freq = 1.6;
    for o in 0..7 {
        let ph = hash(seed * 31 + o) * std::f64::consts::TAU;
        let s = (x * freq * std::f64::consts::TAU + ph).sin();
        let peaky = 1.0 - s.abs() * 2.0;
        v += amp * (s * (1.0 - sharp) + peaky * sharp);
        amp *= 0.5;
        freq *= 2.1;
    }
    v * 0.5 + 0.5
}

fn ridge_path(w: f64, h: f64, base: f64, amp: f64, seed: u32, sharp: f64, bottom: f64) -> (BezPath, Vec<(f64, f64)>) {
    let n = 420;
    let mut pts = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let x = i as f64 / n as f64;
        pts.push((x * w, h * (base - amp * ridge(x, seed, sharp))));
    }
    let mut p = BezPath::new();
    p.move_to((0.0, bottom));
    for &(x, y) in &pts {
        p.line_to((x, y));
    }
    p.line_to((w, bottom));
    p.close_path();
    (p, pts)
}

fn soft(s: &mut Scene, r: Rect, c: Color, blur: f64) {
    s.draw_blurred_rounded_rect(Affine::IDENTITY, r, c, r.height().min(r.width()) / 2.0, blur);
}

pub fn landscape(s: &mut Scene, w: f64, h: f64) {
    let lake = h * 0.70;

    // Sky: deep blue above, warm haze toward the horizon.
    let sky = Gradient::new_linear((0.0, 0.0), (0.0, lake)).with_stops([
        rgb(38, 66, 128),
        rgb(92, 128, 186),
        rgb(196, 176, 190),
        rgb(250, 196, 140),
    ]);
    s.fill(Fill::NonZero, Affine::IDENTITY, &sky, None, &Rect::new(0.0, 0.0, w, lake + 2.0));

    // Sun and its haze.
    let (sx, sy) = (w * 0.70, h * 0.50);
    soft(s, Rect::new(sx - w * 0.45, sy - h * 0.35, sx + w * 0.45, sy + h * 0.30), rgb(255, 214, 160).with_alpha(0.55), h * 0.12);
    soft(s, Rect::new(sx - h * 0.09, sy - h * 0.09, sx + h * 0.09, sy + h * 0.09), rgb(255, 240, 210).with_alpha(0.9), h * 0.03);

    // Clouds: clusters of soft round puffs, flatter at the base, tinted by the sunset.
    for i in 0..6 {
        let cx = w * (0.05 + 0.9 * hash(100 + i));
        let cy = h * (0.08 + 0.22 * hash(200 + i));
        let span = w * (0.10 + 0.14 * hash(300 + i));
        let c = mix(white(1.0), rgb(255, 200, 185), cy / (h * 0.35));
        for k in 0..9 {
            let t = k as f64 / 8.0;
            let r = h * (0.018 + 0.03 * hash(400 + i * 16 + k)) * (1.0 - (t - 0.5).abs());
            let px = cx - span / 2.0 + span * t;
            let py = cy - r * 0.35 * hash(500 + i * 16 + k);
            let a = 0.10 + 0.10 * hash(600 + i * 16 + k);
            soft(s, Rect::new(px - r, py - r, px + r, py + r), c.with_alpha(a as f32), r * 0.6);
        }
    }

    // Mountain layers, far to near: hazy lavender to deep forest.
    let haze = rgb(236, 190, 170);
    let layers = [
        (0.52, 0.20, 7u32, 0.55, rgb(150, 150, 190)),
        (0.58, 0.18, 13, 0.45, rgb(112, 118, 162)),
        (0.63, 0.15, 21, 0.35, rgb(78, 92, 134)),
        (0.67, 0.10, 34, 0.25, rgb(52, 70, 102)),
        (0.705, 0.07, 55, 0.15, rgb(28, 46, 58)),
    ];
    let mut reflections = Vec::new();
    for (i, (base, amp, seed, sharp, col)) in layers.into_iter().enumerate() {
        let (path, pts) = ridge_path(w, h, base, amp, seed, sharp, lake + 2.0);
        let top = h * (base - amp);
        let g = Gradient::new_linear((0.0, top), (0.0, lake))
            .with_stops([col, mix(col, haze, 0.35 - i as f64 * 0.06)]);
        s.fill(Fill::NonZero, Affine::IDENTITY, &g, None, &path);
        // Snow and sunlit edges on the far peaks.
        if i < 2 {
            let mut rim = BezPath::new();
            rim.move_to(pts[0]);
            for &p in &pts[1..] {
                rim.line_to(p);
            }
            s.stroke(&Stroke::new(1.2), Affine::IDENTITY, rgb(255, 228, 200).with_alpha(0.45), None, &rim);
        }
        // Valley mist between layers.
        let my = h * base + h * 0.01;
        soft(s, Rect::new(-w * 0.1, my - h * 0.025, w * 1.1, my + h * 0.025), haze.with_alpha(0.22), h * 0.03);
        reflections.push((path, col));
    }

    // Pine trees along the nearest ridge.
    for i in 0..140 {
        let x = w * hash(500 + i);
        let size = h * (0.012 + 0.03 * hash(600 + i));
        let y = h * (0.705 - 0.07 * ridge(x / w, 55, 0.15)) + size * 0.25;
        let mut t = BezPath::new();
        t.move_to((x, y - size * 2.2));
        t.line_to((x + size * 0.55, y));
        t.line_to((x - size * 0.55, y));
        t.close_path();
        s.fill(Fill::NonZero, Affine::IDENTITY, rgb(18, 34, 40), None, &t);
    }

    // Lake: mirrored landscape, darker and softened, with ripples.
    let water = Gradient::new_linear((0.0, lake), (0.0, h)).with_stops([
        rgb(232, 178, 140),
        rgb(120, 120, 160),
        rgb(36, 52, 92),
        rgb(18, 28, 56),
    ]);
    s.fill(Fill::NonZero, Affine::IDENTITY, &water, None, &Rect::new(0.0, lake, w, h));
    let mirror = Affine::translate((0.0, 2.0 * lake)) * Affine::scale_non_uniform(1.0, -1.0);
    s.push_clip_layer(Fill::NonZero, Affine::IDENTITY, &Rect::new(0.0, lake, w, h));
    for (path, col) in &reflections {
        s.fill(Fill::NonZero, mirror, mix(*col, rgb(30, 40, 70), 0.35).with_alpha(0.55), None, path);
    }
    let fade = Gradient::new_linear((0.0, lake), (0.0, h)).with_stops([rgb(20, 30, 60).with_alpha(0.0), rgb(16, 24, 50).with_alpha(0.75)]);
    s.fill(Fill::NonZero, Affine::IDENTITY, &fade, None, &Rect::new(0.0, lake, w, h));
    for i in 0..90 {
        let y = lake + (h - lake) * hash(700 + i).powf(1.6);
        let x = w * hash(800 + i);
        let len = w * (0.02 + 0.12 * hash(900 + i)) * (y - lake) / (h - lake);
        let a = 0.05 + 0.10 * hash(1000 + i);
        let warm = (x - sx).abs() < w * 0.12;
        let c = if warm { rgb(255, 210, 160).with_alpha((a * 2.2) as f32) } else { white(a as f32) };
        s.fill(Fill::NonZero, Affine::IDENTITY, c, None, &Rect::new(x - len / 2.0, y, x + len / 2.0, y + 1.0 + 1.5 * (y - lake) / (h - lake)));
    }
    s.pop_layer();

    // Shoreline glow where the sun meets the water.
    soft(s, Rect::new(sx - w * 0.2, lake - h * 0.01, sx + w * 0.2, lake + h * 0.02), rgb(255, 210, 160).with_alpha(0.45), h * 0.015);
}

/// Soft gradient wallpapers: `dark` picks Graphite, otherwise Dusk.
pub fn gradient(s: &mut Scene, w: f64, h: f64, dark: bool) {
    let stops = if dark {
        [rgb(28, 30, 38), rgb(44, 46, 58), rgb(20, 22, 30)]
    } else {
        [rgb(255, 196, 160), rgb(214, 140, 190), rgb(96, 110, 210)]
    };
    let g = Gradient::new_linear((0.0, 0.0), (w * 0.4, h)).with_stops(stops);
    s.fill(Fill::NonZero, Affine::IDENTITY, &g, None, &Rect::new(0.0, 0.0, w, h));
    // A few large soft lights give the glass something to bend.
    let lights = if dark {
        [(0.2, 0.25, rgb(90, 110, 255).with_alpha(0.35)), (0.8, 0.7, rgb(15, 157, 138).with_alpha(0.30)), (0.6, 0.15, rgb(200, 90, 255).with_alpha(0.22))]
    } else {
        [(0.15, 0.2, rgb(255, 236, 200).with_alpha(0.8)), (0.85, 0.75, rgb(120, 170, 255).with_alpha(0.55)), (0.55, 0.45, rgb(255, 150, 200).with_alpha(0.45))]
    };
    for (x, y, c) in lights {
        let size = w.max(h) * 0.55;
        soft(s, Rect::new(w * x - size / 2.0, h * y - size / 2.0, w * x + size / 2.0, h * y + size / 2.0), c, size / 4.0);
    }
}
