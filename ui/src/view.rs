//! ELO UI core: a declarative view tree that is laid out, animated and drawn every frame.
//! Glass panels are not painted here: they are registered and rendered by the Liquid Glass shader.

use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

use vello::Scene;
use vello::kurbo::{Affine, Arc, BezPath, Cap, Circle, Ellipse, Join, Point, Rect, RoundedRect, Shape, Stroke, Vec2};
use vello::peniko::{Color, Fill, Gradient, Mix};

use crate::text::{Fonts, Weight};

pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgba8(r, g, b, 255)
}

/// System settings (the Config app). Read everywhere through `settings()`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Settings {
    pub dark: bool,
    pub accent: usize,
    /// 0 = frosted, 1 = clear glass.
    pub translucency: f64,
    pub wallpaper: usize,
    pub dock_size: f64,
    pub magnify: bool,
    /// Extra scale of a dock icon under the pointer (0.25 = 25%).
    pub magnify_amount: f64,
    pub reduce_motion: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { dark: false, accent: 0, translucency: 0.6, wallpaper: 0, dock_size: 54.0, magnify: true, magnify_amount: 0.25, reduce_motion: false }
    }
}

thread_local! {
    static SETTINGS: std::cell::Cell<Settings> = std::cell::Cell::new(Settings::default());
}

pub fn settings() -> Settings {
    SETTINGS.with(|s| s.get())
}

pub fn set_settings(s: Settings) {
    SETTINGS.with(|c| c.set(s));
}

pub const ACCENTS: [(&str, Color); 6] = [
    ("Blue", rgb(10, 122, 255)),
    ("Teal", rgb(15, 157, 138)),
    ("Purple", rgb(140, 80, 230)),
    ("Pink", rgb(255, 55, 120)),
    ("Orange", rgb(255, 140, 20)),
    ("Graphite", rgb(110, 110, 122)),
];

/// The accent color chosen in Config.
pub fn accent() -> Color {
    ACCENTS[settings().accent.min(ACCENTS.len() - 1)].1
}

pub const GREEN: Color = rgb(52, 199, 89);
pub const RED: Color = rgb(255, 59, 48);

/// Primary text color: near-black in light mode, near-white in dark mode.
pub fn ink(a: f32) -> Color {
    if settings().dark { rgb(242, 242, 247).with_alpha(a) } else { rgb(22, 22, 28).with_alpha(a) }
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

fn ease(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A glass shape for the compositor (logical units until main scales it).
#[derive(Clone, Copy, Default)]
pub struct GlassPanel {
    pub rect: Rect,
    pub radius: f64,
    /// Overlay glass lenses the finished scene (wallpaper + panels + UI) instead of the wallpaper.
    pub overlay: bool,
    pub strength: f64,
    /// Drawn on its own instead of merging with neighbours (glass nested inside glass).
    pub solo: bool,
    /// Triangle instead of a rounded rectangle (radius = corner rounding).
    pub triangle: bool,
    /// Glass color: linear rgb + amount (overlay glass only).
    pub tint: [f64; 4],
}

#[derive(Clone, Copy)]
pub enum IconKind {
    Home,
    Files,
    Photos,
    Studio,
    Pixel,
    Browser,
    Settings,
}

#[derive(Clone, Copy)]
pub enum Style {
    Filled(Color),
    Tinted(Color),
    Glass,
    Plain(Color),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Busy {
    Idle,
    Loading,
    Done,
}

pub enum Node {
    Col(f64, Vec<Node>),
    /// Fixed-width children keep their width; the rest share the remaining space.
    Row(f64, Vec<Node>),
    Text(String, f64, Weight, Color),
    Section(String),
    Toggle { id: &'static str, label: String, on: bool },
    Slider { id: &'static str, label: String, value: f64, min: f64, max: f64, enabled: bool, unit: &'static str },
    Swatches { id: &'static str, label: String, colors: Vec<Color>, selected: usize },
    Button { id: &'static str, label: String, style: Style, busy: Busy },
    Segmented { id: &'static str, options: Vec<&'static str>, selected: usize },
    Checkbox { id: &'static str, index: usize, label: String, on: bool },
    Stepper { id: &'static str, label: String, value: i32 },
    Chips { id: &'static str, options: Vec<&'static str>, selected: Vec<bool> },
    Spinner,
    Ring { progress: Option<f64> },
    Bar { progress: Option<f64> },
    Dots,
    Icon { id: &'static str, kind: IconKind },
    /// Quick-toggle tile (Control Center): label, detail line, on/off.
    Tile { id: &'static str, label: String, detail: String, on: bool, color: Color },
    Divider,
    /// Empty area of a fixed height (e.g. where a hosted native app sits).
    Space(f64),
    /// A child with a fixed width (sidebars).
    Fixed(f64, Box<Node>),
    /// Sidebar item: (group id, index, label, selected).
    Nav { id: &'static str, index: usize, label: String, selected: bool },
    Glass { id: &'static str, pad: f64, radius: f64, width: Option<f64>, child: Box<Node> },
}

#[derive(Clone, Copy)]
pub enum Hit {
    Toggle(&'static str),
    /// id, track start x, track end x, min, max
    Slider(&'static str, f64, f64, f64, f64),
    Swatch(&'static str, usize),
    Button(&'static str),
    /// Generic tap on a part of a control: (control id, index).
    Tap(&'static str, usize),
    /// Empty area of a glass panel — dragging moves the panel.
    Panel(&'static str),
    /// Window control: (window id, 0 minimize | 1 maximize | 2 close).
    Win(&'static str, usize),
}

/// Spring animations keyed by name — every visual change eases instead of jumping.
#[derive(Default)]
pub struct Anim {
    vals: HashMap<String, (f64, f64)>,
    pub dt: f64,
    pub busy: bool,
}

impl Anim {
    /// Current value of an animation without advancing it.
    pub fn peek(&self, key: &str) -> f64 {
        self.vals.get(key).map_or(0.0, |v| v.0)
    }

    /// Spring with stiffness `k` and damping ratio `zeta`; returns (value, velocity).
    /// Low zeta overshoots and wobbles — used for the "water" feel.
    pub fn spring_with(&mut self, key: &str, target: f64, k: f64, zeta: f64) -> (f64, f64) {
        let dt = self.dt.min(1.0 / 30.0);
        // Reduce motion: stiff, fully damped springs — things move, but never bounce.
        let (k, zeta) = if settings().reduce_motion { (k * 3.0, zeta.max(1.0)) } else { (k, zeta) };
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
    /// Seconds since start, for looping animations (spinners, loaders).
    pub time: f64,
    /// Looping loaders only keep the screen redrawing while this is true.
    pub live: bool,
}

const LABEL: f64 = 15.0;
/// Dock icon size, from Config.
fn icon_size() -> f64 {
    settings().dock_size
}

fn shadow(cx: &mut Ctx, r: Rect, radius: f64, alpha: f32, blur: f64, dy: f64) {
    let s = Rect::new(r.x0, r.y0 + dy, r.x1, r.y1 + dy);
    cx.scene.draw_blurred_rounded_rect(Affine::IDENTITY, s, rgb(0, 0, 0).with_alpha(alpha), radius, blur);
}

/// White knob with a soft sheen and drop shadow (toggles, sliders, segmented control).
fn knob(cx: &mut Ctx, r: Rect, alpha: f32) {
    if alpha <= 0.005 {
        return;
    }
    let rad = (r.height() / 2.0).min(r.width() / 2.0);
    shadow(cx, r, rad, 0.20 * alpha, 4.0, 2.0);
    let g = Gradient::new_linear((0.0, r.y0), (0.0, r.y1)).with_stops([white(alpha), rgb(240, 240, 245).with_alpha(alpha)]);
    cx.scene.fill(Fill::NonZero, Affine::IDENTITY, &g, None, &r.to_rounded_rect(rad));
    cx.scene.stroke(&Stroke::new(0.5), Affine::IDENTITY, ink(0.06 * alpha), None, &r.to_rounded_rect(rad));
}

fn round_stroke(w: f64) -> Stroke {
    Stroke::new(w).with_caps(Cap::Round).with_join(Join::Round)
}

/// Check mark drawn progressively (t = 0..1).
fn check(cx: &mut Ctx, c: Point, size: f64, t: f64, color: Color, tf: Affine) {
    if t <= 0.0 {
        return;
    }
    let a = Point::new(c.x - size * 0.42, c.y + size * 0.02);
    let b = Point::new(c.x - size * 0.12, c.y + size * 0.32);
    let d = Point::new(c.x + size * 0.45, c.y - size * 0.34);
    let mut p = BezPath::new();
    p.move_to(a);
    p.line_to(a.lerp(b, (t / 0.4).min(1.0)));
    if t > 0.4 {
        p.line_to(b.lerp(d, (t - 0.4) / 0.6));
    }
    cx.scene.stroke(&round_stroke(size * 0.16), tf, color, None, &p);
}

fn spinner(cx: &mut Ctx, c: Point, r: f64, color: Color) {
    let n = 12;
    let head = cx.time * 12.0;
    for i in 0..n {
        let a = i as f64 / n as f64 * TAU - PI / 2.0;
        let age = (head - i as f64).rem_euclid(n as f64) / n as f64;
        let mut p = BezPath::new();
        p.move_to((c.x + a.cos() * r * 0.45, c.y + a.sin() * r * 0.45));
        p.line_to((c.x + a.cos() * r, c.y + a.sin() * r));
        let alpha = 0.15 + 0.85 * (1.0 - age);
        cx.scene.stroke(&round_stroke(r * 0.2), Affine::IDENTITY, color.with_alpha(color.components[3] * alpha as f32), None, &p);
    }
    cx.anim.busy |= cx.live;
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
            fill(cx, white(0.97), RoundedRect::from_points(p(0.31, 0.50), p(0.69, 0.78), 3.0).to_path(0.01));
            fill(cx, rgb(255, 140, 20), RoundedRect::from_points(p(0.44, 0.60), p(0.56, 0.78), 2.0).to_path(0.01));
        }
        IconKind::Files => {
            fill(cx, white(0.75), RoundedRect::from_points(p(0.20, 0.26), p(0.50, 0.40), 4.0).to_path(0.01));
            fill(cx, white(0.75), RoundedRect::from_points(p(0.20, 0.32), p(0.80, 0.74), 5.0).to_path(0.01));
            fill(cx, white(0.97), RoundedRect::from_points(p(0.20, 0.40), p(0.80, 0.76), 5.0).to_path(0.01));
        }
        IconKind::Photos => {
            let petals = [
                rgb(255, 196, 0), rgb(255, 128, 0), rgb(255, 59, 92), rgb(200, 70, 220),
                rgb(90, 110, 255), rgb(40, 180, 240), rgb(50, 200, 120), rgb(170, 220, 40),
            ];
            for (i, col) in petals.iter().enumerate() {
                let a = i as f64 * TAU / 8.0;
                let pc = Point::new(c.x + a.cos() * s * 0.15, c.y + a.sin() * s * 0.15);
                fill(cx, col.with_alpha(0.72), Ellipse::new(pc, (s * 0.17, s * 0.09), a).to_path(0.01));
            }
        }
        IconKind::Studio => {
            fill(cx, white(0.97), RoundedRect::from_points(p(0.20, 0.40), p(0.80, 0.76), 5.0).to_path(0.01));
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
        IconKind::Settings => {
            // Gear: a toothed ring around a hub.
            let mut g = BezPath::new();
            let teeth = 8;
            for i in 0..teeth * 2 {
                let a = i as f64 * PI / teeth as f64;
                let r = if i % 2 == 0 { s * 0.33 } else { s * 0.26 };
                let (a0, a1) = (a - PI / teeth as f64 * 0.45, a + PI / teeth as f64 * 0.45);
                let p0 = Point::new(c.x + a0.cos() * r, c.y + a0.sin() * r);
                let p1 = Point::new(c.x + a1.cos() * r, c.y + a1.sin() * r);
                if i == 0 {
                    g.move_to(p0);
                } else {
                    g.line_to(p0);
                }
                g.line_to(p1);
            }
            g.close_path();
            fill(cx, white(0.96), g);
            fill(cx, rgb(130, 132, 142), Circle::new(c, s * 0.12).to_path(0.01));
        }
        IconKind::Browser => {
            // Globe: outline, equator, two meridians.
            let st = Stroke::new(s * 0.045);
            let rr = s * 0.28;
            cx.scene.stroke(&st, tf, white(0.97), None, &Circle::new(c, rr));
            cx.scene.stroke(&st, tf, white(0.97), None, &Ellipse::new(c, (rr * 0.45, rr), 0.0));
            let mut eq = BezPath::new();
            eq.move_to((c.x - rr, c.y));
            eq.line_to((c.x + rr, c.y));
            eq.move_to((c.x - rr * 0.86, c.y - rr * 0.5));
            eq.line_to((c.x + rr * 0.86, c.y - rr * 0.5));
            eq.move_to((c.x - rr * 0.86, c.y + rr * 0.5));
            eq.line_to((c.x + rr * 0.86, c.y + rr * 0.5));
            cx.scene.stroke(&st, tf, white(0.97), None, &eq);
        }
        IconKind::Pixel => {
            for (i, col) in [rgb(255, 80, 120), rgb(255, 200, 60), rgb(60, 170, 255)].iter().enumerate() {
                let a = -PI / 2.0 + i as f64 * TAU / 3.0;
                let pc = Point::new(c.x + a.cos() * s * 0.11, c.y + 0.02 * s + a.sin() * s * 0.11);
                fill(cx, col.with_alpha(0.85), Circle::new(pc, s * 0.18).to_path(0.01));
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
        IconKind::Browser => (rgb(120, 200, 255), rgb(20, 110, 230)),
        IconKind::Settings => (rgb(190, 192, 200), rgb(120, 122, 132)),
    }
}

/// Press feedback shared by tappable controls: a springy scale around the center.
fn press_tf(cx: &mut Ctx, key: &str, r: Rect, down: bool) -> Affine {
    let (s, _) = cx.anim.spring_with(&format!("press:{key}"), if down { 0.955 } else { 1.0 }, 320.0, 0.5);
    let c = r.center();
    Affine::translate((c.x, c.y)) * Affine::scale(s) * Affine::translate((-c.x, -c.y))
}

impl Node {
    /// Fixed width, if the node has one.
    pub fn width(&self) -> Option<f64> {
        match self {
            Node::Icon { .. } => Some(icon_size()),
            Node::Fixed(w, _) => Some(*w),
            Node::Spinner | Node::Ring { .. } => Some(40.0),
            Node::Dots => Some(52.0),
            Node::Row(sp, kids) if kids.iter().all(|k| k.width().is_some()) => {
                Some(kids.iter().filter_map(|k| k.width()).sum::<f64>() + sp * kids.len().saturating_sub(1) as f64)
            }
            Node::Glass { width: Some(w), .. } => Some(*w),
            Node::Glass { pad, child, .. } => child.width().map(|w| w + 2.0 * pad),
            _ => None,
        }
    }

    fn row_widths(sp: f64, kids: &[Node], w: f64) -> Vec<f64> {
        let fixed: f64 = kids.iter().filter_map(|k| k.width()).sum();
        let flex = kids.iter().filter(|k| k.width().is_none()).count();
        let rest = (w - fixed - sp * kids.len().saturating_sub(1) as f64).max(0.0);
        kids.iter().map(|k| k.width().unwrap_or(rest / flex.max(1) as f64)).collect()
    }

    pub fn height(&self, w: f64) -> f64 {
        match self {
            Node::Col(sp, kids) => {
                kids.iter().map(|k| k.height(w)).sum::<f64>() + sp * kids.len().saturating_sub(1) as f64
            }
            Node::Row(sp, kids) => {
                let ws = Self::row_widths(*sp, kids, w);
                kids.iter().zip(ws).map(|(k, kw)| k.height(kw)).fold(0.0, f64::max)
            }
            Node::Text(_, size, ..) => size * 1.35,
            Node::Section(_) => 16.0,
            Node::Toggle { .. } => 34.0,
            Node::Slider { .. } => 56.0,
            Node::Swatches { .. } => 64.0,
            Node::Button { .. } => 46.0,
            Node::Segmented { .. } => 36.0,
            Node::Checkbox { .. } => 26.0,
            Node::Stepper { .. } => 56.0,
            Node::Chips { .. } => 34.0,
            Node::Spinner | Node::Ring { .. } | Node::Bar { .. } | Node::Dots => 40.0,
            Node::Icon { .. } => icon_size(),
            Node::Tile { .. } => 64.0,
            Node::Divider => 1.0,
            Node::Space(h) => *h,
            Node::Fixed(fw, child) => child.height(*fw),
            Node::Nav { .. } => 34.0,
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
                let ws = Self::row_widths(*sp, kids, w);
                let total: f64 = ws.iter().sum::<f64>() + sp * kids.len().saturating_sub(1) as f64;
                let mut kx = x + ((w - total) / 2.0).max(0.0);
                for (k, kw) in kids.iter().zip(ws) {
                    k.draw(cx, kx, y, kw);
                    kx += kw + sp;
                }
            }
            Node::Text(t, size, weight, color) => cx.fonts.draw(cx.scene, t, *size, *weight, x, y, *color),
            Node::Section(t) => cx.fonts.draw(cx.scene, t, 12.0, Weight::Semibold, x, y, ink(0.45)),
            Node::Space(_) => {}
            Node::Fixed(fw, child) => child.draw(cx, x, y, *fw),
            Node::Nav { id, index, label, selected } => {
                let r = Rect::new(x, y, x + w, y + 34.0);
                let hover = r.contains(cx.mouse) as u8 as f64;
                let (s, _) = cx.anim.spring_with(&format!("nav:{id}:{index}"), *selected as u8 as f64, 320.0, 0.8);
                let (h, _) = cx.anim.spring_with(&format!("navh:{id}:{index}"), hover, 400.0, 1.0);
                let rr = r.to_rounded_rect(10.0);
                if h > 0.01 {
                    cx.scene.fill(Fill::NonZero, Affine::IDENTITY, ink((0.06 * h) as f32), None, &rr);
                }
                if s > 0.01 {
                    cx.scene.fill(Fill::NonZero, Affine::IDENTITY, &sheen(accent().with_alpha(s.min(1.0) as f32), r.y0, r.y1, 0.15), None, &rr);
                }
                let fg = mix(ink(0.85), white(1.0), s);
                cx.fonts.draw(cx.scene, label, 14.0, if *selected { Weight::Semibold } else { Weight::Regular }, x + 12.0, y + 8.0, fg);
                cx.hits.push((r, Hit::Tap(id, *index)));
            }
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
                    let on = sheen(GREEN.with_alpha(tc as f32), track.y0, track.y1, 0.25);
                    cx.scene.fill(Fill::NonZero, Affine::IDENTITY, &on, None, &rr);
                }
                // The knob stretches in the direction it travels.
                let stretch = (v.abs() * 0.05).min(10.0);
                let kx = track.x0 + 2.0 + t * (tw - 4.0 - 36.0);
                knob(cx, Rect::new(kx - stretch * 0.3, track.y0 + 2.0, kx + 36.0 + stretch * 0.7, track.y1 - 2.0), 1.0);
                cx.hits.push((Rect::new(x, y, x + w, y + 34.0), Hit::Toggle(id)));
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
                // Water-like: soft, under-damped follow; turns into glass while held.
                let (frac, vel) = cx.anim.spring_with(&format!("slider:{id}"), (value - min) / (max - min), 140.0, 0.48);
                let (lift, _) = cx.anim.spring_with(&format!("lift:{id}"), active as u8 as f64, 210.0, 0.58);
                let lift = lift.max(0.0);
                let kx = x + 19.0 + frac.clamp(-0.05, 1.05) * span;

                let track = RoundedRect::new(x, ty - 3.0, x + w, ty + 3.0, 3.0);
                cx.scene.fill(Fill::NonZero, Affine::IDENTITY, ink(0.12), None, &track);
                let fill = Gradient::new_linear((x, 0.0), (x + w, 0.0))
                    .with_stops([lighter(accent(), 0.45).with_alpha(a), accent().with_alpha(a)]);
                let fill_end = kx.clamp(x + 3.0, x + w);
                cx.scene.fill(Fill::NonZero, Affine::IDENTITY, &fill, None, &RoundedRect::new(x, ty - 3.0, fill_end, ty + 3.0, 3.0));

                let speed = (vel * span).abs();
                let stretch = (speed / 1100.0).min(0.55) * (0.35 + 0.65 * lift);
                let kw = 38.0 * (1.0 + 0.6 * lift) * (1.0 + stretch);
                let kh = 24.0 * (1.0 + 0.75 * lift) * (1.0 - 0.3 * stretch);
                let lean = (vel * span).signum() * stretch * 6.0;
                let kr = Rect::new(kx - kw / 2.0 - lean, ty - kh / 2.0, kx + kw / 2.0 - lean, ty + kh / 2.0);
                knob(cx, kr, (1.0 - lift * 1.6).clamp(0.0, 1.0) as f32);
                if lift > 0.01 {
                    cx.glass.push(GlassPanel { rect: kr, radius: kh / 2.0, overlay: true, strength: lift.min(1.0), solo: false, ..Default::default() });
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
                    cx.hits.push((r.inflate(5.0, 5.0), Hit::Swatch(id, i)));
                }
            }
            Node::Button { id, label, style, busy } => {
                let r = Rect::new(x, y, x + w, y + 46.0);
                let down = r.contains(cx.mouse) && cx.pressed == Some(id);
                let tf = press_tf(cx, id, r, down);
                let rr = r.to_rounded_rect(23.0);
                let fg = match *style {
                    Style::Filled(c) => {
                        let sh = Rect::new(r.x0 + 10.0, r.y0 + 8.0, r.x1 - 10.0, r.y1 + 5.0);
                        cx.scene.draw_blurred_rounded_rect(tf, sh, darker(c, 0.2).with_alpha(0.30), 23.0, 10.0);
                        cx.scene.fill(Fill::NonZero, tf, &sheen(c, r.y0, r.y1, 0.22), None, &rr);
                        let rim = Gradient::new_linear((0.0, r.y0), (0.0, r.y1)).with_stops([white(0.5), white(0.0), white(0.1)]);
                        cx.scene.stroke(&Stroke::new(1.0), tf, &rim, None, &rr);
                        white(1.0)
                    }
                    Style::Tinted(c) => {
                        let g = Gradient::new_linear((0.0, r.y0), (0.0, r.y1)).with_stops([c.with_alpha(0.18), c.with_alpha(0.12)]);
                        cx.scene.fill(Fill::NonZero, tf, &g, None, &rr);
                        darker(c, 0.05)
                    }
                    Style::Glass => {
                        let gr = tf.transform_rect_bbox(r);
                        cx.glass.push(GlassPanel { rect: gr, radius: gr.height() / 2.0, overlay: false, strength: 1.0, solo: true, ..Default::default() });
                        ink(0.88)
                    }
                    Style::Plain(c) => c,
                };
                let c = r.center();
                let (dt, _) = cx.anim.spring_with(&format!("done:{id}"), (*busy == Busy::Done) as u8 as f64, 220.0, 0.6);
                match busy {
                    Busy::Loading => spinner(cx, c, 10.0, fg),
                    Busy::Done => {
                        let lw = cx.fonts.width("Done", 17.0, Weight::Semibold);
                        let x0 = c.x - (lw + 26.0) / 2.0;
                        check(cx, Point::new(x0 + 9.0, c.y), 16.0, dt, fg, tf);
                        cx.fonts.draw_tf(cx.scene, "Done", 17.0, Weight::Semibold, tf, x0 + 26.0, y + 23.0 - 17.0 * 0.7, fg);
                    }
                    Busy::Idle => {
                        let lw = cx.fonts.width(label, 17.0, Weight::Semibold);
                        cx.fonts.draw_tf(cx.scene, label, 17.0, Weight::Semibold, tf, c.x - lw / 2.0, y + 23.0 - 17.0 * 0.7, fg);
                    }
                }
                cx.hits.push((r, Hit::Button(id)));
            }
            Node::Segmented { id, options, selected } => {
                let r = Rect::new(x, y, x + w, y + 36.0);
                let g = Gradient::new_linear((0.0, r.y0), (0.0, r.y1)).with_stops([ink(0.10), ink(0.06)]);
                cx.scene.fill(Fill::NonZero, Affine::IDENTITY, &g, None, &r.to_rounded_rect(18.0));
                let n = options.len() as f64;
                let seg = (w - 4.0) / n;
                let (pos, vel) = cx.anim.spring_with(&format!("seg:{id}"), *selected as f64, 190.0, 0.58);
                // Moving fast, the thumb stretches and turns into glass; at rest it is a white pill.
                let fluid = ((vel * seg).abs() / 700.0).min(1.0);
                let cxp = x + 2.0 + seg * (pos + 0.5);
                let tw = seg * (1.0 + 0.35 * fluid);
                let th = 32.0 * (1.0 + 0.25 * fluid);
                let tr = Rect::new(cxp - tw / 2.0, y + 18.0 - th / 2.0, cxp + tw / 2.0, y + 18.0 + th / 2.0);
                knob(cx, tr, (1.0 - fluid * 1.5).clamp(0.0, 1.0) as f32);
                if fluid > 0.02 {
                    cx.glass.push(GlassPanel { rect: tr, radius: th / 2.0, overlay: true, strength: fluid, solo: false, ..Default::default() });
                }
                for (i, o) in options.iter().enumerate() {
                    let sx = x + 2.0 + seg * i as f64;
                    let wt = if i == *selected { Weight::Semibold } else { Weight::Regular };
                    let tw = cx.fonts.width(o, 14.0, wt);
                    cx.fonts.draw(cx.scene, o, 14.0, wt, sx + (seg - tw) / 2.0, y + 9.0, ink(if i == *selected { 0.95 } else { 0.6 }));
                    cx.hits.push((Rect::new(sx, y, sx + seg, y + 36.0), Hit::Tap(id, i)));
                }
            }
            Node::Checkbox { id, index, label, on } => {
                let b = Rect::new(x, y + 2.0, x + 22.0, y + 24.0);
                let (t, _) = cx.anim.spring_with(&format!("check:{id}:{index}"), *on as u8 as f64, 240.0, 0.6);
                let lw = cx.fonts.width(label, 15.0, Weight::Regular);
                let area = Rect::new(x - 4.0, y - 2.0, x + 36.0 + lw, y + 28.0);
                let down = cx.pressed == Some(id) && area.contains(cx.mouse);
                let tf = press_tf(cx, &format!("{id}{index}"), b, down);
                let rr = b.to_rounded_rect(7.0);
                let tc = t.clamp(0.0, 1.0);
                cx.scene.stroke(&Stroke::new(1.5), tf, ink(0.28 * (1.0 - tc) as f32), None, &rr);
                if t > 0.01 {
                    let s = 0.6 + 0.4 * t.min(1.2);
                    let c = b.center();
                    let tf2 = tf * Affine::translate((c.x, c.y)) * Affine::scale(s) * Affine::translate((-c.x, -c.y));
                    cx.scene.fill(Fill::NonZero, tf2, &sheen(accent().with_alpha(tc as f32), b.y0, b.y1, 0.25), None, &rr);
                    check(cx, c, 13.0, ((t - 0.3) / 0.7).clamp(0.0, 1.0), white(1.0), tf);
                }
                cx.fonts.draw(cx.scene, label, 15.0, Weight::Regular, x + 32.0, y + 3.0, ink(0.88));
                cx.hits.push((area, Hit::Tap(id, *index)));
            }
            Node::Stepper { id, label, value } => {
                cx.fonts.draw(cx.scene, label, LABEL, Weight::Regular, x, y, ink(0.62));
                let r = Rect::new(x, y + 22.0, x + 132.0, y + 56.0);
                let g = Gradient::new_linear((0.0, r.y0), (0.0, r.y1)).with_stops([ink(0.10), ink(0.06)]);
                cx.scene.fill(Fill::NonZero, Affine::IDENTITY, &g, None, &r.to_rounded_rect(17.0));
                let (shown, _) = cx.anim.spring_with(&format!("step:{id}"), *value as f64, 260.0, 0.55);
                let pop = 1.0 + ((shown - *value as f64).abs() * 0.6).min(0.25);
                let txt = value.to_string();
                let tw = cx.fonts.width(&txt, 17.0, Weight::Semibold);
                let c = r.center();
                let tf = Affine::translate((c.x, c.y)) * Affine::scale(pop) * Affine::translate((-c.x, -c.y));
                cx.fonts.draw_tf(cx.scene, &txt, 17.0, Weight::Semibold, tf, c.x - tw / 2.0, r.y0 + 6.0, ink(0.92));
                for i in 0..2usize {
                    let bx = if i == 0 { r.x0 + 22.0 } else { r.x1 - 22.0 };
                    let br = Rect::new(bx - 20.0, r.y0, bx + 20.0, r.y1);
                    let down = cx.pressed == Some(id) && br.contains(cx.mouse);
                    let tf = press_tf(cx, &format!("{id}{i}"), br, down);
                    let mut p = BezPath::new();
                    p.move_to((bx - 6.0, c.y));
                    p.line_to((bx + 6.0, c.y));
                    if i == 1 {
                        p.move_to((bx, c.y - 6.0));
                        p.line_to((bx, c.y + 6.0));
                    }
                    cx.scene.stroke(&round_stroke(2.2), tf, ink(0.8), None, &p);
                    cx.hits.push((br, Hit::Tap(id, i)));
                }
            }
            Node::Chips { id, options, selected } => {
                let mut cxp = x;
                for (i, o) in options.iter().enumerate() {
                    let tw = cx.fonts.width(o, 14.0, Weight::Semibold);
                    let r = Rect::new(cxp, y, cxp + tw + 28.0, y + 34.0);
                    let (t, _) = cx.anim.spring_with(&format!("chip:{id}:{i}"), selected[i] as u8 as f64, 240.0, 0.6);
                    let t = t.clamp(0.0, 1.0);
                    let down = cx.pressed == Some(id) && r.contains(cx.mouse);
                    let tf = press_tf(cx, &format!("{id}{i}"), r, down);
                    let rr = r.to_rounded_rect(17.0);
                    cx.scene.fill(Fill::NonZero, tf, mix(ink(0.07), accent().with_alpha(0.18), t), None, &rr);
                    let fg = mix(ink(0.75), darker(accent(), 0.05), t);
                    cx.fonts.draw_tf(cx.scene, o, 14.0, Weight::Semibold, tf, cxp + 14.0, y + 8.0, fg);
                    cx.hits.push((r, Hit::Tap(id, i)));
                    cxp = r.x1 + 8.0;
                }
            }
            Node::Spinner => spinner(cx, Point::new(x + 20.0, y + 20.0), 14.0, ink(0.7)),
            Node::Ring { progress } => {
                let c = Point::new(x + 20.0, y + 20.0);
                cx.scene.stroke(&Stroke::new(4.0), Affine::IDENTITY, ink(0.10), None, &Circle::new(c, 16.0));
                let (start, sweep) = match progress {
                    Some(p) => (-PI / 2.0, TAU * p.clamp(0.0, 1.0)),
                    None => (cx.time * 5.0, (0.9 + 0.7 * (cx.time * 2.2).sin()) * PI),
                };
                if sweep > 0.001 {
                    let arc = Arc::new(c, (16.0, 16.0), start, sweep, 0.0);
                    cx.scene.stroke(&round_stroke(4.0), Affine::IDENTITY, accent(), None, &arc);
                }
                cx.anim.busy |= cx.live;
            }
            Node::Bar { progress } => {
                let ty = y + 20.0;
                let track = RoundedRect::new(x, ty - 3.0, x + w, ty + 3.0, 3.0);
                cx.scene.fill(Fill::NonZero, Affine::IDENTITY, ink(0.10), None, &track);
                let (a, b) = match progress {
                    Some(p) => (0.0, p.clamp(0.0, 1.0)),
                    None => {
                        let t = (cx.time * 0.6).fract();
                        (ease((t - 0.25) / 0.75), ease(t / 0.7))
                    }
                };
                if b > a {
                    let g = Gradient::new_linear((x, 0.0), (x + w, 0.0)).with_stops([lighter(accent(), 0.45), accent()]);
                    cx.scene.push_layer(Fill::NonZero, Mix::Normal, 1.0, Affine::IDENTITY, &track);
                    cx.scene.fill(Fill::NonZero, Affine::IDENTITY, &g, None, &RoundedRect::new(x + w * a, ty - 3.0, x + w * b, ty + 3.0, 3.0));
                    cx.scene.pop_layer();
                }
                cx.anim.busy |= cx.live;
            }
            Node::Dots => {
                for i in 0..3 {
                    let up = (cx.time * 5.0 - i as f64 * 0.7).sin().max(0.0);
                    let c = Point::new(x + 10.0 + i as f64 * 16.0, y + 24.0 - up * 8.0);
                    cx.scene.fill(Fill::NonZero, Affine::IDENTITY, ink((0.35 + 0.5 * up) as f32), None, &Circle::new(c, 5.0));
                }
                cx.anim.busy |= cx.live;
            }
            Node::Tile { id, label, detail, on, color } => {
                let r = Rect::new(x, y, x + w, y + 64.0);
                let down = cx.pressed == Some(id) && r.contains(cx.mouse);
                let tf = press_tf(cx, id, r, down);
                let (t, _) = cx.anim.spring_with(&format!("tile:{id}"), *on as u8 as f64, 300.0, 0.8);
                let t = t.clamp(0.0, 1.0);
                let rr = r.to_rounded_rect(18.0);
                let off = Gradient::new_linear((0.0, r.y0), (0.0, r.y1)).with_stops([ink(0.08), ink(0.05)]);
                cx.scene.fill(Fill::NonZero, tf, &off, None, &rr);
                if t > 0.01 {
                    cx.scene.fill(Fill::NonZero, tf, &sheen(color.with_alpha(t as f32), r.y0, r.y1, 0.2), None, &rr);
                }
                let dot = Point::new(r.x0 + 22.0, r.center().y);
                cx.scene.fill(Fill::NonZero, tf, mix(ink(0.15), white(0.95), t), None, &Circle::new(dot, 9.0));
                cx.scene.fill(Fill::NonZero, tf, mix(white(0.9), *color, t), None, &Circle::new(dot, 4.0));
                let fg = mix(ink(0.9), white(1.0), t);
                cx.fonts.draw_tf(cx.scene, label, 14.0, Weight::Semibold, tf, r.x0 + 40.0, r.y0 + 13.0, fg);
                cx.fonts.draw_tf(cx.scene, detail, 12.0, Weight::Regular, tf, r.x0 + 40.0, r.y0 + 33.0, fg.with_alpha(fg.components[3] * 0.75));
                cx.hits.push((r, Hit::Toggle(id)));
            }
            Node::Icon { id, kind } => {
                let icon = icon_size();
                let r = Rect::new(x, y, x + icon, y + icon);
                let hover = r.contains(cx.mouse);
                let down = hover && cx.pressed == Some(id);
                let (lift, _) = cx.anim.spring_with(&format!("icon:{id}"), if down { 0.6 } else if hover { 1.0 } else { 0.0 }, 260.0, 0.55);
                let bc = Point::new(r.center().x, r.y1);
                let grow = if settings().magnify { settings().magnify_amount } else { 0.0 };
                let tf = Affine::translate((bc.x, bc.y - 4.0 * lift * (grow / 0.14).min(2.0))) * Affine::scale(1.0 + grow * lift) * Affine::translate((-bc.x, -bc.y));
                let rr = r.to_rounded_rect(icon * 0.25);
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
            Node::Glass { id, pad, radius, child, .. } => {
                let h = self.height(w);
                let r = Rect::new(x, y, x + w, y + h);
                cx.glass.push(GlassPanel { rect: r, radius: *radius, overlay: false, strength: 1.0, solo: false, ..Default::default() });
                cx.hits.push((r, Hit::Panel(id)));
                child.draw(cx, x + pad, y + pad, w - 2.0 * pad);
            }
        }
    }
}

pub const CTRL_RED: Color = rgb(255, 84, 76);
pub const CTRL_YELLOW: Color = rgb(255, 196, 46);
pub const CTRL_GREEN: Color = rgb(44, 204, 112);

/// Window controls: one small red dot in the top-right corner. On hover a green square
/// and a yellow triangle slide out from behind it (fast, ~120 ms).
/// Left to right: minimize (triangle), maximize/restore (square), close (circle).
pub fn window_controls(cx: &mut Ctx, win: &'static str, panel: Rect) {
    const D: f64 = 12.0;
    const GAP: f64 = 20.0;
    let red = Point::new(panel.x1 - 22.0, panel.y0 + 22.0);
    let open_now = cx.anim.peek(&format!("wc:{win}")) > 0.5;
    let reach = if open_now { 2.0 * GAP + D } else { D };
    let zone = Rect::new(red.x - reach, red.y - D, red.x + D, red.y + D);
    let (e, _) = cx.anim.spring_with(&format!("wc:{win}"), zone.contains(cx.mouse) as u8 as f64, 900.0, 1.0);
    let e = e.clamp(0.0, 1.0);

    let dot = |cx: &mut Ctx, at: Point, color: Color, alpha: f32, shape: u8| {
        let fill = Gradient::new_linear((0.0, at.y - D / 2.0), (0.0, at.y + D / 2.0))
            .with_stops([lighter(color, 0.2).with_alpha(alpha), darker(color, 0.06).with_alpha(alpha)]);
        let path = match shape {
            0 => {
                let mut t = BezPath::new();
                t.move_to((at.x - D * 0.55, at.y - D * 0.38));
                t.line_to((at.x + D * 0.55, at.y - D * 0.38));
                t.line_to((at.x, at.y + D * 0.52));
                t.close_path();
                t
            }
            1 => RoundedRect::new(at.x - D / 2.0 + 0.5, at.y - D / 2.0 + 0.5, at.x + D / 2.0 - 0.5, at.y + D / 2.0 - 0.5, 2.5).to_path(0.01),
            _ => Circle::new(at, D / 2.0).to_path(0.01),
        };
        let stroke = Stroke::new(0.75).with_join(Join::Round);
        cx.scene.fill(Fill::NonZero, Affine::IDENTITY, &fill, None, &path);
        cx.scene.stroke(&stroke, Affine::IDENTITY, darker(color, 0.25).with_alpha(alpha * 0.6), None, &path);
    };

    if e > 0.01 {
        let a = e as f32;
        dot(cx, Point::new(red.x - 2.0 * GAP * e, red.y), CTRL_YELLOW, a, 0);
        dot(cx, Point::new(red.x - GAP * e, red.y), CTRL_GREEN, a, 1);
    }
    dot(cx, red, CTRL_RED, 1.0, 2);
    let hit = |x: f64| Rect::new(x - GAP / 2.0, red.y - D, x + GAP / 2.0, red.y + D);
    if e > 0.8 {
        cx.hits.push((hit(red.x - 2.0 * GAP), Hit::Win(win, 0)));
        cx.hits.push((hit(red.x - GAP), Hit::Win(win, 1)));
    }
    cx.hits.push((hit(red.x), Hit::Win(win, 2)));
}

/// Iridescent soap-film rim and highlight for a bubble of radius r.
pub fn bubble_rim(cx: &mut Ctx, c: Point, r: f64, alpha: f32) {
    if alpha <= 0.01 || r <= 1.0 {
        return;
    }
    let film = Gradient::new_sweep(c, 0.0, TAU as f32).with_stops([
        rgb(255, 140, 200).with_alpha(alpha * 0.55),
        rgb(140, 200, 255).with_alpha(alpha * 0.55),
        rgb(160, 255, 200).with_alpha(alpha * 0.45),
        rgb(255, 230, 140).with_alpha(alpha * 0.55),
        rgb(255, 140, 200).with_alpha(alpha * 0.55),
    ]);
    cx.scene.stroke(&Stroke::new(2.5), Affine::IDENTITY, &film, None, &Circle::new(c, r - 1.5));
    let arc = Arc::new(c, (r * 0.72, r * 0.72), PI * 1.08, PI * 0.32, 0.0);
    cx.scene.stroke(&round_stroke(r * 0.07), Affine::IDENTITY, white(alpha * 0.75), None, &arc);
}

/// Bubble popping: a thin ring flies out and breaks into tiny drops that fall and fade (t = 0..1).
pub fn bubble_pop(cx: &mut Ctx, c: Point, r: f64, t: f64) {
    if !(0.0..1.0).contains(&t) {
        return;
    }
    let fade = (1.0 - t) as f32;
    let ring_r = r * (1.0 + 0.6 * ease(t * 2.0));
    if t < 0.5 {
        let a = (1.0 - t * 2.0) as f32;
        let film = Gradient::new_sweep(c, 0.0, TAU as f32).with_stops([
            rgb(255, 150, 210).with_alpha(a * 0.7),
            rgb(140, 210, 255).with_alpha(a * 0.7),
            rgb(170, 255, 210).with_alpha(a * 0.6),
            rgb(255, 230, 150).with_alpha(a * 0.7),
            rgb(255, 150, 210).with_alpha(a * 0.7),
        ]);
        cx.scene.stroke(&Stroke::new(2.0 * (1.0 - t * 2.0) + 0.3), Affine::IDENTITY, &film, None, &Circle::new(c, ring_r));
    }
    let palette = [rgb(255, 170, 220), rgb(160, 215, 255), rgb(180, 255, 220), rgb(255, 235, 170)];
    for i in 0..22 {
        let a = i as f64 / 22.0 * TAU + 0.3 * (i % 3) as f64;
        let speed = 0.8 + 0.5 * ((i * 7) % 5) as f64 / 5.0;
        let dist = r * (0.9 + 0.9 * speed * ease(t * 1.4));
        let p = Point::new(c.x + a.cos() * dist, c.y + a.sin() * dist + 90.0 * t * t);
        let size = (3.2 - 2.0 * t) * (0.6 + 0.4 * speed);
        cx.scene.fill(Fill::NonZero, Affine::IDENTITY, palette[i % 4].with_alpha(fade * 0.9), None, &Circle::new(p, size.max(0.3)));
        cx.scene.fill(Fill::NonZero, Affine::IDENTITY, white(fade * 0.8), None, &Circle::new(p - Vec2::new(size * 0.3, size * 0.3), size * 0.35));
    }
    cx.anim.busy = true;
}
/// The Elo mark: two interlocked rings — a link.
pub fn logo(cx: &mut Ctx, c: Point, size: f64, color: Color) {
    let r = size * 0.32;
    let w = size * 0.11;
    let (a, b) = (Point::new(c.x - r * 0.55, c.y), Point::new(c.x + r * 0.55, c.y));
    let ring = Stroke::new(w);
    // Left ring in ink, right ring in the Elo teal; the left one passes over the right
    // at the bottom crossing and under it at the top, so they read as linked.
    cx.scene.stroke(&ring, Affine::IDENTITY, color, None, &Circle::new(a, r));
    cx.scene.stroke(&ring, Affine::IDENTITY, TEAL, None, &Circle::new(b, r));
    cx.scene.stroke(&ring, Affine::IDENTITY, color, None, &Arc::new(a, (r, r), PI * 0.08, PI * 0.42, 0.0));
}

/// Elo identity accent.
pub const TEAL: Color = rgb(15, 157, 138);

fn wifi_icon(cx: &mut Ctx, c: Point, color: Color) {
    for (i, r) in [3.0, 6.5, 10.0].iter().enumerate() {
        if i == 0 {
            cx.scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &Circle::new((c.x, c.y + 4.0), 1.8));
            continue;
        }
        let arc = Arc::new((c.x, c.y + 4.0), (*r, *r), -PI * 0.75, PI * 0.5, 0.0);
        cx.scene.stroke(&round_stroke(1.7), Affine::IDENTITY, color, None, &arc);
    }
}

fn sound_icon(cx: &mut Ctx, c: Point, color: Color) {
    let mut p = BezPath::new();
    p.move_to((c.x - 7.0, c.y - 2.5));
    p.line_to((c.x - 4.0, c.y - 2.5));
    p.line_to((c.x, c.y - 6.0));
    p.line_to((c.x, c.y + 6.0));
    p.line_to((c.x - 4.0, c.y + 2.5));
    p.line_to((c.x - 7.0, c.y + 2.5));
    p.close_path();
    cx.scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &p);
    for r in [3.5, 7.0] {
        let arc = Arc::new((c.x + 1.0, c.y), (r, r), -PI * 0.3, PI * 0.6, 0.0);
        cx.scene.stroke(&round_stroke(1.5), Affine::IDENTITY, color, None, &arc);
    }
}

fn control_icon(cx: &mut Ctx, c: Point, color: Color) {
    for (dy, knob_x) in [(-3.5, 3.0), (3.5, -3.0)] {
        let pill = RoundedRect::new(c.x - 7.0, c.y + dy - 2.5, c.x + 7.0, c.y + dy + 2.5, 2.5);
        cx.scene.stroke(&Stroke::new(1.3), Affine::IDENTITY, color, None, &pill);
        cx.scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &Circle::new((c.x + knob_x, c.y + dy), 2.5));
    }
}

pub const MENU_H: f64 = 32.0;

/// Top menu bar: Elo mark and menus on the left, status and clock on the right.
/// Returns the glass panel for the bar (it merges with windows that touch it).
pub fn menu_bar(cx: &mut Ctx, w: f64, app: &str, clock: &str) {
    let bar = Rect::new(6.0, 6.0, w - 6.0, 6.0 + MENU_H);
    cx.glass.push(GlassPanel { rect: bar, radius: 12.0, overlay: false, strength: 1.0, solo: false, ..Default::default() });
    let cy = bar.center().y;
    logo(cx, Point::new(bar.x0 + 24.0, cy), 22.0, ink(0.9));
    let mut x = bar.x0 + 46.0;
    for (i, item) in [app, "File", "Edit", "View", "Window", "Help"].iter().enumerate() {
        let wt = if i == 0 { Weight::Bold } else { Weight::Regular };
        let tw = cx.fonts.width(item, 14.0, wt);
        let r = Rect::new(x - 8.0, bar.y0 + 4.0, x + tw + 8.0, bar.y1 - 4.0);
        let (h, _) = cx.anim.spring_with(&format!("menu:{i}"), r.contains(cx.mouse) as u8 as f64, 600.0, 1.0);
        if h > 0.01 {
            cx.scene.fill(Fill::NonZero, Affine::IDENTITY, ink((0.08 * h) as f32), None, &r.to_rounded_rect(7.0));
        }
        cx.fonts.draw(cx.scene, item, 14.0, wt, x, cy - 9.5, ink(0.9));
        x += tw + 18.0;
    }
    let cw = cx.fonts.width(clock, 14.0, Weight::Semibold);
    let mut rx = bar.x1 - 16.0 - cw;
    cx.fonts.draw(cx.scene, clock, 14.0, Weight::Semibold, rx, cy - 9.5, ink(0.9));
    rx -= 26.0;
    control_icon(cx, Point::new(rx, cy), ink(0.85));
    cx.hits.push((Rect::new(rx - 13.0, bar.y0, rx + 13.0, bar.y1), Hit::Button("cc")));
    rx -= 30.0;
    sound_icon(cx, Point::new(rx, cy), ink(0.85));
    rx -= 30.0;
    wifi_icon(cx, Point::new(rx, cy), ink(0.85));
}