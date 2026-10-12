//! Final pass: combines wallpaper, blur source and UI layer through the Liquid Glass shader.

use vello::kurbo::Point;

use crate::view::GlassPanel;
use vello::wgpu::{self, Device, Queue, TextureFormat, TextureView};

pub const MAX_PANELS: usize = 16;
pub const SUPERSAMPLE: u32 = 3;

pub struct Layer {
    _tex: wgpu::Texture,
    pub view: TextureView,
}

fn layer(device: &Device, w: u32, h: u32) -> Layer {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    Layer { _tex: tex, view }
}

pub struct Targets {
    pub size: (u32, u32),
    pub bg: Layer,
    pub blur: Layer,
    pub ui: Layer,
    bind: wgpu::BindGroup,
}

pub struct Compositor {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniforms: wgpu::Buffer,
    pub targets: Option<Targets>,
}

impl Compositor {
    pub fn new(device: &Device, format: TextureFormat) -> Self {
        let tex_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("glass"),
            entries: &[
                tex_entry(0),
                tex_entry(1),
                tex_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("glass"),
            source: wgpu::ShaderSource::Wgsl(include_str!("glass.wgsl").into()),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("glass"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("glass uniforms"),
            size: 32 + 48 * MAX_PANELS as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Compositor { pipeline, layout, sampler, uniforms, targets: None }
    }

    /// (Re)creates the layers when the window size changes. Wallpaper and UI are rendered at
    /// SUPERSAMPLE x the window size; sampling at pixel centers then averages each block,
    /// which removes jaggies from every edge (shapes, text, glass rims).
    pub fn ensure(&mut self, device: &Device, w: u32, h: u32) -> &Targets {
        if self.targets.as_ref().map(|t| t.size) != Some((w, h)) {
            let bg = layer(device, w * SUPERSAMPLE, h * SUPERSAMPLE);
            let blur = layer(device, w / 2, h / 2);
            let ui = layer(device, w * SUPERSAMPLE, h * SUPERSAMPLE);
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&bg.view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&blur.view) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&ui.view) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry { binding: 4, resource: self.uniforms.as_entire_binding() },
                ],
            });
            self.targets = Some(Targets { size: (w, h), bg, blur, ui, bind });
        }
        self.targets.as_ref().unwrap()
    }

    /// Draws the composed frame. Panels and mouse are in physical pixels.
    pub fn draw(&self, device: &Device, queue: &Queue, out: &TextureView, scale: f64, mouse: Point, panels: &[GlassPanel]) {
        let t = self.targets.as_ref().unwrap();
        let mut b: Vec<u8> = Vec::with_capacity(32 + 48 * MAX_PANELS);
        b.extend((t.size.0 as f32).to_le_bytes());
        b.extend((t.size.1 as f32).to_le_bytes());
        b.extend((scale as f32).to_le_bytes());
        b.extend((panels.len().min(MAX_PANELS) as u32).to_le_bytes());
        for v in [mouse.x, mouse.y, 0.0, 0.0] {
            b.extend((v as f32).to_le_bytes());
        }
        for i in 0..MAX_PANELS {
            let p = panels.get(i).copied().unwrap_or_default();
            let r = p.rect;
            let group = if p.overlay { 2.0 } else if p.solo { 1.0 } else { 0.0 };
            let t = p.tint;
            for v in [r.x0, r.y0, r.x1, r.y1, p.radius, group, p.strength, p.triangle as u8 as f64, t[0], t[1], t[2], t[3]] {
                b.extend((v as f32).to_le_bytes());
            }
        }
        queue.write_buffer(&self.uniforms, 0, &b);

        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("glass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: out,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &t.bind, &[]);
            pass.draw(0..3, 0..1);
        }
        queue.submit([enc.finish()]);
    }
}
