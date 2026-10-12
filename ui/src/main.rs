//! ELO UI prototype: the "Bedroom" panel and a dock in Liquid Glass, rendered on the GPU.
//!
//! Frame pipeline:
//!   wallpaper ──Vello──▶ bg layer (full res) + blur layer (1/4 res)
//!   controls  ──Vello──▶ ui layer (transparent)
//!   glass.wgsl combines the three: blur + refraction + specular rim per glass panel.

mod compositor;
mod text;
mod view;

use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Instant;

use vello::kurbo::{Affine, BezPath, Point, Rect, Stroke, Vec2};
use vello::peniko::{Blob, Color, Fill, Gradient, ImageAlphaType, ImageBrush, ImageData, ImageFormat};
use vello::util::{RenderContext, RenderSurface};
use vello::wgpu::{self, CurrentSurfaceTexture};
use vello::{AaConfig, AaSupport, RenderParams, Renderer, RendererOptions, Scene};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Window, WindowId};

use compositor::Compositor;
use text::{Fonts, Weight};
use view::{Anim, Ctx, GlassPanel, Hit, IconKind, Node, ink, mix, rgb};

const LEDS: [(&str, Color); 6] = [
    ("blue", rgb(10, 132, 255)),
    ("purple", rgb(175, 82, 222)),
    ("red", rgb(255, 69, 58)),
    ("green", rgb(48, 209, 88)),
    ("warm", rgb(255, 176, 84)),
    ("white", rgb(236, 238, 245)),
];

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
            child: Box::new(Node::Col(18.0, vec![
                Node::Col(2.0, vec![
                    Node::Text("Bedroom".into(), 30.0, Weight::Bold, ink(0.95)),
                    Node::Text("Elo Home · 2 devices".into(), 14.0, Weight::Regular, ink(0.5)),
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
                Node::Button { id: "sleep", label: "Sleep mode".into(), color: rgb(10, 122, 255) },
                Node::Text(self.last.clone(), 13.0, Weight::Regular, ink(0.45)),
            ])),
        }
    }

    fn dock() -> Node {
        let icon = |id, kind| Node::Icon { id, kind };
        Node::Glass {
            id: "dock",
            pad: 10.0,
            radius: 30.0,
            child: Box::new(Node::Row(12.0, vec![
                icon("home", IconKind::Home),
                icon("files", IconKind::Files),
                icon("photos", IconKind::Photos),
                icon("studio", IconKind::Studio),
                icon("pixel", IconKind::Pixel),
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
    wallpaper: Option<ImageBrush>,
    state: Bedroom,
    anim: Anim,
    hits: Vec<(Rect, Hit)>,
    mouse: Point,
    pressed: Option<&'static str>,
    dragging: Option<Hit>,
    card_off: Vec2,
    grab: Vec2,
    last_frame: Instant,
}

impl App {
    fn hit_at(&self, p: Point) -> Option<Hit> {
        self.hits.iter().rev().find(|(r, _)| r.contains(p)).map(|(_, h)| *h)
    }

    fn drag(&mut self, h: Hit) {
        match h {
            Hit::Slider("temp", x0, x1, min, max) => {
                let f = ((self.mouse.x - x0) / (x1 - x0)).clamp(0.0, 1.0);
                let v = (min + f * (max - min)).round();
                if v != self.state.temp {
                    self.state.temp = v;
                    self.state.ac_cmd();
                }
            }
            Hit::Panel("card") => self.card_off = self.mouse.to_vec2() - self.grab,
            _ => {}
        }
    }

    fn press(&mut self, h: Hit) {
        match h {
            Hit::Toggle => {
                self.state.ac_on = !self.state.ac_on;
                self.state.ac_cmd();
            }
            Hit::Swatch(i) => {
                self.state.led = i;
                self.state.led_cmd();
            }
            Hit::Button(id) => self.pressed = Some(id),
            Hit::Slider(..) => {
                self.dragging = Some(h);
                self.drag(h);
            }
            Hit::Panel("card") => {
                self.grab = self.mouse.to_vec2() - self.card_off;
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
                    app => self.state.command(format!("→ open {app}")),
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

        let (pw, ph) = (gpu.surface.config.width, gpu.surface.config.height);
        let scale = gpu.window.scale_factor();
        let (w, h) = (pw as f64 / scale, ph as f64 / scale);

        // Wallpaper, once at full res and once at 1/4 res as the blur source.
        let mut wall = Scene::new();
        draw_wallpaper(&mut wall, &mut self.anim, &self.state, self.wallpaper.as_ref(), w, h);
        let mut bg = Scene::new();
        bg.append(&wall, Some(Affine::scale(scale)));
        let (bw, bh) = ((pw / 4).max(1), (ph / 4).max(1));
        let mut blur = Scene::new();
        blur.append(&wall, Some(Affine::scale_non_uniform(bw as f64 / w, bh as f64 / h)));

        // Controls.
        let mut layer = Scene::new();
        let body = self.state.body();
        let dock = Bedroom::dock();
        let mut cx = Ctx {
            scene: &mut layer,
            fonts: &self.fonts,
            anim: &mut self.anim,
            hits: Vec::new(),
            glass: Vec::new(),
            mouse: self.mouse,
            pressed: self.pressed,
            active: match self.dragging {
                Some(Hit::Slider(id, ..)) => Some(id),
                // Debug: --hold-knob keeps the knob lifted (for screenshots).
                _ if std::env::args().any(|a| a == "--hold-knob") => Some("temp"),
                _ => None,
            },
        };
        let dw = dock.width().unwrap();
        let dh = dock.height(dw);
        let cw = (w - 56.0).min(400.0);
        let ch = body.height(cw);
        let cy = ((h - dh - 24.0 - ch) / 2.0).max(24.0);
        body.draw(&mut cx, (w - cw) / 2.0 + self.card_off.x, cy + self.card_off.y, cw);
        dock.draw(&mut cx, (w - dw) / 2.0, h - dh - 18.0, dw);
        self.hits = cx.hits;
        // Base panels first, overlay glass (lifted knob) last.
        let mut panels: Vec<GlassPanel> = cx
            .glass
            .iter()
            .map(|g| GlassPanel { rect: g.rect.scale_from_origin(scale), radius: g.radius * scale, ..*g })
            .collect();
        panels.sort_by_key(|g| g.overlay);
        let mut ui = Scene::new();
        ui.append(&layer, Some(Affine::scale(scale)));

        let dev = &self.ctx.devices[gpu.surface.dev_id];
        let t = gpu.compositor.ensure(&dev.device, pw, ph);
        let params = |width, height, base_color| RenderParams { base_color, width, height, antialiasing_method: AaConfig::Area };
        let clear = Color::from_rgba8(0, 0, 0, 0);
        for (scene, view, p) in [
            (&bg, &t.bg.view, params(pw, ph, Color::BLACK)),
            (&blur, &t.blur.view, params(bw, bh, Color::BLACK)),
            (&ui, &t.ui.view, params(pw, ph, clear)),
        ] {
            gpu.renderer.render_to_texture(&dev.device, &dev.queue, scene, view, &p).expect("render failed");
        }

        let frame = match gpu.surface.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(t) | CurrentSurfaceTexture::Suboptimal(t) => t,
            _ => {
                gpu.window.request_redraw();
                return;
            }
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mouse = Point::new(self.mouse.x * scale, self.mouse.y * scale);
        gpu.compositor.draw(&dev.device, &dev.queue, &view, scale, mouse, &panels);
        gpu.window.pre_present_notify();
        dev.queue.present(frame);

        if self.anim.busy {
            gpu.window.request_redraw();
        }
    }
}

/// Soft dusk wallpaper: layered dunes with gentle gradients, plus room-reactive light
/// (LED color near the top, warm/cool air glow at the bottom).
fn draw_wallpaper(s: &mut Scene, anim: &mut Anim, st: &Bedroom, photo: Option<&ImageBrush>, w: f64, h: f64) {
    if let Some(img) = photo {
        // Photo wallpaper, scaled to cover the window, plus a soft LED-colored glow.
        let (iw, ih) = (img.image.width as f64, img.image.height as f64);
        let k = (w / iw).max(h / ih);
        let tf = Affine::translate(((w - iw * k) / 2.0, (h - ih * k) / 2.0)) * Affine::scale(k);
        s.draw_image(img, tf);
        let led = LEDS[st.led].1.components;
        let c = [0, 1, 2].map(|i| anim.spring(&format!("glow:{i}"), led[i] as f64) as f32);
        glow(s, w * 0.15, h * 0.2, w * 0.45, Color::new([c[0], c[1], c[2], 0.30]));
        return;
    }

    let sky = Gradient::new_linear((0.0, 0.0), (0.0, h)).with_stops([
        rgb(255, 214, 170),
        rgb(246, 160, 150),
        rgb(160, 130, 200),
        rgb(70, 86, 170),
    ]);
    s.fill(Fill::NonZero, Affine::IDENTITY, &sky, None, &Rect::new(0.0, 0.0, w, h));

    // Sun glow and LED glow.
    glow(s, w * 0.78, h * 0.16, w * 0.7, rgb(255, 244, 214).with_alpha(0.9));
    let led = LEDS[st.led].1.components;
    let c = [0, 1, 2].map(|i| anim.spring(&format!("glow:{i}"), led[i] as f64) as f32);
    glow(s, w * 0.18, h * 0.22, w * 0.8, Color::new([c[0], c[1], c[2], 0.55]));

    // Dunes, back to front.
    let dunes = [
        (0.46, 0.38, 0.55, rgb(232, 140, 160), rgb(180, 120, 200)),
        (0.60, 0.70, 0.52, rgb(150, 110, 200), rgb(90, 100, 200)),
        (0.74, 0.58, 0.86, rgb(80, 96, 190), rgb(40, 52, 130)),
        (0.88, 0.95, 0.80, rgb(46, 58, 140), rgb(24, 30, 80)),
    ];
    for (i, (y0, y1, y2, top, bottom)) in dunes.into_iter().enumerate() {
        let mut p = BezPath::new();
        p.move_to((0.0, h * y0));
        p.curve_to((w * 0.3, h * (y0 - 0.12)), (w * 0.55, h * y1), (w, h * y2 - h * 0.06 * i as f64));
        p.line_to((w, h));
        p.line_to((0.0, h));
        p.close_path();
        let g = Gradient::new_linear((0.0, h * y0 - h * 0.1), (w * 0.3, h)).with_stops([top, bottom]);
        s.fill(Fill::NonZero, Affine::IDENTITY, &g, None, &p);
    }

    // Silk ribbons: bundles of thin translucent curves. Fine detail is what lets
    // the glass show its refraction.
    let silk = [
        (0.30, 0.18, rgb(255, 236, 214), rgb(255, 150, 170)),
        (0.55, -0.12, rgb(255, 190, 220), rgb(150, 140, 255)),
        (0.72, 0.10, rgb(170, 200, 255), rgb(90, 120, 230)),
    ];
    for (b, (base, tilt, c0, c1)) in silk.into_iter().enumerate() {
        for k in 0..18 {
            let t = k as f64 / 17.0;
            let y = h * (base + 0.05 * t);
            let mut p = BezPath::new();
            p.move_to((-20.0, y + h * tilt));
            p.curve_to(
                (w * 0.30, y - h * (0.16 - 0.05 * t)),
                (w * 0.62, y + h * (0.14 + 0.03 * b as f64)),
                (w + 20.0, y - h * tilt * 0.6),
            );
            let col = mix(c0, c1, t).with_alpha((0.10 + 0.22 * (1.0 - (t - 0.5).abs() * 2.0)) as f32);
            s.stroke(&Stroke::new(1.0 + 3.0 * (1.0 - t)), Affine::IDENTITY, col, None, &p);
        }
    }

    // Air conditioner light: cool cyan to warm amber, only while on.
    let on = anim.spring("glow:ac", st.ac_on as u8 as f64);
    let heat = (st.temp - 16.0) / 14.0;
    let air = mix(rgb(120, 220, 255), rgb(255, 150, 80), heat);
    glow(s, w * 0.8, h * 0.82, w * 0.9, air.with_alpha((0.55 * on) as f32));
}

/// Looks for ELO_WALLPAPER, then wallpaper.jpg/.jpeg/.png in the current folder.
fn load_wallpaper() -> Option<ImageBrush> {
    let mut paths: Vec<std::path::PathBuf> = std::env::var_os("ELO_WALLPAPER").map(Into::into).into_iter().collect();
    for name in ["wallpaper.jpg", "wallpaper.jpeg", "wallpaper.png"] {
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

fn glow(s: &mut Scene, x: f64, y: f64, size: f64, c: Color) {
    let r = Rect::new(x - size / 2.0, y - size / 2.0, x + size / 2.0, y + size / 2.0);
    s.draw_blurred_rounded_rect(Affine::IDENTITY, r, c, size / 2.0, size / 4.0);
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gpu.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("ELO UI — Bedroom")
            .with_inner_size(PhysicalSize::new(1920, 1080))
            .with_maximized(true)
            .with_min_inner_size(LogicalSize::new(440.0, 720.0));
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
    let mut app = App {
        ctx: RenderContext::new(),
        gpu: None,
        fonts: Fonts::load(),
        wallpaper: load_wallpaper(),
        state: Bedroom { ac_on: true, temp: 23.0, led: 0, last: "Drag the panel — the glass bends what is behind it".into() },
        anim: Anim::default(),
        hits: Vec::new(),
        mouse: Point::ZERO,
        pressed: None,
        dragging: None,
        card_off: Vec2::ZERO,
        grab: Vec2::ZERO,
        last_frame: Instant::now(),
    };
    el.run_app(&mut app).expect("run");
}
