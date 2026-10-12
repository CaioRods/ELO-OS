//! ELO UI prototype: Bedroom panel, UI Kit and dock in Liquid Glass, rendered on the GPU.
//!
//! Frame pipeline:
//!   wallpaper ──Vello──▶ bg layer (2x) + blur layer (1/2 res)
//!   controls  ──Vello──▶ ui layer (2x, transparent)
//!   glass.wgsl combines them: blur + refraction + specular per glass panel, 2x → 1x downsample.

mod compositor;
mod host;
mod text;
mod view;
mod wallpaper;
mod app;
mod config;

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Instant;

use vello::kurbo::{Affine, Point, Rect, Vec2};
use vello::peniko::{Blob, Color, ImageAlphaType, ImageBrush, ImageData, ImageFormat};
use vello::util::{RenderContext, RenderSurface};
use vello::wgpu::{self, CurrentSurfaceTexture};
use vello::{AaConfig, AaSupport, RenderParams, Renderer, RendererOptions, Scene};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

use compositor::{Compositor, SUPERSAMPLE};
use text::{Fonts, Weight};
use vello::peniko::{Fill, Mix};
use view::{Anim, Busy, Ctx, GlassPanel, Hit, IconKind, MENU_H, Node, RED, Style, TEAL, accent, bubble_pop, bubble_rim, ink, menu_bar, rgb, settings, window_controls};

const LEDS: [(&str, Color); 6] = [
    ("blue", rgb(10, 132, 255)),
    ("purple", rgb(175, 82, 222)),
    ("red", rgb(255, 69, 58)),
    ("green", rgb(48, 209, 88)),
    ("warm", rgb(255, 176, 84)),
    ("white", rgb(236, 238, 245)),
];

const CARD_W: f64 = 400.0;
const KIT_W: f64 = 760.0;
const CC_W: f64 = 340.0;
const APP_W: f64 = 440.0;
const CONFIG_W: f64 = 760.0;

fn win_width(id: &str) -> f64 {
    match id {
        "card" => CARD_W,
        "kit" => KIT_W,
        "app" => APP_W,
        "config" => CONFIG_W,
        _ => CHROME_W,
    }
}

/// Window for an Elo program's view: its title, then the view body.
fn app_window(elo: &mut app::EloApp, width: f64) -> Node {
    let mut items = vec![Node::Text(elo.title.clone(), 30.0, Weight::Bold, ink(0.95))];
    items.extend(elo.body());
    Node::Glass { id: "app", pad: 26.0, radius: 34.0, width: Some(width), child: Box::new(Node::Col(16.0, items)) }
}
const CHROME_W: f64 = 1100.0;
const CHROME_H: f64 = 600.0;
/// Title row + paddings of a hosted-app window, around the native content.
const HOST_PAD: f64 = 8.0;
const HOST_TITLE: f64 = 13.0 * 1.35 + 6.0;

/// App state — what `state` declares in Elo:
///   state acOn = false, state temp = 24, state led = blue
struct Bedroom {
    ac_on: bool,
    temp: f64,
    led: usize,
    last: String,
}

impl Bedroom {
    /// The view body — mirrors the Elo source in examples/bedroom_ui.elo.
    fn body(&self, width: f64) -> Node {
        Node::Glass {
            id: "card",
            pad: 26.0,
            radius: 34.0,
            width: Some(width),
            child: Box::new(Node::Col(18.0, vec![
                Node::Col(2.0, vec![
                    Node::Text("Bedroom".into(), 30.0, Weight::Bold, ink(0.95)),
                    Node::Text("Elo Home · 2 devices".into(), 14.0, Weight::Regular, ink(0.55)),
                ]),
                Node::Divider,
                Node::Toggle { id: "ac", label: "Air conditioner".into(), on: self.ac_on },
                Node::Slider {
                    id: "temp", label: "Temperature".into(), value: self.temp,
                    min: 16.0, max: 30.0, enabled: self.ac_on, unit: "°C",
                },
                Node::Swatches {
                    id: "led", label: "LED color".into(),
                    colors: LEDS.iter().map(|l| l.1).collect(), selected: self.led,
                },
                Node::Button { id: "sleep", label: "Sleep mode".into(), style: Style::Filled(accent()), busy: Busy::Idle },
                Node::Text(self.last.clone(), 13.0, Weight::Regular, ink(0.5)),
            ])),
        }
    }

    fn command(&mut self, cmd: String) {
        println!("{cmd}");
        self.last = cmd;
    }

    fn ac_cmd(&mut self) {
        let s = if self.ac_on { format!("on, {:.0}°C", self.temp) } else { "off".into() };
        self.command(format!("→ casa.bedroom.ac = {s}"));
    }

    fn led_cmd(&mut self) {
        self.command(format!("→ casa.bedroom.led = {}", LEDS[self.led].0));
    }
}

/// State of the UI Kit showcase.
struct Kit {
    seg: usize,
    checks: [bool; 3],
    guests: i32,
    chips: [bool; 5],
    wifi: bool,
    bt: bool,
    volume: f64,
    sync: Busy,
    sync_at: Instant,
}

impl Kit {
    fn tick(&mut self) {
        let t = self.sync_at.elapsed().as_secs_f64();
        match self.sync {
            Busy::Loading if t > 2.2 => {
                self.sync = Busy::Done;
                self.sync_at = Instant::now();
            }
            Busy::Done if t > 2.5 => self.sync = Busy::Idle,
            _ => {}
        }
    }

    fn body(&self, time: f64, width: f64) -> Node {
        let btn = |id, label: &str, style| Node::Button { id, label: label.into(), style, busy: Busy::Idle };
        let progress = (time * 0.25).fract();
        Node::Glass {
            id: "kit",
            pad: 28.0,
            radius: 34.0,
            width: Some(width),
            child: Box::new(Node::Col(18.0, vec![
                Node::Col(2.0, vec![
                    Node::Text("UI Kit".into(), 30.0, Weight::Bold, ink(0.95)),
                    Node::Text("Elo components · live and interactive".into(), 14.0, Weight::Regular, ink(0.55)),
                ]),
                Node::Divider,
                Node::Section("BUTTONS".into()),
                Node::Row(12.0, vec![
                    btn("primary", "Continue", Style::Filled(accent())),
                    btn("tinted", "Secondary", Style::Tinted(accent())),
                    btn("glass", "Glass", Style::Glass),
                    btn("delete", "Delete", Style::Filled(RED)),
                ]),
                Node::Row(12.0, vec![
                    Node::Button { id: "sync", label: "Sync now".into(), style: Style::Filled(rgb(52, 170, 90)), busy: self.sync },
                    btn("plain", "Learn more", Style::Plain(accent())),
                ]),
                Node::Section("SELECTION".into()),
                Node::Segmented { id: "seg", options: vec!["Day", "Week", "Month", "Year"], selected: self.seg },
                Node::Row(20.0, vec![
                    Node::Checkbox { id: "check", index: 0, label: "Sync photos".into(), on: self.checks[0] },
                    Node::Checkbox { id: "check", index: 1, label: "Notifications".into(), on: self.checks[1] },
                    Node::Checkbox { id: "check", index: 2, label: "Location".into(), on: self.checks[2] },
                ]),
                Node::Chips {
                    id: "chips",
                    options: vec!["Living room", "Bedroom", "Kitchen", "Office", "Garden"],
                    selected: self.chips.to_vec(),
                },
                Node::Row(40.0, vec![
                    Node::Toggle { id: "wifi", label: "Wi-Fi".into(), on: self.wifi },
                    Node::Toggle { id: "bt", label: "Bluetooth".into(), on: self.bt },
                ]),
                Node::Row(40.0, vec![
                    Node::Stepper { id: "step", label: "Guests".into(), value: self.guests },
                    Node::Slider { id: "vol", label: "Volume".into(), value: self.volume, min: 0.0, max: 100.0, enabled: true, unit: "%" },
                ]),
                Node::Section("LOADING".into()),
                Node::Row(28.0, vec![
                    Node::Spinner,
                    Node::Ring { progress: None },
                    Node::Ring { progress: Some(progress) },
                    Node::Dots,
                    Node::Bar { progress: None },
                ]),
            ])),
        }
    }
}

fn dock() -> Node {
    let icon = |id, kind| Node::Icon { id, kind };
    Node::Glass {
        id: "dock",
        pad: 10.0,
        radius: 30.0,
        width: None,
        child: Box::new(Node::Row(12.0, vec![
            icon("home", IconKind::Home),
            icon("browser", IconKind::Browser),
            icon("files", IconKind::Files),
            icon("photos", IconKind::Photos),
            icon("studio", IconKind::Studio),
            icon("pixel", IconKind::Pixel),
            icon("settings", IconKind::Settings),
        ])),
    }
}

// ── Windows: open / minimize (soap bubble) / close / maximize ───────────────────────

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Open,
    /// Started at, and whether it is a minimize (bubble pop) or a close (quick shrink).
    Closing(Instant, bool),
    Hidden,
    Opening(Instant),
}

#[derive(Clone, Copy)]
struct Win {
    phase: Phase,
    maximized: bool,
}

impl Default for Win {
    fn default() -> Self {
        Win { phase: Phase::Open, maximized: false }
    }
}

/// How a window looks at one instant of its open/close animation.
struct Morph {
    /// 0 = a round bubble, 1 = the full panel.
    k: f64,
    /// Bubble size, as a fraction of BUBBLE.
    bubble: f64,
    /// Opacity of the window content.
    alpha: f64,
    /// Opacity of the soap-film rim.
    rim: f64,
    /// Progress of the pop burst, once the bubble bursts.
    pop: Option<f64>,
}

const BUBBLE: f64 = 70.0;
const OPEN_DUR: f64 = 0.85;
const MIN_DUR: f64 = 1.0;
const CLOSE_DUR: f64 = 0.3;
const POP_AT: f64 = 0.55;

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Overshoots a little before settling — the "inflating" feel.
fn back_out(t: f64) -> f64 {
    let (c1, t) = (1.70158, t.clamp(0.0, 1.0) - 1.0);
    1.0 + (c1 + 1.0) * t * t * t + c1 * t * t
}

impl Win {
    fn morph(&self, now: Instant) -> Option<Morph> {
        Some(match self.phase {
            Phase::Open => Morph { k: 1.0, bubble: 1.0, alpha: 1.0, rim: 0.0, pop: None },
            Phase::Hidden => return None,
            Phase::Opening(t0) => {
                let t = (now - t0).as_secs_f64() / OPEN_DUR;
                if t < 0.35 {
                    // A bubble blows up out of nothing...
                    Morph { k: 0.0, bubble: back_out(t / 0.35), alpha: 0.0, rim: 1.0, pop: None }
                } else {
                    // ...then stretches into the window and the content fades in.
                    let s = (t - 0.35) / 0.65;
                    Morph { k: back_out(s), bubble: 1.0, alpha: smooth((s - 0.3) / 0.7), rim: 1.0 - smooth(s * 2.0), pop: None }
                }
            }
            Phase::Closing(t0, true) => {
                let t = (now - t0).as_secs_f64() / MIN_DUR;
                if t < 0.4 {
                    // The window gathers itself into a soap bubble...
                    let s = t / 0.4;
                    Morph { k: 1.0 - smooth(s), bubble: 1.0, alpha: 1.0 - smooth(s * 2.5), rim: smooth(s), pop: None }
                } else if t < POP_AT {
                    // ...wobbles for a moment...
                    let wob = 1.0 + 0.05 * ((t - 0.4) * 70.0).sin();
                    Morph { k: 0.0, bubble: wob, alpha: 0.0, rim: 1.0, pop: None }
                } else {
                    // ...and pops.
                    Morph { k: 0.0, bubble: 0.0, alpha: 0.0, rim: 0.0, pop: Some((t - POP_AT) / (1.0 - POP_AT)) }
                }
            }
            Phase::Closing(t0, false) => {
                let t = (now - t0).as_secs_f64() / CLOSE_DUR;
                Morph { k: 1.0 - smooth(t), bubble: 1.0 - smooth(t), alpha: 1.0 - smooth(t * 1.5), rim: 0.0, pop: None }
            }
        })
    }

    fn advance(&mut self, now: Instant) {
        self.phase = match self.phase {
            Phase::Opening(t0) if (now - t0).as_secs_f64() > OPEN_DUR => Phase::Open,
            Phase::Closing(t0, true) if (now - t0).as_secs_f64() > MIN_DUR => Phase::Hidden,
            Phase::Closing(t0, false) if (now - t0).as_secs_f64() > CLOSE_DUR => Phase::Hidden,
            p => p,
        };
    }
}

/// Menu-bar clock, e.g. "Seg 12 out  10:42".
fn clock_text() -> String {
    use chrono::{Datelike, Timelike};
    let now = chrono::Local::now();
    const DAYS: [&str; 7] = ["Seg", "Ter", "Qua", "Qui", "Sex", "Sáb", "Dom"];
    const MONTHS: [&str; 12] = ["jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez"];
    format!(
        "{} {} {}   {:02}:{:02}",
        DAYS[now.weekday().num_days_from_monday() as usize],
        now.day(),
        MONTHS[now.month0() as usize],
        now.hour(),
        now.minute()
    )
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// Draws a window at any point of its morph between bubble and panel.
fn draw_window(cx: &mut Ctx, node: &Node, rect: Rect, m: &Morph, id: &'static str) {
    let (g0, h0) = (cx.glass.len(), cx.hits.len());
    cx.scene.push_layer(Fill::NonZero, Mix::Normal, m.alpha.clamp(0.0, 1.0) as f32, Affine::IDENTITY, &rect.inflate(300.0, 300.0));
    node.draw(cx, rect.x0, rect.y0, rect.width());
    cx.scene.pop_layer();

    let full = m.k > 0.995 && m.alpha > 0.99;
    if !full {
        // Mid-animation: only the window's own glass remains, and it is not interactive.
        cx.glass.truncate(g0 + 1);
        cx.hits.truncate(h0);
    }
    let c = rect.center();
    let br = BUBBLE * m.bubble;
    let k = m.k.max(0.0);
    let g = &mut cx.glass[g0];
    g.rect = Rect::new(
        lerp(c.x - br, rect.x0, k),
        lerp(c.y - br, rect.y0, k),
        lerp(c.x + br, rect.x1, k),
        lerp(c.y + br, rect.y1, k),
    );
    g.radius = lerp(br, g.radius, k.min(1.0));
    if br < 1.0 && k < 0.01 {
        g.strength = 0.0;
    }
    if full {
        window_controls(cx, id, rect);
    } else {
        cx.anim.busy = true;
    }
    bubble_rim(cx, c, br, (m.rim * (1.0 - k)) as f32);
    if let Some(t) = m.pop {
        bubble_pop(cx, c, BUBBLE, t);
    }
}

/// Places a window that is opening: to the right of the open ones when it fits; if not,
/// the open windows slide left to make room — side by side and centered when they all
/// fit, otherwise packed toward the left edge with the new one on the right.
fn place(pos: &mut HashMap<&'static str, Vec2>, wins: &HashMap<&'static str, Win>, w: f64, id: &'static str) {
    const MARGIN: f64 = 24.0;
    const SEP: f64 = 32.0;
    let nw = win_width(id);
    let mut open: Vec<(&'static str, Vec2)> = pos
        .iter()
        .filter(|(k, _)| **k != id && wins.get(*k).is_some_and(|w| w.phase != Phase::Hidden))
        .map(|(k, p)| (*k, *p))
        .collect();
    open.sort_by(|a, b| a.1.x.total_cmp(&b.1.x));
    if open.is_empty() {
        pos.insert(id, Vec2::new((w - nw) / 2.0, 0.0));
        return;
    }
    let right = open.iter().map(|(k, p)| p.x + win_width(k)).fold(f64::MIN, f64::max);
    if right + SEP + nw <= w - MARGIN {
        pos.insert(id, Vec2::new(right + SEP, 0.0));
        return;
    }
    let total: f64 = open.iter().map(|(k, _)| win_width(k)).sum::<f64>() + nw + SEP * open.len() as f64;
    if total <= w - 2.0 * MARGIN {
        let mut x = (w - total) / 2.0;
        for (k, p) in &open {
            pos.insert(k, Vec2::new(x, p.y));
            x += win_width(k) + SEP;
        }
        pos.insert(id, Vec2::new(x, 0.0));
    } else {
        let nx = w - MARGIN - nw;
        let shift = right + SEP - nx;
        for (k, p) in &open {
            pos.insert(k, Vec2::new((p.x - shift).max(MARGIN), p.y));
        }
        pos.insert(id, Vec2::new(nx, 0.0));
    }
}


struct Gpu {
    window: Arc<Window>,
    surface: RenderSurface<'static>,
    renderer: Renderer,
    compositor: Compositor,
}

struct App {
    ctx: RenderContext,
    gpu: Option<Gpu>,
    fonts: Fonts,
    photo: Option<ImageBrush>,
    /// Wallpaper scene cache, rebuilt only when the window size changes.
    wall: Option<((u32, u32), Scene)>,
    state: Bedroom,
    kit: Kit,
    anim: Anim,
    hits: Vec<(Rect, Hit)>,
    mouse: Point,
    pressed: Option<&'static str>,
    dragging: Option<Hit>,
    /// Window placement: x = left edge, y = offset from vertical center (see `place`).
    pos: HashMap<&'static str, Vec2>,
    /// Config: selected tab, and what its About tab shows.
    cfg_tab: usize,
    about: config::About,
    wins: HashMap<&'static str, Win>,
    /// An Elo program running its `view` in a window (`--app file.elo`).
    elo: Option<app::EloApp>,
    /// --fps counters: (cpu seconds, frames, window start).
    perf: (f64, u32, Instant),
    /// Where the Kit was last drawn, and the clock its loaders run on.
    kit_rect: Rect,
    loader_t: f64,
    /// Control Center: open?, where it was drawn, its own settings.
    /// Natively hosted Chrome (see host.rs), its owner window and where it goes.
    chrome: Option<host::HostedApp>,
    owner: windows_sys::Win32::Foundation::HWND,
    chrome_slot: Option<Rect>,
    cc_open: bool,
    cc_rect: Rect,
    focus: bool,
    brightness: f64,
    /// Next time the menu-bar clock needs a redraw.
    next_tick: Instant,
    grab: Vec2,
    last_frame: Instant,
}

impl App {
    fn hit_at(&self, p: Point) -> Option<Hit> {
        self.hits.iter().rev().find(|(r, _)| r.contains(p)).map(|(_, h)| *h)
    }

    fn drag(&mut self, h: Hit) {
        match h {
            Hit::Slider(id, x0, x1, min, max) => {
                let f = ((self.mouse.x - x0) / (x1 - x0)).clamp(0.0, 1.0);
                let v = (min + f * (max - min)).round();
                if let Some(elo) = self.elo.as_mut().filter(|a| a.handles(id)) {
                    elo.slide(id, v);
                    return;
                }
                match id {
                    "temp" if v != self.state.temp => {
                        self.state.temp = v;
                        self.state.ac_cmd();
                    }
                    "vol" => self.kit.volume = v,
                    "cfg:transl" => {
                        config::update(|s| s.translucency = v / 100.0);
                    }
                    "cfg:dock" => {
                        config::update(|s| s.dock_size = v);
                    }
                    "cfg:mag" => {
                        config::update(|s| s.magnify_amount = v / 100.0);
                    }
                    "bright" => self.brightness = v,
                    _ => {}
                }
            }
            Hit::Panel(id) => {
                self.pos.insert(id, self.mouse.to_vec2() - self.grab);
            }
            _ => {}
        }
    }

    fn press(&mut self, h: Hit) {
        // Controls of the Elo program's view go to the program.
        match h {
            Hit::Toggle(id) | Hit::Tap(id, _) if self.elo.as_ref().is_some_and(|a| a.handles(id)) => {
                let elo = self.elo.as_mut().unwrap();
                match h {
                    Hit::Tap(_, i) => {
                        elo.tap(id, i);
                        self.pressed = Some(id);
                    }
                    _ => elo.toggle(id),
                }
                return;
            }
            _ => {}
        }
        match h {
            Hit::Toggle(id) => match id {
                "ac" => {
                    self.state.ac_on = !self.state.ac_on;
                    self.state.ac_cmd();
                }
                "wifi" => self.kit.wifi = !self.kit.wifi,
                "bt" => self.kit.bt = !self.kit.bt,
                "focus" => self.focus = !self.focus,
                "cfg:magnify" => {
                    config::update(|s| s.magnify = !s.magnify);
                }
                "cfg:motion" => {
                    config::update(|s| s.reduce_motion = !s.reduce_motion);
                }
                "led" => {
                    self.state.led = (self.state.led + 1) % LEDS.len();
                    self.state.led_cmd();
                }
                _ => {}
            },
            Hit::Swatch("cfg:accent", i) => {
                config::update(|s| s.accent = i);
            }
            Hit::Swatch(_, i) => {
                self.state.led = i;
                self.state.led_cmd();
            }
            Hit::Button(id) => self.pressed = Some(id),
            Hit::Tap(id, i) => {
                self.pressed = Some(id);
                match id {
                    "seg" => self.kit.seg = i,
                    "cfgnav" => self.cfg_tab = i,
                    "cfg:theme" => {
                        config::update(|s| s.dark = i == 1);
                    }
                    "cfg:wall" => {
                        config::update(|s| s.wallpaper = i);
                        self.wall = None;
                    }
                    "check" => self.kit.checks[i] = !self.kit.checks[i],
                    "step" => self.kit.guests = (self.kit.guests + if i == 0 { -1 } else { 1 }).clamp(0, 99),
                    "chips" => self.kit.chips[i] = !self.kit.chips[i],
                    _ => {}
                }
            }
            Hit::Slider(..) => {
                self.dragging = Some(h);
                self.drag(h);
            }
            Hit::Panel(id) if id != "dock" => {
                self.grab = self.mouse.to_vec2() - self.pos.get(id).copied().unwrap_or_default();
                self.dragging = Some(h);
            }
            Hit::Panel(_) => {}
            Hit::Win(id, action) => {
                let win = self.wins.get_mut(id).unwrap();
                match action {
                    0 => win.phase = Phase::Closing(Instant::now(), true),
                    1 => win.maximized = !win.maximized,
                    _ => win.phase = Phase::Closing(Instant::now(), false),
                }
                if id == "chrome" && action == 2 {
                    if let Some(app) = &mut self.chrome {
                        app.close();
                    }
                    self.chrome = None;
                }
            }
        }
    }

    fn reopen(&mut self, id: &'static str) {
        let win = self.wins.get_mut(id).unwrap();
        if win.phase == Phase::Hidden {
            win.phase = Phase::Opening(Instant::now());
        }
    }

    fn release(&mut self) {
        if let Some(id) = self.pressed.take() {
            if matches!(self.hit_at(self.mouse), Some(Hit::Button(b)) if b == id) {
                if let Some(elo) = self.elo.as_mut().filter(|a| a.handles(id)) {
                    elo.press(id);
                    self.dragging = None;
                    return;
                }
                match id {
                    "sleep" => {
                        self.state.ac_on = true;
                        self.state.temp = 22.0;
                        self.state.led = 2;
                        self.state.command("→ Sleep mode: ac 22°C, led red".into());
                    }
                    "sync" if self.kit.sync == Busy::Idle => {
                        self.kit.sync = Busy::Loading;
                        self.kit.sync_at = Instant::now();
                    }
                    "cc" => self.cc_open = !self.cc_open,
                    "home" => self.reopen("card"),
                    "settings" => self.reopen("config"),
                    "browser" => {
                        if !self.chrome.as_mut().is_some_and(|c| c.alive()) {
                            match host::HostedApp::launch_chrome("https://www.google.com") {
                                Ok(app) => self.chrome = Some(app),
                                Err(e) => self.state.command(format!("→ could not open Chrome: {e}")),
                            }
                        }
                        self.reopen("chrome");
                    }
                    "pixel" | "files" | "photos" | "studio" => self.reopen("kit"),
                    other => self.state.command(format!("→ tapped {other}")),
                }
            }
        }
        self.dragging = None;
    }

    fn render(&mut self) {
        let Some(gpu) = &mut self.gpu else { return };
        let now = Instant::now();
        self.anim.dt = (now - self.last_frame).as_secs_f64();
        self.last_frame = now;
        self.anim.busy = false;
        self.kit.tick();

        let (pw, ph) = (gpu.surface.config.width, gpu.surface.config.height);
        let scale = gpu.window.scale_factor();
        let (w, h) = (pw as f64 / scale, ph as f64 / scale);
        let ss = SUPERSAMPLE;

        // Wallpaper: drawn into its GPU layers only when the window size changes; every
        // other frame reuses them, so animating the UI costs almost nothing.
        let (bw, bh) = ((pw / 4).max(1), (ph / 4).max(1));
        let mut wall_layers = None;
        if self.wall.as_ref().map(|(s, _)| *s) != Some((pw, ph)) {
            let mut wall = Scene::new();
            match (settings().wallpaper, &self.photo) {
                (0, Some(img)) => {
                    let (iw, ih) = (img.image.width as f64, img.image.height as f64);
                    let k = (w / iw).max(h / ih);
                    wall.draw_image(img, Affine::translate(((w - iw * k) / 2.0, (h - ih * k) / 2.0)) * Affine::scale(k));
                }
                (2, _) => wallpaper::gradient(&mut wall, w, h, false),
                (3, _) => wallpaper::gradient(&mut wall, w, h, true),
                _ => wallpaper::landscape(&mut wall, w, h),
            }
            let mut bg = Scene::new();
            bg.append(&wall, Some(Affine::scale(scale * ss as f64)));
            let mut blur = Scene::new();
            blur.append(&wall, Some(Affine::scale_non_uniform(bw as f64 / w, bh as f64 / h)));
            wall_layers = Some((bg, blur));
            self.wall = Some(((pw, ph), wall));
        }

        // Controls.
        let mut layer = Scene::new();
        let dock = dock();
        for win in self.wins.values_mut() {
            win.advance(now);
        }
        let active = match self.dragging {
            Some(Hit::Slider(id, ..)) => Some(id),
            // Debug: --hold-knob keeps the knob lifted (for screenshots).
            _ if std::env::args().any(|a| a == "--hold-knob") => Some("temp"),
            _ => None,
        };
        // Loaders in the Kit only run while the pointer is over it.
        let live = self.kit_rect.contains(self.mouse) && self.wins["kit"].phase == Phase::Open;
        if live {
            self.loader_t += self.anim.dt.min(0.1);
        }
        // Windows that just became visible get a place; hidden ones give theirs up.
        for id in ["card", "kit", "chrome", "app", "config"] {
            if self.wins[id].phase == Phase::Hidden {
                self.pos.remove(id);
            } else if !self.pos.contains_key(id) {
                place(&mut self.pos, &self.wins, w, id);
            }
        }
        let shared = config::Shared {
            brightness: self.brightness,
            volume: self.kit.volume,
            wifi: self.kit.wifi,
            bt: self.kit.bt,
            focus: self.focus,
        };
        let mut cx = Ctx {
            scene: &mut layer,
            fonts: &self.fonts,
            anim: &mut self.anim,
            hits: Vec::new(),
            glass: Vec::new(),
            mouse: self.mouse,
            pressed: self.pressed,
            active,
            time: self.loader_t,
            live,
        };
        menu_bar(&mut cx, w, "Elo Home", &clock_text());
        let dw = dock.width().unwrap();
        let dh = dock.height(dw);
        let top = 6.0 + MENU_H + 16.0;
        let area = h - dh - 30.0 - top;
        let mut kit_rect = Rect::ZERO;
        // Maximized windows are drawn last, on top.
        let mut order = ["card", "kit", "chrome", "app", "config"];
        let mut chrome_slot = None;
        order.sort_by_key(|id| self.wins[id].maximized);
        for id in order {
            let win = self.wins[id];
            let Some(morph) = win.morph(now) else { continue };
            let base_w = win_width(id);
            let (m, _) = cx.anim.spring_with(&format!("max:{id}"), win.maximized as u8 as f64, 170.0, 0.72);
            let ww = base_w + (w - 80.0 - base_w) * m;
            let node = match id {
                "app" => match self.elo.as_mut() {
                    Some(elo) => app_window(elo, ww),
                    None => continue,
                },
                "card" => self.state.body(ww),
                "config" => config::body(self.cfg_tab, ww, &shared, &self.about),
                "kit" => self.kit.body(self.loader_t, ww),
                _ => {
                    let content_h = lerp(CHROME_H.min(area - 2.0 * HOST_PAD - HOST_TITLE), area - 2.0 * HOST_PAD - HOST_TITLE, m);
                    Node::Glass {
                        id: "chrome",
                        pad: HOST_PAD,
                        radius: 22.0,
                        width: Some(ww),
                        child: Box::new(Node::Col(6.0, vec![
                            Node::Text("   Google Chrome  ·  running on Elo".into(), 13.0, Weight::Semibold, ink(0.7)),
                            Node::Space(content_h),
                        ])),
                    }
                }
            };
            let nh = node.height(ww);
            // Windows glide to their place (when opened, re-arranged or dragged).
            let p = self.pos.get(id).copied().unwrap_or_default();
            let (sx, _) = cx.anim.spring_with(&format!("winx:{id}"), p.x, 150.0, 0.8);
            let (sy, _) = cx.anim.spring_with(&format!("winy:{id}"), p.y, 150.0, 0.8);
            let (nx, ny) = (sx, top + ((area - nh) / 2.0).max(0.0) + sy);
            let (px, py) = (nx + (40.0 - nx) * m, ny + (top - ny) * m);
            let rect = Rect::new(px, py, px + ww, py + nh);
            if id == "kit" {
                kit_rect = rect;
            }
            if id == "chrome" && win.phase == Phase::Open {
                chrome_slot = Some(Rect::new(rect.x0 + HOST_PAD, rect.y0 + HOST_PAD + HOST_TITLE, rect.x1 - HOST_PAD, rect.y1 - HOST_PAD));
            }
            draw_window(&mut cx, &node, rect, &morph, id);
        }
        dock.draw(&mut cx, (w - dw) / 2.0, h - dh - 16.0, dw);

        // Control Center: drips out of the menu bar (the two glasses merge), then settles.
        let (e, _) = cx.anim.spring_with("cc", self.cc_open as u8 as f64, 260.0, 0.7);
        let mut cc_rect = Rect::ZERO;
        if e > 0.01 {
            let ac = if self.state.ac_on { format!("On · {:.0}°C", self.state.temp) } else { "Off".into() };
            let tile = |id, label: &str, detail: String, on, color| Node::Tile { id, label: label.into(), detail, on, color };
            let node = Node::Glass {
                id: "ccpanel",
                pad: 18.0,
                radius: 26.0,
                width: Some(CC_W),
                child: Box::new(Node::Col(14.0, vec![
                    Node::Text("Control Center".into(), 17.0, Weight::Bold, ink(0.92)),
                    Node::Row(10.0, vec![
                        tile("wifi", "Wi-Fi", if self.kit.wifi { "Elo-Home".into() } else { "Off".into() }, self.kit.wifi, accent()),
                        tile("bt", "Bluetooth", if self.kit.bt { "On".into() } else { "Off".into() }, self.kit.bt, accent()),
                    ]),
                    Node::Row(10.0, vec![
                        tile("focus", "Focus", if self.focus { "Do not disturb".into() } else { "Off".into() }, self.focus, rgb(94, 92, 230)),
                        tile("ac", "Air", ac, self.state.ac_on, TEAL),
                    ]),
                    Node::Slider { id: "bright", label: "Display".into(), value: self.brightness, min: 0.0, max: 100.0, enabled: true, unit: "%" },
                    Node::Slider { id: "vol", label: "Sound".into(), value: self.kit.volume, min: 0.0, max: 100.0, enabled: true, unit: "%" },
                    Node::Row(10.0, vec![
                        tile("led", "Bedroom LED", LEDS[self.state.led].0.into(), true, LEDS[self.state.led].1),
                    ]),
                ])),
            };
            let ph = node.height(CC_W);
            let full = Rect::new(w - 12.0 - CC_W, 6.0 + MENU_H + 10.0, w - 12.0, 6.0 + MENU_H + 10.0 + ph);
            let (g0, h0) = (cx.glass.len(), cx.hits.len());
            cx.scene.push_layer(Fill::NonZero, Mix::Normal, smooth((e - 0.35) / 0.65) as f32, Affine::IDENTITY, &full.inflate(40.0, 40.0));
            node.draw(&mut cx, full.x0, full.y0, CC_W);
            cx.scene.pop_layer();
            // The glass starts as a small drop under the icon and grows into the panel.
            let k = e.clamp(0.0, 1.05);
            let start = Rect::new(full.x1 - 120.0, full.y0 - 4.0, full.x1 - 70.0, full.y0 + 26.0);
            let g = &mut cx.glass[g0];
            g.rect = Rect::new(lerp(start.x0, full.x0, k), lerp(start.y0, full.y0, k), lerp(start.x1, full.x1, k), lerp(start.y1, full.y1, k));
            g.radius = lerp(15.0, 26.0, k.min(1.0));
            if e < 0.95 {
                cx.glass.truncate(g0 + 1);
                cx.hits.truncate(h0);
            }
            if self.cc_open {
                cc_rect = full;
            }
        }
        self.cc_rect = cc_rect;
        self.hits = cx.hits;
        self.chrome_slot = chrome_slot;
        self.kit_rect = kit_rect;
        // Base panels first, overlay glass (lifted knobs) last.
        let mut panels: Vec<GlassPanel> = cx
            .glass
            .iter()
            .map(|g| GlassPanel { rect: g.rect.scale_from_origin(scale), radius: g.radius * scale, ..*g })
            .collect();
        panels.sort_by_key(|g| g.overlay);
        panels.truncate(compositor::MAX_PANELS);
        let mut ui = Scene::new();
        ui.append(&layer, Some(Affine::scale(scale * ss as f64)));

        let dev = &self.ctx.devices[gpu.surface.dev_id];
        let t = gpu.compositor.ensure(&dev.device, pw, ph);
        let params = |width, height, base_color| RenderParams { base_color, width, height, antialiasing_method: AaConfig::Area };
        let clear = Color::from_rgba8(0, 0, 0, 0);
        if let Some((bg, blur)) = &wall_layers {
            gpu.renderer.render_to_texture(&dev.device, &dev.queue, bg, &t.bg.view, &params(pw * ss, ph * ss, Color::BLACK)).expect("render failed");
            gpu.renderer.render_to_texture(&dev.device, &dev.queue, blur, &t.blur.view, &params(bw, bh, Color::BLACK)).expect("render failed");
        }
        gpu.renderer.render_to_texture(&dev.device, &dev.queue, &ui, &t.ui.view, &params(pw * ss, ph * ss, clear)).expect("render failed");

        let frame = match gpu.surface.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(t) | CurrentSurfaceTexture::Suboptimal(t) => t,
            _ => {
                gpu.window.request_redraw();
                return;
            }
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        // Theme and translucency travel to the glass shader in the (unused) pointer slot.
        let look = Point::new(settings().dark as u8 as f64, settings().translucency);
        gpu.compositor.draw(&dev.device, &dev.queue, &view, scale, look, &panels);
        gpu.window.pre_present_notify();
        dev.queue.present(frame);

        // Keep the hosted Chrome glued to its Elo window (shown only when fully open).
        let mut waiting = false;
        if let Some(app) = &mut self.chrome {
            if !app.alive() {
                self.chrome = None;
                if let Some(win) = self.wins.get_mut("chrome") {
                    win.phase = Phase::Hidden;
                }
            } else {
                app.poll(self.owner);
                waiting = !app.ready();
                match self.chrome_slot {
                    Some(slot) => {
                        app.place(self.owner, slot.scale_from_origin(scale));
                        app.show(true);
                    }
                    None => app.show(false),
                }
            }
        }

        if self.anim.busy || waiting {
            gpu.window.request_redraw();
        }

        // --fps: report average CPU time per frame every 2 seconds.
        if std::env::args().any(|a| a == "--fps") {
            self.perf.0 += now.elapsed().as_secs_f64();
            self.perf.1 += 1;
            if (now - self.perf.2).as_secs_f64() > 2.0 {
                let n = self.perf.1.max(1) as f64;
                eprintln!("{:.0} fps, {:.2} ms/frame cpu", n / (now - self.perf.2).as_secs_f64(), self.perf.0 / n * 1000.0);
                self.perf = (0.0, 0, now);
            }
        }
    }
}

/// Photo wallpaper: ELO_WALLPAPER, a wallpaper.jpg/.png override, or the default
/// assets/wallpapers/big-sur.png. Without any, the built-in vector landscape is used.
fn load_photo() -> Option<ImageBrush> {
    let mut paths: Vec<std::path::PathBuf> = std::env::var_os("ELO_WALLPAPER").map(Into::into).into_iter().collect();
    for name in ["wallpaper.jpg", "wallpaper.jpeg", "wallpaper.png", "assets/wallpapers/big-sur.png"] {
        paths.push(name.into());
        paths.push(std::path::Path::new("ui").join(name));
    }
    let path = paths.into_iter().find(|p| p.exists())?;
    let img = match image::open(&path) {
        Ok(i) => i.to_rgba8(),
        Err(e) => {
            eprintln!("wallpaper {}: {e}", path.display());
            return None;
        }
    };
    let (width, height) = img.dimensions();
    let data = ImageData {
        data: Blob::new(Arc::new(img.into_raw())),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width,
        height,
    };
    Some(ImageBrush::new(data))
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gpu.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("ELO UI")
            .with_inner_size(PhysicalSize::new(1920, 1080))
            .with_maximized(true)
            .with_min_inner_size(LogicalSize::new(1280.0, 760.0));
        let window = Arc::new(el.create_window(attrs).expect("window"));
        if let Ok(handle) = winit::raw_window_handle::HasWindowHandle::window_handle(window.as_ref()) {
            if let winit::raw_window_handle::RawWindowHandle::Win32(h) = handle.as_raw() {
                self.owner = h.hwnd.get() as windows_sys::Win32::Foundation::HWND;
            }
        }
        let size = window.inner_size();
        let surface = pollster::block_on(self.ctx.create_surface(
            window.clone(),
            size.width.max(1),
            size.height.max(1),
            wgpu::PresentMode::AutoVsync,
        ))
        .expect("surface");
        let dev = &self.ctx.devices[surface.dev_id];
        let renderer = Renderer::new(&dev.device, RendererOptions {
            antialiasing_support: AaSupport::area_only(),
            num_init_threads: NonZeroUsize::new(1),
            ..Default::default()
        })
        .expect("renderer");
        let compositor = Compositor::new(&dev.device, surface.format);
        self.about.gpu = dev.adapter().get_info().name;
        self.about.screen = (size.width, size.height, window.scale_factor());
        if std::env::args().any(|a| a == "--open-chrome") {
            self.chrome = host::HostedApp::launch_chrome("https://www.google.com").ok();
            self.reopen("chrome");
        }
        window.request_redraw();
        self.gpu = Some(Gpu { window, surface, renderer, compositor });
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, ev: WindowEvent) {
        let Some(gpu) = &mut self.gpu else { return };
        let window = gpu.window.clone();
        match ev {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(s) if s.width > 0 && s.height > 0 => {
                self.ctx.resize_surface(&mut gpu.surface, s.width, s.height);
                window.request_redraw();
            }
            WindowEvent::Moved(_) => window.request_redraw(),
            WindowEvent::CursorMoved { position, .. } => {
                let s = window.scale_factor();
                self.mouse = Point::new(position.x / s, position.y / s);
                if let Some(h) = self.dragging {
                    self.drag(h);
                }
                window.request_redraw();
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => {
                match state {
                    ElementState::Pressed => {
                        // A click outside the Control Center closes it.
                        let on_cc_button = matches!(self.hit_at(self.mouse), Some(Hit::Button("cc")));
                        if self.cc_open && !self.cc_rect.contains(self.mouse) && !on_cc_button {
                            self.cc_open = false;
                        }
                        if let Some(h) = self.hit_at(self.mouse) {
                            self.press(h);
                        }
                    }
                    ElementState::Released => self.release(),
                }
                window.request_redraw();
            }
            WindowEvent::RedrawRequested => self.render(),
            _ => {}
        }
    }

    /// Idle: sleep until the next minute so the clock updates without spending frames.
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let now = Instant::now();
        if now >= self.next_tick {
            if let Some(gpu) = &self.gpu {
                gpu.window.request_redraw();
            }
            let secs = 60 - chrono::Timelike::second(&chrono::Local::now()) as u64;
            self.next_tick = now + std::time::Duration::from_secs(secs.max(1));
        }
        el.set_control_flow(ControlFlow::WaitUntil(self.next_tick));
    }
}

fn main() {
    // `elo-ui --app file.elo` opens an Elo program's view as a window.
    let args: Vec<String> = std::env::args().collect();
    let elo_app = args.iter().position(|a| a == "--app").and_then(|i| args.get(i + 1)).and_then(|path| {
        app::EloApp::load(path).map_err(|e| eprintln!("elo: {e}")).ok()
    });
    let with_app = elo_app.is_some();
    view::set_settings(config::load());
    let hidden = Win { phase: Phase::Hidden, maximized: false };
    let el = EventLoop::new().expect("event loop");
    let now = Instant::now();
    let mut app = App {
        ctx: RenderContext::new(),
        gpu: None,
        fonts: Fonts::load(),
        photo: load_photo(),
        elo: elo_app,
        wall: None,
        state: Bedroom { ac_on: true, temp: 23.0, led: 0, last: "Drag the panels — the glass bends what is behind it".into() },
        kit: Kit {
            seg: 1,
            checks: [true, false, true],
            guests: 2,
            chips: [true, true, false, false, false],
            wifi: true,
            bt: false,
            volume: 60.0,
            sync: Busy::Idle,
            sync_at: now,
        },
        anim: Anim::default(),
        hits: Vec::new(),
        mouse: Point::ZERO,
        pressed: None,
        dragging: None,
        pos: HashMap::new(),
        cfg_tab: 0,
        about: config::About { gpu: "—".into(), screen: (0, 0, 1.0) },
        wins: HashMap::from([
            ("card", if with_app { hidden } else { Win::default() }),
            ("kit", if with_app { hidden } else { Win::default() }),
            ("chrome", hidden),
            ("app", if with_app { Win::default() } else { hidden }),
            ("config", hidden),
        ]),
        perf: (0.0, 0, now),
        kit_rect: Rect::ZERO,
        loader_t: 0.0,
        chrome: None,
        owner: std::ptr::null_mut(),
        chrome_slot: None,
        cc_open: false,
        cc_rect: Rect::ZERO,
        focus: false,
        brightness: 70.0,
        next_tick: now,
        grab: Vec2::ZERO,
        last_frame: now,
    };
    el.run_app(&mut app).expect("run");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wins(open: &[&'static str]) -> HashMap<&'static str, Win> {
        ["card", "kit", "chrome", "app", "config"]
            .into_iter()
            .map(|id| (id, Win { phase: if open.contains(&id) { Phase::Open } else { Phase::Hidden }, maximized: false }))
            .collect()
    }

    fn span(pos: &HashMap<&'static str, Vec2>, id: &str) -> (f64, f64) {
        let x = pos[id].x;
        (x, x + win_width(id))
    }

    #[test]
    fn first_window_is_centered() {
        let mut pos = HashMap::new();
        place(&mut pos, &wins(&["card"]), 1920.0, "card");
        assert_eq!(pos["card"].x, (1920.0 - CARD_W) / 2.0);
    }

    #[test]
    fn a_new_window_opens_beside_without_overlapping() {
        let mut pos = HashMap::new();
        let w = wins(&["card", "app"]);
        place(&mut pos, &w, 1920.0, "card");
        place(&mut pos, &w, 1920.0, "app");
        let (c, a) = (span(&pos, "card"), span(&pos, "app"));
        assert!(a.0 >= c.1 + 32.0, "app {a:?} must start after card {c:?}");
        assert!(a.1 <= 1920.0 - 24.0, "app stays on screen");
    }

    #[test]
    fn when_it_does_not_fit_the_open_ones_slide_left() {
        let mut pos = HashMap::new();
        let w = wins(&["card", "kit"]);
        place(&mut pos, &w, 1920.0, "card");
        let before = pos["card"].x;
        place(&mut pos, &w, 1920.0, "kit");
        let (c, k) = (span(&pos, "card"), span(&pos, "kit"));
        assert!(pos["card"].x < before, "card moved left to make room");
        assert!(k.0 >= c.1, "no overlap: {c:?} {k:?}");
        // Side by side and centered as a group.
        assert!(((c.0 - 0.0) - (1920.0 - k.1)).abs() < 1.0);
    }

    #[test]
    fn too_many_windows_pack_left_and_the_new_one_takes_the_right() {
        let mut pos = HashMap::new();
        let w = wins(&["card", "kit", "config"]);
        for id in ["card", "kit", "config"] {
            place(&mut pos, &w, 1920.0, id);
        }
        let cfg = span(&pos, "config");
        assert_eq!(cfg.1, 1920.0 - 24.0, "new window at the right edge");
        assert!(span(&pos, "kit").1 <= cfg.0, "kit pushed left of config");
        assert!(pos["card"].x >= 24.0, "nothing pushed off screen");
    }

    #[test]
    fn hidden_windows_do_not_take_space() {
        let mut pos = HashMap::new();
        place(&mut pos, &wins(&["card", "app"]), 1920.0, "card");
        // card was minimized: app opens centered as if alone.
        place(&mut pos, &wins(&["app"]), 1920.0, "app");
        assert_eq!(pos["app"].x, (1920.0 - APP_W) / 2.0);
    }
}