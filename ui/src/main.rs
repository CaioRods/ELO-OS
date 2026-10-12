//! ELO UI prototype: Bedroom panel, UI Kit and dock in Liquid Glass, rendered on the GPU.
//!
//! Frame pipeline:
//!   wallpaper ──Vello──▶ bg layer (2x) + blur layer (1/2 res)
//!   controls  ──Vello──▶ ui layer (2x, transparent)
//!   glass.wgsl combines them: blur + refraction + specular per glass panel, 2x → 1x downsample.

mod compositor;
mod text;
mod view;
mod wallpaper;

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
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Window, WindowId};

use compositor::{Compositor, SUPERSAMPLE};
use text::{Fonts, Weight};
use view::{Anim, BLUE, Busy, Ctx, GlassPanel, Hit, IconKind, Node, RED, Style, ink, rgb};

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
const GAP: f64 = 40.0;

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
    fn body(&self) -> Node {
        Node::Glass {
            id: "card",
            pad: 26.0,
            radius: 34.0,
            width: Some(CARD_W),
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
                Node::Button { id: "sleep", label: "Sleep mode".into(), style: Style::Filled(BLUE), busy: Busy::Idle },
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

    fn body(&self, time: f64) -> Node {
        let btn = |id, label: &str, style| Node::Button { id, label: label.into(), style, busy: Busy::Idle };
        let progress = (time * 0.25).fract();
        Node::Glass {
            id: "kit",
            pad: 28.0,
            radius: 34.0,
            width: Some(KIT_W),
            child: Box::new(Node::Col(18.0, vec![
                Node::Col(2.0, vec![
                    Node::Text("UI Kit".into(), 30.0, Weight::Bold, ink(0.95)),
                    Node::Text("Elo components · live and interactive".into(), 14.0, Weight::Regular, ink(0.55)),
                ]),
                Node::Divider,
                Node::Section("BUTTONS".into()),
                Node::Row(12.0, vec![
                    btn("primary", "Continue", Style::Filled(BLUE)),
                    btn("tinted", "Secondary", Style::Tinted(BLUE)),
                    btn("glass", "Glass", Style::Glass),
                    btn("delete", "Delete", Style::Filled(RED)),
                ]),
                Node::Row(12.0, vec![
                    Node::Button { id: "sync", label: "Sync now".into(), style: Style::Filled(rgb(52, 170, 90)), busy: self.sync },
                    btn("plain", "Learn more", Style::Plain(BLUE)),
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
            icon("files", IconKind::Files),
            icon("photos", IconKind::Photos),
            icon("studio", IconKind::Studio),
            icon("pixel", IconKind::Pixel),
        ])),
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
    offsets: HashMap<&'static str, Vec2>,
    grab: Vec2,
    start: Instant,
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
                match id {
                    "temp" if v != self.state.temp => {
                        self.state.temp = v;
                        self.state.ac_cmd();
                    }
                    "vol" => self.kit.volume = v,
                    _ => {}
                }
            }
            Hit::Panel(id) => {
                self.offsets.insert(id, self.mouse.to_vec2() - self.grab);
            }
            _ => {}
        }
    }

    fn press(&mut self, h: Hit) {
        match h {
            Hit::Toggle(id) => match id {
                "ac" => {
                    self.state.ac_on = !self.state.ac_on;
                    self.state.ac_cmd();
                }
                "wifi" => self.kit.wifi = !self.kit.wifi,
                "bt" => self.kit.bt = !self.kit.bt,
                _ => {}
            },
            Hit::Swatch(i) => {
                self.state.led = i;
                self.state.led_cmd();
            }
            Hit::Button(id) => self.pressed = Some(id),
            Hit::Tap(id, i) => {
                self.pressed = Some(id);
                match id {
                    "seg" => self.kit.seg = i,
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
                self.grab = self.mouse.to_vec2() - self.offsets.get(id).copied().unwrap_or_default();
                self.dragging = Some(h);
            }
            Hit::Panel(_) => {}
        }
    }

    fn release(&mut self) {
        if let Some(id) = self.pressed.take() {
            if matches!(self.hit_at(self.mouse), Some(Hit::Button(b)) if b == id) {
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
        let time = (now - self.start).as_secs_f64();
        self.kit.tick();

        let (pw, ph) = (gpu.surface.config.width, gpu.surface.config.height);
        let scale = gpu.window.scale_factor();
        let (w, h) = (pw as f64 / scale, ph as f64 / scale);
        let ss = SUPERSAMPLE;

        // Wallpaper: drawn into its GPU layers only when the window size changes; every
        // other frame reuses them, so animating the UI costs almost nothing.
        let (bw, bh) = ((pw / 2).max(1), (ph / 2).max(1));
        let mut wall_layers = None;
        if self.wall.as_ref().map(|(s, _)| *s) != Some((pw, ph)) {
            let mut wall = Scene::new();
            match &self.photo {
                Some(img) => {
                    let (iw, ih) = (img.image.width as f64, img.image.height as f64);
                    let k = (w / iw).max(h / ih);
                    wall.draw_image(img, Affine::translate(((w - iw * k) / 2.0, (h - ih * k) / 2.0)) * Affine::scale(k));
                }
                None => wallpaper::landscape(&mut wall, w, h),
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
        let card = self.state.body();
        let kit = self.kit.body(time);
        let dock = dock();
        let active = match self.dragging {
            Some(Hit::Slider(id, ..)) => Some(id),
            // Debug: --hold-knob keeps the knob lifted (for screenshots).
            _ if std::env::args().any(|a| a == "--hold-knob") => Some("temp"),
            _ => None,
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
            time,
        };
        let dw = dock.width().unwrap();
        let dh = dock.height(dw);
        let (ch, kh) = (card.height(CARD_W), kit.height(KIT_W));
        let x0 = (w - (CARD_W + GAP + KIT_W)) / 2.0;
        let area = h - dh - 30.0;
        let off = |id| self.offsets.get(id).copied().unwrap_or_default();
        let (co, ko) = (off("card"), off("kit"));
        card.draw(&mut cx, x0 + co.x, ((area - ch) / 2.0).max(20.0) + co.y, CARD_W);
        kit.draw(&mut cx, x0 + CARD_W + GAP + ko.x, ((area - kh) / 2.0).max(20.0) + ko.y, KIT_W);
        dock.draw(&mut cx, (w - dw) / 2.0, h - dh - 16.0, dw);
        self.hits = cx.hits;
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
        gpu.compositor.draw(&dev.device, &dev.queue, &view, scale, Point::ZERO, &panels);
        gpu.window.pre_present_notify();
        dev.queue.present(frame);

        if self.anim.busy {
            gpu.window.request_redraw();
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
}

fn main() {
    let el = EventLoop::new().expect("event loop");
    let now = Instant::now();
    let mut app = App {
        ctx: RenderContext::new(),
        gpu: None,
        fonts: Fonts::load(),
        photo: load_photo(),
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
        offsets: HashMap::new(),
        grab: Vec2::ZERO,
        start: now,
        last_frame: now,
    };
    el.run_app(&mut app).expect("run");
}
