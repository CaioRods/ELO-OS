//! ELO UI core: a declarative view tree that is laid out, animated and drawn every frame.

use std::collections::HashMap;

use vello::Scene;
use vello::kurbo::{Affine, Circle, Point, Rect, RoundedRect, Stroke};
use vello::peniko::{Color, Fill, Gradient};

use crate::text::{Fonts, Weight};

pub const ACCENT: Color = Color::from_rgba8(61, 123, 255, 255);
const GREEN: Color = Color::from_rgba8(52, 199, 89, 255);

pub fn white(a: f32) -> Color {
    Color::from_rgba8(255, 255, 255, 255).with_alpha(a)
}

pub fn mix(a: Color, b: Color, t: f64) -> Color {
    let t = t.clamp(0.0, 1.0) as f32;
    let (x, y) = (a.components, b.components);
    Color::new([0, 1, 2, 3].map(|i| x[i] + (y[i] - x[i]) * t))
}

pub enum Node {
    Col(f64, Vec<Node>),
    Text(String, f64, Weight, Color),
    Toggle { id: &'static str, label: String, on: bool },
    Slider { id: &'static str, label: String, value: f64, min: f64, max: f64, enabled: bool, unit: &'static str },
    Swatches { id: &'static str, label: String, colors: Vec<Color>, selected: usize },
    Button { id: &'static str, label: String, prominent: bool },
    Divider,
    Glass { pad: f64, radius: f64, child: Box<Node> },
}

#[derive(Clone, Copy)]
pub enum Hit {
    Toggle(&'static str),
    /// id, track start x, track end x, min, max
    Slider(&'static str, f64, f64, f64, f64),
    Swatch(&'static str, usize),
    Button(&'static str),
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
    pub mouse: Point,
    pub pressed: Option<&'static str>,
}

const LABEL: f64 = 15.0;

impl Node {
    pub fn height(&self, w: f64) -> f64 {
        match self {
            Node::Col(sp, kids) => {
                kids.iter().map(|k| k.height(w)).sum::<f64>() + sp * kids.len().saturating_sub(1) as f64
            }
            Node::Text(_, size, ..) => size * 1.35,
            Node::Toggle { .. } => 36.0,
            Node::Slider { .. } => 58.0,
            Node::Swatches { .. } => 66.0,
            Node::Button { .. } => 50.0,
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
            Node::Text(t, size, weight, color) => cx.fonts.draw(cx.scene, t, *size, *weight, x, y, *color),
            Node::Divider => {
                cx.scene.fill(Fill::NonZero, Affine::IDENTITY, white(0.12), None, &Rect::new(x, y, x + w, y + 1.0));
            }
            Node::Toggle { id, label, on } => {
                cx.fonts.draw(cx.scene, label, 17.0, Weight::Regular, x, y + 6.0, white(0.95));
                let t = cx.anim.spring(&format!("toggle:{id}"), *on as u8 as f64);
                let (tw, th) = (52.0, 32.0);
                let track = Rect::new(x + w - tw, y + 2.0, x + w, y + 2.0 + th);
                let fill = mix(white(0.18), GREEN, t);
                cx.scene.fill(Fill::NonZero, Affine::IDENTITY, fill, None, &track.to_rounded_rect(th / 2.0));
                let kx = track.x0 + 16.0 + t * (tw - 32.0);
                let knob = Circle::new((kx, track.y0 + th / 2.0), 13.0);
                let sh = Rect::new(kx - 13.0, track.y0 + 5.0, kx + 13.0, track.y0 + 31.0);
                cx.scene.draw_blurred_rounded_rect(Affine::IDENTITY, sh, Color::BLACK.with_alpha(0.3), 13.0, 3.0);
                cx.scene.fill(Fill::NonZero, Affine::IDENTITY, white(1.0), None, &knob);
                cx.hits.push((Rect::new(x, y, x + w, y + 36.0), Hit::Toggle(id)));
            }
            Node::Slider { id, label, value, min, max, enabled, unit } => {
                let a = if *enabled { 1.0 } else { 0.4 };
                cx.fonts.draw(cx.scene, label, LABEL, Weight::Regular, x, y, white(0.7 * a));
                let v = format!("{value:.0}{unit}");
                let vw = cx.fonts.width(&v, LABEL, Weight::Semibold);
                cx.fonts.draw(cx.scene, &v, LABEL, Weight::Semibold, x + w - vw, y, white(0.95 * a));
                let ty = y + 40.0;
                let frac = cx.anim.spring(&format!("slider:{id}"), (value - min) / (max - min));
                let track = RoundedRect::new(x, ty - 3.0, x + w, ty + 3.0, 3.0);
                cx.scene.fill(Fill::NonZero, Affine::IDENTITY, white(0.16), None, &track);
                let kx = x + 12.0 + frac * (w - 24.0);
                let filled = RoundedRect::new(x, ty - 3.0, kx, ty + 3.0, 3.0);
                cx.scene.fill(Fill::NonZero, Affine::IDENTITY, ACCENT.with_alpha(a), None, &filled);
                let sh = Rect::new(kx - 12.0, ty - 9.0, kx + 12.0, ty + 15.0);
                cx.scene.draw_blurred_rounded_rect(Affine::IDENTITY, sh, Color::BLACK.with_alpha(0.35 * a), 12.0, 3.0);
                cx.scene.fill(Fill::NonZero, Affine::IDENTITY, white(a), None, &Circle::new((kx, ty), 12.0));
                if *enabled {
                    let r = Rect::new(x, ty - 18.0, x + w, ty + 18.0);
                    cx.hits.push((r, Hit::Slider(id, x + 12.0, x + w - 12.0, *min, *max)));
                }
            }
            Node::Swatches { id, label, colors, selected } => {
                cx.fonts.draw(cx.scene, label, LABEL, Weight::Regular, x, y, white(0.7));
                let cy = y + 46.0;
                let gap = (w - 32.0) / (colors.len() - 1).max(1) as f64;
                for (i, c) in colors.iter().enumerate() {
                    let cxp = x + 16.0 + i as f64 * gap;
                    let s = cx.anim.spring(&format!("swatch:{id}:{i}"), (i == *selected) as u8 as f64);
                    if s > 0.01 {
                        let ring = Circle::new((cxp, cy), 15.0 + 4.0 * s);
                        cx.scene.stroke(&Stroke::new(2.0), Affine::IDENTITY, white(0.9 * s as f32), None, &ring);
                    }
                    cx.scene.fill(Fill::NonZero, Affine::IDENTITY, *c, None, &Circle::new((cxp, cy), 13.0));
                    let r = Rect::new(cxp - 18.0, cy - 18.0, cxp + 18.0, cy + 18.0);
                    cx.hits.push((r, Hit::Swatch(id, i)));
                }
            }
            Node::Button { id, label, prominent } => {
                let r = Rect::new(x, y, x + w, y + 50.0);
                let hover = r.contains(cx.mouse);
                let down = hover && cx.pressed == Some(id);
                let s = cx.anim.spring(&format!("press:{id}"), if down { 0.96 } else { 1.0 });
                let h = cx.anim.spring(&format!("hover:{id}"), hover as u8 as f64);
                let c = r.center();
                let tf = Affine::translate((c.x, c.y)) * Affine::scale(s) * Affine::translate((-c.x, -c.y));
                let base = if *prominent { ACCENT } else { white(0.14) };
                let fill = mix(base, white(1.0), 0.12 * h);
                cx.scene.fill(Fill::NonZero, tf, fill, None, &r.to_rounded_rect(15.0));
                let lw = cx.fonts.width(label, 17.0, Weight::Semibold);
                let ly = y + 25.0 - 17.0 * 0.7;
                cx.fonts.draw_tf(cx.scene, label, 17.0, Weight::Semibold, tf, c.x - lw / 2.0, ly, white(1.0));
                cx.hits.push((r, Hit::Button(id)));
            }
            Node::Glass { pad, radius, child } => {
                let h = self.height(w);
                let r = Rect::new(x, y, x + w, y + h);
                // Shadow, frosted fill with a top highlight, hairline border.
                let sh = Rect::new(x + 8.0, y + 18.0, x + w - 8.0, y + h + 10.0);
                cx.scene.draw_blurred_rounded_rect(Affine::IDENTITY, sh, Color::BLACK.with_alpha(0.45), *radius, 28.0);
                let rr = r.to_rounded_rect(*radius);
                cx.scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgba8(20, 22, 40, 120), None, &rr);
                let g = Gradient::new_linear((x, y), (x, y + h)).with_stops([white(0.20), white(0.06), white(0.03)]);
                cx.scene.fill(Fill::NonZero, Affine::IDENTITY, &g, None, &rr);
                let border = Gradient::new_linear((x, y), (x + w, y + h)).with_stops([white(0.45), white(0.08), white(0.25)]);
                cx.scene.stroke(&Stroke::new(1.0), Affine::IDENTITY, &border, None, &rr);
                child.draw(cx, x + pad, y + pad, w - 2.0 * pad);
            }
        }
    }
}
