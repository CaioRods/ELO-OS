//! ELO UI core: a declarative view tree that is laid out, animated and drawn every frame.
//! Glass panels are not painted here: they are registered and rendered by the Liquid Glass shader.

use std::collections::HashMap;

use vello::Scene;
use vello::kurbo::{Affine, BezPath, Circle, Ellipse, Point, Rect, RoundedRect, Shape, Stroke};
use vello::peniko::{Color, Fill, Gradient};

use crate::text::{Fonts, Weight};

pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgba8(r, g, b, 255)
}

/// Primary text color (near-black, never pure black).
pub fn ink(a: f32) -> Color {
    rgb(22, 22, 28).with_alpha(a)
}

pub fn white(a: f32) -> Color {
    rgb(255, 255, 255).with_alpha(a)
}

pub fn mix(a: Color, b: Color, t: f64) -> Color {
    let t = t.clamp(0.0, 1.0) as f32;
    let (x, y) = (a.components, b.components);
    Color::new([0, 1, 2, 3].map(|i| x[i] + (y[i] - x[i]) * t))
}

pub fn lighter(c: Color, t: f64) -> Color {
    mix(c, white(c.components[3]), t)
}

pub fn darker(c: Color, t: f64) -> Color {
    mix(c, rgb(0, 0, 0).with_alpha(c.components[3]), t)
}

/// Top-to-bottom gradient of a color: the soft "lit from above" look used on every control.
fn sheen(c: Color, y0: f64, y1: f64, amount: f64) -> Gradient {
    Gradient::new_linear((0.0, y0), (0.0, y1)).with_stops([lighter(c, amount), c, darker(c, amount * 0.5)])
}

/// A glass shape for the compositor (logical units until main scales it).
#[derive(Clone, Copy, Default)]
pub struct GlassPanel {
    pub rect: Rect,
    pub radius: f64,
    /// Overlay glass lenses the finished scene (wallpaper + panels + UI) instead of the wallpaper.
    pub overlay: bool,
    pub strength: f64,
}

#[derive(Clone, Copy)]
pub enum IconKind {
    Home,
    Files,
    Photos,
    Studio,
    Pixel,
}

pub enum Node {
    Col(f64, Vec<Node>),
    Row(f64, Vec<Node>),
    Text(String, f64, Weight, Color),
    Toggle { id: &'static str, label: String, on: bool },
    Slider { id: &'static str, label: String, value: f64, min: f64, max: f64, enabled: bool, unit: &'static str },
    Swatches { id: &'static str, label: String, colors: Vec<Color>, selected: usize },
    Button { id: &'static str, label: String, color: Color },
    Icon { id: &'static str, kind: IconKind },
    Divider,
    Glass { id: &'static str, pad: f64, radius: f64, child: Box<Node> },
}

#[derive(Clone, Copy)]
pub enum Hit {
    Toggle,
    /// id, track start x, track end x, min, max
    Slider(&'static str, f64, f64, f64, f64),
    Swatch(usize),
    Button(&'static str),
    /// Empty area of a glass panel — dragging moves the panel.
    Panel(&'static str),
}

/// Spring animations keyed by name — every visual change eases instead of jumping.
#[derive(Default)]
pub struct Anim {
    vals: HashMap<String, (f64, f64)>,
    pub dt: f64,
    pub busy: bool,
}

impl Anim {
    /// Snappy, nearly critically damped spring.
    pub fn spring(&mut self, key: &str, target: f64) -> f64 {
        self.spring_with(key, target, 300.0, 0.82).0
    }

    /// Spring with stiffness `k` and damping ratio `zeta`; returns (value, velocity).
    /// Low zeta overshoots and wobbles — used for the "water" feel.
    pub fn spring_with(&mut self, key: &str, target: f64, k: f64, zeta: f64) -> (f64, f64) {
        let dt = self.dt.min(1.0 / 30.0);
        let e = self.vals.entry(key.to_string()).or_insert((target, 0.0));
        let d = 2.0 * k.sqrt() * zeta;
        let steps = (dt / 0.002).ceil().max(1.0) as usize;
        let h = dt / steps as f64;
        for _ in 0..steps {
            let a = k * (target - e.0) - d * e.1;
            e.1 += a * h;
            e.0 += e.1 * h;
        }
        if (target - e.0).abs() > 1e-4 || e.1.abs() > 1e-3 {
            self.busy = true;
        } else {
            *e = (target, 0.0);
        }
        *e
    }
}

pub struct Ctx<'a> {
    pub scene: &'a mut Scene,
    pub fonts: &'a Fonts,
    pub anim: &'a mut Anim,
    pub hits: Vec<(Rect, Hit)>,
    pub glass: Vec<GlassPanel>,
    pub mouse: Point,
    pub pressed: Option<&'static str>,
    /// Slider currently being dragged.
    pub active: Option<&'static str>,
}

const LABEL: f64 = 15.0;
const ICON: f64 = 54.0;

fn shadow(cx: &mut Ctx, r: Rect, radius: f64, alpha: f32, blur: f64, dy: f64) {
    let s = Rect::new(r.x0, r.y0 + dy, r.x1, r.y1 + dy);
    cx.scene.draw_blurred_rounded_rect(Affine::IDENTITY, s, rgb(0, 0, 0).with_alpha(alpha), radius, blur);
}

/// White knob with a soft sheen and drop shadow (toggles and sliders).
fn knob(cx: &mut Ctx, r: Rect, alpha: f32) {
    if alpha <= 0.005 {
        return;
    }
    let rad = r.height() / 2.0;
    shadow(cx, r, rad, 0.22 * alpha, 4.0, 2.0);
    let g = Gradient::new_linear((0.0, r.y0), (0.0, r.y1)).with_stops([white(alpha), rgb(240, 240, 245).with_alpha(alpha)]);
    cx.scene.fill(Fill::NonZero, Affine::IDENTITY, &g, None, &r.to_rounded_rect(rad));
    cx.scene.stroke(&Stroke::new(0.5), Affine::IDENTITY, ink(0.06 * alpha), None, &r.to_rounded_rect(rad));
}

fn icon_art(cx: &mut Ctx, kind: IconKind, r: Rect, tf: Affine) {
    let (c, s) = (r.center(), r.width());
    let p = |x: f64, y: f64| Point::new(r.x0 + x * s, r.y0 + y * s);
    let fill = |cx: &mut Ctx, b: Color, path: BezPath| cx.scene.fill(Fill::NonZero, tf, b, None, &path);
    match kind {
        IconKind::Home => {
            let mut roof = BezPath::new();
            roof.move_to(p(0.20, 0.50));
            roof.line_to(p(0.50, 0.22));
            roof.line_to(p(0.80, 0.50));
            roof.line_to(p(0.73, 0.56));
            roof.line_to(p(0.50, 0.35));
            roof.line_to(p(0.27, 0.56));
            roof.close_path();
            fill(cx, white(0.97), roof);
            fill(cx, white(0.97), RoundedRect::from_points(p(0.31, 0.50), p(0.69, 0.78), 3.0).to_path(0.1));
            fill(cx, rgb(255, 140, 20), RoundedRect::from_points(p(0.44, 0.60), p(0.56, 0.78), 2.0).to_path(0.1));
        }
        IconKind::Files => {
            fill(cx, white(0.75), RoundedRect::from_points(p(0.20, 0.26), p(0.50, 0.40), 4.0).to_path(0.1));
            fill(cx, white(0.75), RoundedRect::from_points(p(0.20, 0.32), p(0.80, 0.74), 5.0).to_path(0.1));
            fill(cx, white(0.97), RoundedRect::from_points(p(0.20, 0.40), p(0.80, 0.76), 5.0).to_path(0.1));
        }
        IconKind::Photos => {
            let petals = [
                rgb(255, 196, 0), rgb(255, 128, 0), rgb(255, 59, 92), rgb(200, 70, 220),
                rgb(90, 110, 255), rgb(40, 180, 240), rgb(50, 200, 120), rgb(170, 220, 40),
            ];
            for (i, col) in petals.iter().enumerate() {
                let a = i as f64 * std::f64::consts::TAU / 8.0;
                let pc = Point::new(c.x + a.cos() * s * 0.15, c.y + a.sin() * s * 0.15);
                fill(cx, col.with_alpha(0.72), Ellipse::new(pc, (s * 0.17, s * 0.09), a).to_path(0.1));
            }
        }
        IconKind::Studio => {
            fill(cx, white(0.97), RoundedRect::from_points(p(0.20, 0.40), p(0.80, 0.76), 5.0).to_path(0.1));
            let mut bar = BezPath::new();
            bar.move_to(p(0.20, 0.26));
            bar.line_to(p(0.78, 0.18));
            bar.line_to(p(0.80, 0.30));
            bar.line_to(p(0.22, 0.38));
            bar.close_path();
            fill(cx, white(0.97), bar);
            let mut play = BezPath::new();
            play.move_to(p(0.44, 0.48));
            play.line_to(p(0.60, 0.58));
            play.line_to(p(0.44, 0.68));
            play.close_path();
            fill(cx, rgb(94, 92, 230), play);
        }
        IconKind::Pixel => {
            for (i, col) in [rgb(255, 80, 120), rgb(255, 200, 60), rgb(60, 170, 255)].iter().enumerate() {
                let a = -std::f64::consts::FRAC_PI_2 + i as f64 * std::f64::consts::TAU / 3.0;
                let pc = Point::new(c.x + a.cos() * s * 0.11, c.y + 0.02 * s + a.sin() * s * 0.11);
                fill(cx, col.with_alpha(0.85), Circle::new(pc, s * 0.18).to_path(0.1));
            }
        }
    }
}

fn icon_bg(kind: IconKind) -> (Color, Color) {
    match kind {
        IconKind::Home => (rgb(255, 214, 90), rgb(255, 149, 0)),
        IconKind::Files => (rgb(110, 190, 255), rgb(10, 110, 245)),
        IconKind::Photos => (rgb(255, 255, 255), rgb(236, 236, 242)),
        IconKind::Studio => (rgb(160, 150, 255), rgb(88, 70, 220)),
        IconKind::Pixel => (rgb(255, 255, 255), rgb(232, 234, 242)),
    }
}

impl Node {
    pub fn width(&self) -> Option<f64> {
        match self {
            Node::Icon { .. } => Some(ICON),
            Node::Row(sp, kids) => Some(kids.iter().filter_map(|k| k.width()).sum::<f64>() + sp * kids.len().saturating_sub(1) as f64),
            Node::Glass { pad, child, .. } => child.width().map(|w| w + 2.0 * pad),
            _ => None,
        }
    }

    pub fn height(&self, w: f64) -> f64 {
        match self {
            Node::Col(sp, kids) => {
                kids.iter().map(|k| k.height(w)).sum::<f64>() + sp * kids.len().saturating_sub(1) as f64
            }
            Node::Row(_, kids) => kids.iter().map(|k| k.height(w)).fold(0.0, f64::max),
            Node::Text(_, size, ..) => size * 1.35,
            Node::Toggle { .. } => 34.0,
            Node::Slider { .. } => 56.0,
            Node::Swatches { .. } => 64.0,
            Node::Button { .. } => 50.0,
            Node::Icon { .. } => ICON,
            Node::Divider => 1.0,
            Node::Glass { pad, child, .. } => child.height(w - 2.0 * pad) + 2.0 * pad,
        }
    }

    pub fn draw(&self, cx: &mut Ctx, x: f64, y: f64, w: f64) {
        match self {
            Node::Col(sp, kids) => {
                let mut cy = y;
                for k in kids {
                    k.draw(cx, x, cy, w);
                    cy += k.height(w) + sp;
                }
            }
            Node::Row(sp, kids) => {
                let mut kx = x + (w - self.width().unwrap_or(w)) / 2.0;
                for k in kids {
                    let kw = k.width().unwrap_or(0.0);
                    k.draw(cx, kx, y, kw);
                    kx += kw + sp;
                }
            }
            Node::Text(t, size, weight, color) => cx.fonts.draw(cx.scene, t, *size, *weight, x, y, *color),
            Node::Divider => {
                cx.scene.fill(Fill::NonZero, Affine::IDENTITY, ink(0.10), None, &Rect::new(x, y, x + w, y + 1.0));
            }
            Node::Toggle { id, label, on } => {
                cx.fonts.draw(cx.scene, label, 17.0, Weight::Regular, x, y + 5.0, ink(0.92));
                let (t, v) = cx.anim.spring_with(&format!("toggle:{id}"), *on as u8 as f64, 260.0, 0.62);
                let (tw, th) = (56.0, 30.0);
                let track = Rect::new(x + w - tw, y + 2.0, x + w, y + 2.0 + th);
                let rr = track.to_rounded_rect(th / 2.0);
                let off = Gradient::new_linear((0.0, track.y0), (0.0, track.y1)).with_stops([ink(0.16), ink(0.09)]);
                cx.scene.fill(Fill::NonZero, Affine::IDENTITY, &off, None, &rr);
                let tc = t.clamp(0.0, 1.0);
                if tc > 0.001 {
                    let on = sheen(rgb(52, 199, 89).with_alpha(tc as f32), track.y0, track.y1, 0.25);
                    cx.scene.fill(Fill::NonZero, Affine::IDENTITY, &on, None, &rr);
                }
                // The knob stretches in the direction it travels.
                let stretch = (v.abs() * 0.05).min(10.0);
                let kx = track.x0 + 2.0 + t * (tw - 4.0 - 36.0);
                knob(cx, Rect::new(kx - stretch * 0.3, track.y0 + 2.0, kx + 36.0 + stretch * 0.7, track.y1 - 2.0), 1.0);
                cx.hits.push((Rect::new(x, y, x + w, y + 34.0), Hit::Toggle));
            }
            Node::Slider { id, label, value, min, max, enabled, unit } => {
                let a = if *enabled { 1.0 } else { 0.35 };
                cx.fonts.draw(cx.scene, label, LABEL, Weight::Regular, x, y, ink(0.62 * a));
                let v = format!("{value:.0}{unit}");
                let vw = cx.fonts.width(&v, LABEL, Weight::Semibold);
                cx.fonts.draw(cx.scene, &v, LABEL, Weight::Semibold, x + w - vw, y, ink(0.9 * a));
                let ty = y + 40.0;
                let span = w - 38.0;
                let active = cx.active == Some(*id);
                // Water-like: soft, under-damped follow; lift into glass while held.
                let (frac, vel) = cx.anim.spring_with(&format!("slider:{id}"), (value - min) / (max - min), 140.0, 0.48);
                let (lift, _) = cx.anim.spring_with(&format!("lift:{id}"), active as u8 as f64, 210.0, 0.58);
                let lift = lift.max(0.0);
                let kx = x + 19.0 + frac.clamp(-0.05, 1.05) * span;

                let track = RoundedRect::new(x, ty - 3.0, x + w, ty + 3.0, 3.0);
                cx.scene.fill(Fill::NonZero, Affine::IDENTITY, ink(0.12), None, &track);
                let fill = Gradient::new_linear((x, 0.0), (x + w, 0.0))
                    .with_stops([rgb(100, 210, 255).with_alpha(a), rgb(10, 132, 255).with_alpha(a)]);
                let fill_end = kx.clamp(x + 3.0, x + w);
                cx.scene.fill(Fill::NonZero, Affine::IDENTITY, &fill, None, &RoundedRect::new(x, ty - 3.0, fill_end, ty + 3.0, 3.0));

                // Shape: grows and rises when lifted; stretches along the motion, thins across it.
                let speed = (vel * span).abs();
                let stretch = (speed / 1100.0).min(0.55) * (0.35 + 0.65 * lift);
                let kw = 38.0 * (1.0 + 0.6 * lift) * (1.0 + stretch);
                let kh = 24.0 * (1.0 + 0.75 * lift) * (1.0 - 0.3 * stretch);
                let lean = (vel * span).signum() * stretch * 6.0;
                let ky = ty; // stays centered on the track while it grows into glass
                let kr = Rect::new(kx - kw / 2.0 - lean, ky - kh / 2.0, kx + kw / 2.0 - lean, ky + kh / 2.0);
                knob(cx, kr, (1.0 - lift * 1.6).clamp(0.0, 1.0) as f32);
                if lift > 0.01 {
                    cx.glass.push(GlassPanel { rect: kr, radius: kh / 2.0, overlay: true, strength: lift.min(1.0) });
                }
                if *enabled {
                    let r = Rect::new(x, ty - 20.0, x + w, ty + 18.0);
                    cx.hits.push((r, Hit::Slider(id, x + 19.0, x + w - 19.0, *min, *max)));
                }
            }
            Node::Swatches { id, label, colors, selected } => {
                cx.fonts.draw(cx.scene, label, LABEL, Weight::Regular, x, y, ink(0.62));
                let cy = y + 44.0;
                let gap = (w - 32.0) / (colors.len() - 1).max(1) as f64;
                for (i, c) in colors.iter().enumerate() {
                    let px = x + 16.0 + i as f64 * gap;
                    let (s, _) = cx.anim.spring_with(&format!("swatch:{id}:{i}"), (i == *selected) as u8 as f64, 240.0, 0.55);
                    if s > 0.01 {
                        let ring = Circle::new((px, cy), 15.5 + 3.5 * s);
                        cx.scene.stroke(&Stroke::new(2.0), Affine::IDENTITY, ink((0.75 * s).clamp(0.0, 1.0) as f32), None, &ring);
                    }
                    let rad = 13.0 * (1.0 + 0.08 * s);
                    let r = Rect::new(px - rad, cy - rad, px + rad, cy + rad);
                    shadow(cx, r, rad, 0.18, 3.0, 1.5);
                    let g = Gradient::new_radial((px - 4.0, cy - 5.0), 18.0)
                        .with_stops([lighter(*c, 0.35), *c, darker(*c, 0.12)]);
                    cx.scene.fill(Fill::NonZero, Affine::IDENTITY, &g, None, &Circle::new((px, cy), rad));
                    cx.hits.push((r.inflate(5.0, 5.0), Hit::Swatch(i)));
                }
            }
            Node::Button { id, label, color } => {
                let r = Rect::new(x, y, x + w, y + 50.0);
                let hover = r.contains(cx.mouse);
                let down = hover && cx.pressed == Some(id);
                let (s, _) = cx.anim.spring_with(&format!("press:{id}"), if down { 0.955 } else { 1.0 }, 320.0, 0.5);
                let h = cx.anim.spring(&format!("hover:{id}"), hover as u8 as f64);
                let c = r.center();
                let tf = Affine::translate((c.x, c.y)) * Affine::scale(s) * Affine::translate((-c.x, -c.y));
                let rr = r.to_rounded_rect(25.0);
                let sh = Rect::new(r.x0 + 10.0, r.y0 + 8.0, r.x1 - 10.0, r.y1 + 6.0);
                cx.scene.draw_blurred_rounded_rect(tf, sh, darker(*color, 0.2).with_alpha(0.35), 25.0, 12.0);
                let base = lighter(*color, 0.08 * h);
                cx.scene.fill(Fill::NonZero, tf, &sheen(base, r.y0, r.y1, 0.22), None, &rr);
                // Press glow that follows the pointer.
                if down {
                    let m = cx.mouse;
                    let gl = Gradient::new_radial((m.x, m.y), 70.0).with_stops([white(0.35), white(0.0)]);
                    cx.scene.fill(Fill::NonZero, tf, &gl, None, &rr);
                }
                let rim = Gradient::new_linear((0.0, r.y0), (0.0, r.y1)).with_stops([white(0.55), white(0.0), white(0.12)]);
                cx.scene.stroke(&Stroke::new(1.0), tf, &rim, None, &rr);
                let lw = cx.fonts.width(label, 17.0, Weight::Semibold);
                cx.fonts.draw_tf(cx.scene, label, 17.0, Weight::Semibold, tf, c.x - lw / 2.0, y + 25.0 - 17.0 * 0.7, white(1.0));
                cx.hits.push((r, Hit::Button(id)));
            }
            Node::Icon { id, kind } => {
                let r = Rect::new(x, y, x + ICON, y + ICON);
                let hover = r.contains(cx.mouse);
                let down = hover && cx.pressed == Some(id);
                let (lift, _) = cx.anim.spring_with(&format!("icon:{id}"), if down { 0.6 } else if hover { 1.0 } else { 0.0 }, 260.0, 0.55);
                let bc = Point::new(r.center().x, r.y1);
                let tf = Affine::translate((bc.x, bc.y - 4.0 * lift)) * Affine::scale(1.0 + 0.14 * lift) * Affine::translate((-bc.x, -bc.y));
                let rr = r.to_rounded_rect(ICON * 0.25);
                cx.scene.draw_blurred_rounded_rect(tf, Rect::new(r.x0 + 4.0, r.y0 + 6.0, r.x1 - 4.0, r.y1 + 3.0), rgb(0, 0, 0).with_alpha(0.20), 13.0, 5.0);
                let (top, bottom) = icon_bg(*kind);
                let g = Gradient::new_linear((0.0, r.y0), (0.0, r.y1)).with_stops([top, bottom]);
                cx.scene.fill(Fill::NonZero, tf, &g, None, &rr);
                icon_art(cx, *kind, r, tf);
                let gloss = Gradient::new_linear((0.0, r.y0), (0.0, r.center().y)).with_stops([white(0.28), white(0.0)]);
                cx.scene.fill(Fill::NonZero, tf, &gloss, None, &rr);
                cx.scene.stroke(&Stroke::new(0.5), tf, ink(0.10), None, &rr);
                cx.hits.push((r, Hit::Button(id)));
            }
            Node::Glass { id, pad, radius, child } => {
                let h = self.height(w);
                let r = Rect::new(x, y, x + w, y + h);
                cx.glass.push(GlassPanel { rect: r, radius: *radius, overlay: false, strength: 1.0 });
                cx.hits.push((r, Hit::Panel(id)));
                child.draw(cx, x + pad, y + pad, w - 2.0 * pad);
            }
        }
    }
}
