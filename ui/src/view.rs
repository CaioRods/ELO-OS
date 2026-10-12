//! ELO UI core: a declarative view tree that is laid out, animated and drawn every frame.
//! Glass panels are not painted here: they are registered and rendered by the Liquid Glass shader.

use std::collections::HashMap;

use vello::Scene;
use vello::kurbo::{Affine, Circle, Point, Rect, RoundedRect, Stroke};
use vello::peniko::{Color, Fill, Gradient};

use crate::text::{Fonts, Weight};

pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgba8(r, g, b, 255)
}

/// Primary text color (near-black, never pure black).
pub fn ink(a: f32) -> Color {
    rgb(28, 28, 32).with_alpha(a)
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

pub enum Node {
    Col(f64, Vec<Node>),
    Row(f64, Vec<Node>),
    Text(String, f64, Weight, Color),
    Toggle { id: &'static str, label: String, on: bool },
    Slider { id: &'static str, label: String, value: f64, min: f64, max: f64, enabled: bool, unit: &'static str },
    Swatches { id: &'static str, label: String, colors: Vec<Color>, selected: usize },
    Button { id: &'static str, label: String, color: Color },
    Icon { id: &'static str, glyph: String, color: Color },
    Divider,
    Glass { id: &'static str, pad: f64, radius: f64, child: Box<Node> },
}

#[derive(Clone, Copy)]
pub enum Hit {
    Toggle(&'static str),
    /// id, track start x, track end x, min, max
    Slider(&'static str, f64, f64, f64, f64),
    Swatch(&'static str, usize),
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
    pub fn spring(&mut self, key: &str, target: f64) -> f64 {
        let dt = self.dt.min(1.0 / 30.0);
        let e = self.vals.entry(key.to_string()).or_insert((target, 0.0));
        let (k, d) = (300.0, 2.0 * 300f64.sqrt() * 0.82);
        let steps = (dt / 0.004).ceil().max(1.0) as usize;
        let h = dt / steps as f64;
        for _ in 0..steps {
            let a = k * (target - e.0) - d * e.1;
            e.1 += a * h;
            e.0 += e.1 * h;
        }
        if (target - e.0).abs() > 1e-3 || e.1.abs() > 1e-3 {
            self.busy = true;
        } else {
            *e = (target, 0.0);
        }
        e.0
    }
}

pub struct Ctx<'a> {
    pub scene: &'a mut Scene,
    pub fonts: &'a Fonts,
    pub anim: &'a mut Anim,
    pub hits: Vec<(Rect, Hit)>,
    /// Glass panels to be rendered by the shader: (rect, corner radius), logical units.
    pub glass: Vec<(Rect, f64)>,
    pub mouse: Point,
    pub pressed: Option<&'static str>,
}

const LABEL: f64 = 15.0;
const ICON: f64 = 54.0;

fn shadow(cx: &mut Ctx, r: Rect, radius: f64, alpha: f32, blur: f64, dy: f64) {
    let s = Rect::new(r.x0, r.y0 + dy, r.x1, r.y1 + dy);
    cx.scene.draw_blurred_rounded_rect(Affine::IDENTITY, s, rgb(0, 0, 0).with_alpha(alpha), radius, blur);
}

/// White knob with a soft sheen and drop shadow (toggles and sliders).
fn knob(cx: &mut Ctx, r: Rect) {
    let rad = r.height() / 2.0;
    shadow(cx, r, rad, 0.22, 4.0, 2.0);
    let g = Gradient::new_linear((0.0, r.y0), (0.0, r.y1)).with_stops([white(1.0), rgb(242, 242, 246)]);
    cx.scene.fill(Fill::NonZero, Affine::IDENTITY, &g, None, &r.to_rounded_rect(rad));
    cx.scene.stroke(&Stroke::new(0.5), Affine::IDENTITY, ink(0.06), None, &r.to_rounded_rect(rad));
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
                let mut cx_ = x + (w - self.width().unwrap_or(w)) / 2.0;
                for k in kids {
                    let kw = k.width().unwrap_or(0.0);
                    k.draw(cx, cx_, y, kw);
                    cx_ += kw + sp;
                }
            }
            Node::Text(t, size, weight, color) => cx.fonts.draw(cx.scene, t, *size, *weight, x, y, *color),
            Node::Divider => {
                cx.scene.fill(Fill::NonZero, Affine::IDENTITY, ink(0.08), None, &Rect::new(x, y, x + w, y + 1.0));
            }
            Node::Toggle { id, label, on } => {
                cx.fonts.draw(cx.scene, label, 17.0, Weight::Regular, x, y + 5.0, ink(0.92));
                let t = cx.anim.spring(&format!("toggle:{id}"), *on as u8 as f64);
                let (tw, th) = (56.0, 30.0);
                let track = Rect::new(x + w - tw, y + 2.0, x + w, y + 2.0 + th);
                let rr = track.to_rounded_rect(th / 2.0);
                let off = Gradient::new_linear((0.0, track.y0), (0.0, track.y1)).with_stops([ink(0.14), ink(0.08)]);
                cx.scene.fill(Fill::NonZero, Affine::IDENTITY, &off, None, &rr);
                if t > 0.001 {
                    let on = sheen(rgb(52, 199, 89).with_alpha(t as f32), track.y0, track.y1, 0.25);
                    cx.scene.fill(Fill::NonZero, Affine::IDENTITY, &on, None, &rr);
                }
                let kx = track.x0 + 2.0 + t * (tw - 4.0 - 36.0);
                knob(cx, Rect::new(kx, track.y0 + 2.0, kx + 36.0, track.y1 - 2.0));
                cx.hits.push((Rect::new(x, y, x + w, y + 34.0), Hit::Toggle(id)));
            }
            Node::Slider { id, label, value, min, max, enabled, unit } => {
                let a = if *enabled { 1.0 } else { 0.35 };
                cx.fonts.draw(cx.scene, label, LABEL, Weight::Regular, x, y, ink(0.6 * a));
                let v = format!("{value:.0}{unit}");
                let vw = cx.fonts.width(&v, LABEL, Weight::Semibold);
                cx.fonts.draw(cx.scene, &v, LABEL, Weight::Semibold, x + w - vw, y, ink(0.9 * a));
                let ty = y + 40.0;
                let frac = cx.anim.spring(&format!("slider:{id}"), (value - min) / (max - min));
                let track = RoundedRect::new(x, ty - 3.0, x + w, ty + 3.0, 3.0);
                cx.scene.fill(Fill::NonZero, Affine::IDENTITY, ink(0.10), None, &track);
                let kx = x + 19.0 + frac * (w - 38.0);
                let fill = Gradient::new_linear((x, 0.0), (x + w, 0.0))
                    .with_stops([rgb(100, 210, 255).with_alpha(a), rgb(10, 132, 255).with_alpha(a)]);
                cx.scene.fill(Fill::NonZero, Affine::IDENTITY, &fill, None, &RoundedRect::new(x, ty - 3.0, kx, ty + 3.0, 3.0));
                knob(cx, Rect::new(kx - 19.0, ty - 12.0, kx + 19.0, ty + 12.0));
                if *enabled {
                    let r = Rect::new(x, ty - 18.0, x + w, ty + 18.0);
                    cx.hits.push((r, Hit::Slider(id, x + 19.0, x + w - 19.0, *min, *max)));
                }
            }
            Node::Swatches { id, label, colors, selected } => {
                cx.fonts.draw(cx.scene, label, LABEL, Weight::Regular, x, y, ink(0.6));
                let cy = y + 44.0;
                let gap = (w - 32.0) / (colors.len() - 1).max(1) as f64;
                for (i, c) in colors.iter().enumerate() {
                    let px = x + 16.0 + i as f64 * gap;
                    let s = cx.anim.spring(&format!("swatch:{id}:{i}"), (i == *selected) as u8 as f64);
                    if s > 0.01 {
                        let ring = Circle::new((px, cy), 15.5 + 3.5 * s);
                        cx.scene.stroke(&Stroke::new(2.0), Affine::IDENTITY, ink(0.75 * s as f32), None, &ring);
                    }
                    let r = Rect::new(px - 13.0, cy - 13.0, px + 13.0, cy + 13.0);
                    shadow(cx, r, 13.0, 0.18, 3.0, 1.5);
                    let g = Gradient::new_radial((px - 4.0, cy - 5.0), 18.0)
                        .with_stops([lighter(*c, 0.35), *c, darker(*c, 0.12)]);
                    cx.scene.fill(Fill::NonZero, Affine::IDENTITY, &g, None, &Circle::new((px, cy), 13.0));
                    cx.hits.push((r.inflate(5.0, 5.0), Hit::Swatch(id, i)));
                }
            }
            Node::Button { id, label, color } => {
                let r = Rect::new(x, y, x + w, y + 50.0);
                let hover = r.contains(cx.mouse);
                let down = hover && cx.pressed == Some(id);
                let s = cx.anim.spring(&format!("press:{id}"), if down { 0.965 } else { 1.0 });
                let h = cx.anim.spring(&format!("hover:{id}"), hover as u8 as f64);
                let c = r.center();
                let tf = Affine::translate((c.x, c.y)) * Affine::scale(s) * Affine::translate((-c.x, -c.y));
                let rr = r.to_rounded_rect(25.0);
                let sh = Rect::new(r.x0 + 10.0, r.y0 + 8.0, r.x1 - 10.0, r.y1 + 6.0);
                cx.scene.draw_blurred_rounded_rect(tf, sh, darker(*color, 0.2).with_alpha(0.35), 25.0, 12.0);
                let base = lighter(*color, 0.08 * h);
                cx.scene.fill(Fill::NonZero, tf, &sheen(base, r.y0, r.y1, 0.22), None, &rr);
                let rim = Gradient::new_linear((0.0, r.y0), (0.0, r.y1)).with_stops([white(0.55), white(0.0), white(0.12)]);
                cx.scene.stroke(&Stroke::new(1.0), tf, &rim, None, &rr);
                let lw = cx.fonts.width(label, 17.0, Weight::Semibold);
                cx.fonts.draw_tf(cx.scene, label, 17.0, Weight::Semibold, tf, c.x - lw / 2.0, y + 25.0 - 17.0 * 0.7, white(1.0));
                cx.hits.push((r, Hit::Button(id)));
            }
            Node::Icon { id, glyph, color } => {
                let r = Rect::new(x, y, x + ICON, y + ICON);
                let hover = r.contains(cx.mouse);
                let lift = cx.anim.spring(&format!("icon:{id}"), if hover { 1.0 } else { 0.0 });
                let tf = Affine::translate((r.center().x, r.y1)) * Affine::scale(1.0 + 0.12 * lift)
                    * Affine::translate((-r.center().x, -r.y1 + 3.0 * -lift));
                let rr = r.to_rounded_rect(ICON * 0.24);
                cx.scene.draw_blurred_rounded_rect(tf, Rect::new(r.x0 + 4.0, r.y0 + 6.0, r.x1 - 4.0, r.y1 + 3.0), rgb(0, 0, 0).with_alpha(0.22), 13.0, 5.0);
                let g = Gradient::new_linear((0.0, r.y0), (0.0, r.y1)).with_stops([lighter(*color, 0.35), *color, darker(*color, 0.15)]);
                cx.scene.fill(Fill::NonZero, tf, &g, None, &rr);
                let gloss = Gradient::new_linear((0.0, r.y0), (0.0, r.center().y)).with_stops([white(0.35), white(0.0)]);
                cx.scene.fill(Fill::NonZero, tf, &gloss, None, &rr);
                let gw = cx.fonts.width(glyph, 24.0, Weight::Bold);
                cx.fonts.draw_tf(cx.scene, glyph, 24.0, Weight::Bold, tf, r.center().x - gw / 2.0, r.center().y - 16.0, white(0.97));
                cx.hits.push((r, Hit::Button(id)));
            }
            Node::Glass { id, pad, radius, child } => {
                let h = self.height(w);
                let r = Rect::new(x, y, x + w, y + h);
                cx.glass.push((r, *radius));
                cx.hits.push((r, Hit::Panel(id)));
                child.draw(cx, x + pad, y + pad, w - 2.0 * pad);
            }
        }
    }
}
