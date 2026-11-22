//! The wgpu-backed command emitter and offscreen rasterizer.
//!
//! [`GpuRasterizer`] is constructed from an **injected** device, queue and
//! target texture format. It creates no instance, adapter, surface or window
//! on its own. Rendering produces an RGBA8 `Vec<u8>` read back from an
//! offscreen texture, which makes the back end testable without presentation.
//!
//! The semantic lowering lives in the wgpu-free [`super::translate`] module;
//! this file only turns [`GpuQuad`]s into draw calls and handles readback.

use std::future::Future;
use std::sync::mpsc;
use std::task::{Context, Poll, Waker};

use crate::display_list::DisplayList;

use super::translate::{translate_to_quads, GpuQuad, PixelRect};
use super::GpuError;

const SOLID_SHADER: &str = r#"
struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};

@vertex
fn vs_main(
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
) -> VertexOut {
    var out: VertexOut;
    out.position = vec4<f32>(pos, 0.0, 1.0);
    out.uv = uv;
    out.color = color;
    return out;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    return in.color;
}
"#;

const TEXTURED_SHADER: &str = r#"
@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var tex_sampler: sampler;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};

@vertex
fn vs_main(
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
) -> VertexOut {
    var out: VertexOut;
    out.position = vec4<f32>(pos, 0.0, 1.0);
    out.uv = uv;
    out.color = color;
    return out;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let texel = textureSample(tex, tex_sampler, in.uv);
    return vec4<f32>(in.color.rgb * texel.rgb, in.color.a * texel.a);
}
"#;

/// Six vertices (two triangles) per quad, eight `f32` per vertex:
/// `x, y, u, v, r, g, b, a`. Positions are already in NDC; the fragment
/// colour is straight alpha and is blended with non-premultiplied src-over.
const VERTEX_FLOATS: usize = 8;
const VERTS_PER_QUAD: usize = 6;

fn align256(value: u32) -> u32 {
    (value + 255) / 256 * 256
}

/// Blocking driver for wgpu's immediately-ready native futures.
///
/// Only native backends are enabled (no `webgpu` feature), and wgpu-core
/// returns `Poll::Ready` from `request_adapter`/`request_device` immediately,
/// so a no-op waker is sufficient. The bounded yield loop is a safety net for
/// a backend that needs another poll tick; it never spins forever.
fn block_on<F: Future>(future: F) -> Option<F::Output> {
    let mut future = Box::pin(future);
    let waker: &Waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    for _ in 0..4096 {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(value) => return Some(value),
            Poll::Pending => std::thread::yield_now(),
        }
    }
    None
}

/// Deterministically requests a headless-capable adapter and device.
///
/// This function is the **only** place in the renderer that probes for a GPU,
/// and callers must invoke it explicitly (typically via
/// [`GpuSurface::with_default_adapter`](super::GpuSurface::with_default_adapter)).
/// Selection is fixed: no compatible surface, `LowPower` preference (which
/// also finds software adapters), fallback adapters allowed, default limits
/// of the chosen adapter. No window is created.
pub fn request_headless_device() -> Result<(wgpu::Device, wgpu::Queue), GpuError> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY,
        flags: wgpu::InstanceFlags::empty(),
        dx12_shader_compiler: wgpu::Dx12Compiler::default(),
        gles_minor_version: wgpu::Gles3MinorVersion::default(),
    });
    let options = wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        force_fallback_adapter: false,
        compatible_surface: None,
    };
    let adapter = block_on(instance.request_adapter(&options))
        .flatten()
        .ok_or(GpuError::NoAdapter)?;
    let descriptor = wgpu::DeviceDescriptor {
        label: Some("gudea-renderer gpu"),
        required_features: wgpu::Features::empty(),
        required_limits: adapter.limits(),
    };
    let pair = block_on(adapter.request_device(&descriptor, None))
        .ok_or_else(|| GpuError::DeviceRequest("device request did not complete".into()))?
        .map_err(|e| GpuError::DeviceRequest(format!("{e:?}")))?;
    Ok(pair)
}

/// Replays display lists with wgpu using an injected device and queue.
///
/// Construction never probes adapters: supply your own device/queue (for
/// example from [`request_headless_device`]) and target format. The software
/// rasterizer remains the default path in this crate.
pub struct GpuRasterizer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    solid_pipeline: wgpu::RenderPipeline,
    textured_pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    nearest_sampler: wgpu::Sampler,
    bilinear_sampler: wgpu::Sampler,
}

impl GpuRasterizer {
    /// Creates a rasterizer from injected GPU handles and target format.
    pub fn new(device: wgpu::Device, queue: wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gudea-renderer image bind group layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let sampler = |filter: wgpu::FilterMode| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("gudea-renderer image sampler"),
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                address_mode_w: wgpu::AddressMode::ClampToEdge,
                mag_filter: filter,
                min_filter: filter,
                mipmap_filter: wgpu::FilterMode::Nearest,
                ..Default::default()
            })
        };

        let solid_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gudea-renderer solid shader"),
            source: wgpu::ShaderSource::Wgsl(SOLID_SHADER.into()),
        });
        let textured_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gudea-renderer textured shader"),
            source: wgpu::ShaderSource::Wgsl(TEXTURED_SHADER.into()),
        });

        let vertex_buffers = [wgpu::VertexBufferLayout {
            array_stride: (VERTEX_FLOATS * std::mem::size_of::<f32>()) as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x2,
                    offset: 0,
                    shader_location: 0,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x2,
                    offset: 8,
                    shader_location: 1,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x4,
                    offset: 16,
                    shader_location: 2,
                },
            ],
        }];

        let targets = [Some(wgpu::ColorTargetState {
            format,
            blend: Some(wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::SrcAlpha,
                    dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                    operation: wgpu::BlendOperation::Add,
                },
            }),
            write_mask: wgpu::ColorWrites::ALL,
        })];

        let empty_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gudea-renderer solid layout"),
            bind_group_layouts: &[],
            push_constant_ranges: &[],
        });
        let textured_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gudea-renderer textured layout"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });

        let make_pipeline =
            |module: &wgpu::ShaderModule, layout: &wgpu::PipelineLayout| -> wgpu::RenderPipeline {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("gudea-renderer quad pipeline"),
                    layout: Some(layout),
                    vertex: wgpu::VertexState {
                        module,
                        entry_point: "vs_main",
                        buffers: &vertex_buffers,
                    },
                    fragment: Some(wgpu::FragmentState {
                        module,
                        entry_point: "fs_main",
                        targets: &targets,
                    }),
                    primitive: wgpu::PrimitiveState {
                        topology: wgpu::PrimitiveTopology::TriangleList,
                        ..Default::default()
                    },
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState::default(),
                    multiview: None,
                })
            };

        let solid_pipeline = make_pipeline(&solid_module, &empty_layout);
        let textured_pipeline = make_pipeline(&textured_module, &textured_layout);
        let nearest_sampler = sampler(wgpu::FilterMode::Nearest);
        let bilinear_sampler = sampler(wgpu::FilterMode::Linear);
        Self {
            device,
            queue,
            format,
            solid_pipeline,
            textured_pipeline,
            bind_group_layout,
            nearest_sampler,
            bilinear_sampler,
        }
    }

    /// The injected target format.
    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    /// Renders `list` into an offscreen target and reads back straight RGBA8
    /// bytes (`width * height * 4`, row-major, top-left origin).
    pub fn render(&self, list: &DisplayList, width: u32, height: u32) -> Result<Vec<u8>, GpuError> {
        if width == 0 || height == 0 {
            return Err(GpuError::InvalidDimensions(width, height));
        }
        if !matches!(
            self.format,
            wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm
        ) {
            return Err(GpuError::UnsupportedFormat(self.format));
        }
        let max_dim = self.device.limits().max_texture_dimension_2d;
        if width > max_dim || height > max_dim {
            return Err(GpuError::InvalidDimensions(width, height));
        }

        let quads = translate_to_quads(list, width, height);
        let vertices = build_vertices(&quads, width, height);

        let target = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("gudea-renderer gpu target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());

        let vertex_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gudea-renderer quad vertices"),
            size: (vertices.len() * std::mem::size_of::<f32>()).max(4) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let vertex_bytes = f32_to_bytes(&vertices);
        if !vertex_bytes.is_empty() {
            self.queue.write_buffer(&vertex_buffer, 0, &vertex_bytes);
        }

        // Textures and views must outlive the bind groups' creation; wgpu keeps
        // its own references after `create_bind_group`, so dropping the views
        // afterwards is safe.
        let mut image_textures: Vec<wgpu::Texture> = Vec::new();
        let mut bind_groups: Vec<Option<wgpu::BindGroup>> = Vec::with_capacity(quads.len());
        for quad in &quads {
            let Some(image) = quad.image.as_deref() else {
                bind_groups.push(None);
                continue;
            };
            let (iw, ih) = image.dimensions();
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("gudea-renderer image texture"),
                size: wgpu::Extent3d {
                    width: iw.max(1),
                    height: ih.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            if iw > 0 && ih > 0 {
                self.queue.write_texture(
                    wgpu::ImageCopyTexture {
                        texture: &texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    image.as_raw(),
                    wgpu::ImageDataLayout {
                        offset: 0,
                        bytes_per_row: Some(iw * 4),
                        rows_per_image: Some(ih),
                    },
                    wgpu::Extent3d {
                        width: iw,
                        height: ih,
                        depth_or_array_layers: 1,
                    },
                );
            }
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let sampler = match quad.filter {
                crate::display_list::ImageFilter::Nearest => &self.nearest_sampler,
                crate::display_list::ImageFilter::Bilinear => &self.bilinear_sampler,
            };
            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("gudea-renderer image bind group"),
                layout: &self.bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    },
                ],
            });
            bind_groups.push(Some(bind_group));
            image_textures.push(texture);
        }

        let row_bytes = width * 4;
        let padded_row = align256(row_bytes);
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gudea-renderer readback"),
            size: (padded_row * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("gudea-renderer gpu commands"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("gudea-renderer gpu pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.0,
                            g: 0.0,
                            b: 0.0,
                            a: 0.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
            });
            if !quads.is_empty() {
                pass.set_vertex_buffer(0, vertex_buffer.slice(..));
                for (index, quad) in quads.iter().enumerate() {
                    if let Some(scissor) = effective_scissor(quad.scissor, width, height) {
                        pass.set_scissor_rect(scissor.x, scissor.y, scissor.width, scissor.height);
                    } else {
                        // An empty clip: issue no draw for this quad.
                        continue;
                    }
                    let start = (index * VERTS_PER_QUAD) as u32;
                    if quad.is_textured() {
                        pass.set_pipeline(&self.textured_pipeline);
                        if let Some(Some(bind_group)) = bind_groups.get(index) {
                            pass.set_bind_group(0, bind_group, &[]);
                        }
                    } else {
                        pass.set_pipeline(&self.solid_pipeline);
                    }
                    pass.draw(start..start + VERTS_PER_QUAD as u32, 0..1);
                }
            }
        }
        encoder.copy_texture_to_buffer(
            wgpu::ImageCopyTexture {
                texture: &target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::ImageCopyBuffer {
                buffer: &staging,
                layout: wgpu::ImageDataLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));

        let readback_slice = staging.slice(..);
        let (tx, rx) = mpsc::channel();
        readback_slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv()
            .map_err(|e| GpuError::MapFailed(e.to_string()))?
            .map_err(|e| GpuError::MapFailed(format!("{e:?}")))?;

        let view = readback_slice.get_mapped_range();
        let bgra = matches!(self.format, wgpu::TextureFormat::Bgra8Unorm);
        let mut out = Vec::with_capacity(row_bytes as usize * height as usize);
        for y in 0..height as usize {
            let begin = y * padded_row as usize;
            let row = &view[begin..begin + row_bytes as usize];
            if bgra {
                for px in row.chunks_exact(4) {
                    out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
                }
            } else {
                out.extend_from_slice(row);
            }
        }
        drop(view);
        staging.unmap();
        Ok(out)
    }
}

/// Returns the scissor to use, or `None` when the quad is fully clipped away.
fn effective_scissor(scissor: Option<PixelRect>, width: u32, height: u32) -> Option<PixelRect> {
    let rect = scissor.unwrap_or(PixelRect::new(0, 0, width, height));
    rect.clamp_to(width, height)
        .filter(|r| r.width > 0 && r.height > 0)
}

fn build_vertices(quads: &[GpuQuad], width: u32, height: u32) -> Vec<f32> {
    let mut out = Vec::with_capacity(quads.len() * VERTS_PER_QUAD * VERTEX_FLOATS);
    let w = width as f32;
    let h = height as f32;
    for quad in quads {
        let r = &quad.rect;
        // Pixel space → NDC: x right, y down flipped to WebGPU clip space.
        let x0 = (r.x / w) * 2.0 - 1.0;
        let y0 = 1.0 - (r.y / h) * 2.0;
        let x1 = ((r.x + r.width) / w) * 2.0 - 1.0;
        let y1 = (1.0 - (r.y + r.height) / h) * 2.0 - 1.0;
        let a = quad.alpha.clamp(0.0, 1.0);
        let c = [
            quad.color.r as f32 / 255.0,
            quad.color.g as f32 / 255.0,
            quad.color.b as f32 / 255.0,
            a,
        ];
        // (x, y, u, v, r, g, b, a) — two triangles, top-left → bottom-right.
        out.extend_from_slice(&[x0, y0, 0.0, 0.0, c[0], c[1], c[2], c[3]]);
        out.extend_from_slice(&[x1, y0, 1.0, 0.0, c[0], c[1], c[2], c[3]]);
        out.extend_from_slice(&[x0, y1, 0.0, 1.0, c[0], c[1], c[2], c[3]]);
        out.extend_from_slice(&[x1, y0, 1.0, 0.0, c[0], c[1], c[2], c[3]]);
        out.extend_from_slice(&[x1, y1, 1.0, 1.0, c[0], c[1], c[2], c[3]]);
        out.extend_from_slice(&[x0, y1, 0.0, 1.0, c[0], c[1], c[2], c[3]]);
    }
    out
}

/// Copies vertex floats into a byte buffer in native byte order, without any
/// pointer casts or `unsafe` code.
fn f32_to_bytes(values: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(values.len() * std::mem::size_of::<f32>());
    for value in values {
        bytes.extend_from_slice(&value.to_ne_bytes());
    }
    bytes
}
