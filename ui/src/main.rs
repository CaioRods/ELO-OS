//! ELO UI prototype: the "Bedroom" control panel rendered on the GPU with Vello.

mod text;
mod view;

use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Instant;

use vello::kurbo::{Affine, Point, Rect};
use vello::peniko::{Color, Fill, Gradient};
use vello::util::{RenderContext, RenderSurface};
use vello::wgpu::{self, CurrentSurfaceTexture};
use vello::{AaConfig, AaSupport, RenderParams, Renderer, RendererOptions, Scene};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Window, WindowId};

use text::{Fonts, Weight};
use view::{Anim, Ctx, Hit, Node, mix, white};

const LEDS: [(&str, Color); 6] = [
    ("blue", Color::from_rgba8(61, 123, 255, 255)),
    ("purple", Color::from_rgba8(175, 82, 222, 255)),
    ("red", Color::from_rgba8(255, 69, 58, 255)),
    ("green", Color::from_rgba8(48, 209, 88, 255)),
    ("warm", Color::from_rgba8(255, 176, 84, 255)),
    ("white", Color::from_rgba8(235, 240, 255, 255)),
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
            pad: 26.0,
            radius: 30.0,
            child: Box::new(Node::Col(18.0, vec![
                Node::Col(2.0, vec![
                    Node::Text("Bedroom".into(), 30.0, Weight::Bold, white(1.0)),
                    Node::Text("Elo Home · 2 devices".into(), 14.0, Weight::Regular, white(0.55)),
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
                Node::Button { id: "sleep", label: "Sleep mode".into(), prominent: true },
                Node::Text(self.last.clone(), 13.0, Weight::Regular, white(0.5)),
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
}

struct App {
    ctx: RenderContext,
    gpu: Option<Gpu>,
    fonts: Fonts,
    state: Bedroom,
    anim: Anim,
    hits: Vec<(Rect, Hit)>,
    mouse: Point,
    pressed: Option<&'static str>,
    dragging: Option<Hit>,
    last_frame: Instant,
}

impl App {
    fn hit_at(&self, p: Point) -> Option<Hit> {
        self.hits.iter().rev().find(|(r, _)| r.contains(p)).map(|(_, h)| *h)
    }

    fn drag(&mut self, h: Hit) {
        if let Hit::Slider("temp", x0, x1, min, max) = h {
            let f = ((self.mouse.x - x0) / (x1 - x0)).clamp(0.0, 1.0);
            let v = (min + f * (max - min)).round();
            if v != self.state.temp {
                self.state.temp = v;
                self.state.ac_cmd();
            }
        }
    }

    fn press(&mut self, h: Hit) {
        match h {
            Hit::Toggle(_) => {
                self.state.ac_on = !self.state.ac_on;
                self.state.ac_cmd();
            }
            Hit::Swatch(_, i) => {
                self.state.led = i;
                self.state.led_cmd();
            }
            Hit::Button(id) => self.pressed = Some(id),
            Hit::Slider(..) => {
                self.dragging = Some(h);
                self.drag(h);
            }
        }
    }

    fn release(&mut self) {
        if let Some(id) = self.pressed.take() {
            if matches!(self.hit_at(self.mouse), Some(Hit::Button(b)) if b == id) && id == "sleep" {
                self.state.ac_on = true;
                self.state.temp = 22.0;
                self.state.led = 2;
                self.state.command("→ Sleep mode: ac 22°C, led red".into());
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

        let mut scene = Scene::new();
        let mut layer = Scene::new();
        draw_backdrop(&mut layer, &mut self.anim, &self.state, w, h);
        let body = self.state.body();
        let mut cx = Ctx {
            scene: &mut layer,
            fonts: &self.fonts,
            anim: &mut self.anim,
            hits: Vec::new(),
            mouse: self.mouse,
            pressed: self.pressed,
        };
        let cw = (w - 56.0).min(420.0);
        let card_h = body.height(cw);
        body.draw(&mut cx, (w - cw) / 2.0, ((h - card_h) / 2.0).max(28.0), cw);
        self.hits = cx.hits;
        scene.append(&layer, Some(Affine::scale(scale)));

        let dev = &self.ctx.devices[gpu.surface.dev_id];
        let params = RenderParams {
            base_color: Color::BLACK,
            width: pw,
            height: ph,
            antialiasing_method: AaConfig::Area,
        };
        gpu.renderer
            .render_to_texture(&dev.device, &dev.queue, &scene, &gpu.surface.target_view, &params)
            .expect("render failed");
        let frame = match gpu.surface.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(t) | CurrentSurfaceTexture::Suboptimal(t) => t,
            _ => {
                gpu.window.request_redraw();
                return;
            }
        };
        let mut enc = dev.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        gpu.surface.blitter.copy(&dev.device, &mut enc, &gpu.surface.target_view, &view);
        dev.queue.submit([enc.finish()]);
        gpu.window.pre_present_notify();
        dev.queue.present(frame);

        if self.anim.busy {
            gpu.window.request_redraw();
        }
    }
}

/// Wallpaper: deep gradient plus soft light blobs that follow the room state
/// (LED color glow, warm/cold air glow).
fn draw_backdrop(s: &mut Scene, anim: &mut Anim, st: &Bedroom, w: f64, h: f64) {
    let bg = Gradient::new_linear((0.0, 0.0), (w, h)).with_stops([
        Color::from_rgba8(10, 14, 36, 255),
        Color::from_rgba8(26, 14, 56, 255),
        Color::from_rgba8(8, 34, 48, 255),
    ]);
    s.fill(Fill::NonZero, Affine::IDENTITY, &bg, None, &Rect::new(0.0, 0.0, w, h));

    let led = LEDS[st.led].1.components;
    let c = [0, 1, 2].map(|i| anim.spring(&format!("glow:{i}"), led[i] as f64) as f32);
    let glow = Color::new([c[0], c[1], c[2], 0.85]);
    blob(s, w * 0.22, h * 0.18, 300.0, glow);

    let on = anim.spring("glow:ac", st.ac_on as u8 as f64);
    let heat = (st.temp - 16.0) / 14.0;
    let air = mix(Color::from_rgba8(40, 200, 255, 255), Color::from_rgba8(255, 120, 60, 255), heat);
    blob(s, w * 0.85, h * 0.78, 340.0, air.with_alpha((0.15 + 0.6 * on) as f32));
    blob(s, w * 0.9, h * 0.1, 220.0, Color::from_rgba8(150, 70, 255, 140));
}

fn blob(s: &mut Scene, x: f64, y: f64, size: f64, c: Color) {
    let r = Rect::new(x - size / 2.0, y - size / 2.0, x + size / 2.0, y + size / 2.0);
    s.draw_blurred_rounded_rect(Affine::IDENTITY, r, c, size / 2.0, size / 3.5);
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gpu.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("ELO UI — Bedroom")
            .with_inner_size(LogicalSize::new(460.0, 680.0))
            .with_min_inner_size(LogicalSize::new(360.0, 600.0));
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
        window.request_redraw();
        self.gpu = Some(Gpu { window, surface, renderer });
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
                self.mouse = { let s = window.scale_factor(); Point::new(position.x / s, position.y / s) };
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
        state: Bedroom { ac_on: false, temp: 24.0, led: 0, last: "Tap a control — commands appear here".into() },
        anim: Anim::default(),
        hits: Vec::new(),
        mouse: Point::ZERO,
        pressed: None,
        dragging: None,
        last_frame: Instant::now(),
    };
    el.run_app(&mut app).expect("run");
}
