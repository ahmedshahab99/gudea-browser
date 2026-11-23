//! The wgpu-backed command emitter and offscreen rasterizer.
//!
//! [`GpuRasterizer`] is constructed from an **injected** device, queue and
//! target texture format. It creates no instance, adapter, surface or window
//! on its own. Rendering produces an RGBA8 `Vec<u8>` read back from an
//! offscreen texture, which makes the back end testable without presentation.
//!
//! The semantic lowering lives in the wgpu-free [`super::translate`] module;
//! this file only turns quads into draw calls and handles readback. Coverage
//! masks, shadow coverage and gradient stops are prepared on the CPU by the
//! translator; gradients are interpolated in sRGB by a small WGSL shader and
//! group opacity is a real offscreen pass, not per-draw alpha.

use std::collections::HashMap;
use std::future::Future;
use std::sync::mpsc;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use gudea_font::{FontBook, TextStyle};

use crate::display_list::{DisplayList, Gradient};
use crate::image::RgbaImage;

use super::translate::{
    build_gpu_passes, translate_display_list_with_fonts, FontContext, GpuFrame, GpuQuadKind,
    MAX_GRADIENT_STOPS,
};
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

/// Gradient sampler. Stops are packed as vec4 (rgba, 0–1) plus eight f32
/// offsets; interpolation is plain channel lerp in gamma-encoded **sRGB**
/// space, matching the software rasterizer's documented behaviour. No linear
/// light, no ICC/color management.
const GRADIENT_SHADER: &str = r#"
struct Params {
    meta: vec4<f32>,    // x: kind (0 linear, 1 radial), y: stop count
    line: vec4<f32>,    // start.xy, end.xy
    radial: vec4<f32>,  // center.xy, radius, unused
    local: vec4<f32>,   // local origin.xy, local size.xy
    colors: array<vec4<f32>, 8>,
    offsets: array<vec4<f32>, 2>,
};
@group(0) @binding(0) var<uniform> params: Params;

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

fn stop_offset(i: u32) -> f32 {
    return params.offsets[i / 4u][i % 4u];
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let n = min(u32(params.meta.y), 8u);
    if (n == 0u) {
        return vec4<f32>(0.0);
    }
    let p = params.local.xy + in.uv * params.local.zw;
    var t: f32 = 0.0;
    if (params.meta.x < 0.5) {
        let d = params.line.zw - params.line.xy;
        let len2 = dot(d, d);
        if (len2 > 0.0) {
            t = dot(p - params.line.xy, d) / len2;
        }
    } else if (params.radial.z > 0.0) {
        t = length(p - params.radial.xy) / params.radial.z;
    }
    t = clamp(t, 0.0, 1.0);

    var result = params.colors[0];
    for (var i = 1u; i < n; i = i + 1u) {
        let o1 = stop_offset(i);
        if (t <= o1) {
            let o0 = stop_offset(i - 1u);
            let f = select(0.0, (t - o0) / (o1 - o0), o1 > o0);
            result = vec4<f32>(
                mix(params.colors[i - 1u].rgb, params.colors[i].rgb, f),
                mix(params.colors[i - 1u].a, params.colors[i].a, f)
            );
            break;
        }
        result = params.colors[i];
    }
    return vec4<f32>(result.rgb, result.a * in.color.a);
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

struct FontConfig {
    book: Arc<FontBook>,
    style: TextStyle,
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
    gradient_pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    gradient_layout: wgpu::BindGroupLayout,
    nearest_sampler: wgpu::Sampler,
    bilinear_sampler: wgpu::Sampler,
    fonts: Option<FontConfig>,
}

impl GpuRasterizer {
    /// Creates a rasterizer from injected GPU handles and target format.
    /// Without configured fonts, `DrawText` is skipped (never faked).
    pub fn new(device: wgpu::Device, queue: wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        Self::with_font_config(device, queue, format, None)
    }

    /// Creates a rasterizer whose text path shapes and rasterizes coverage
    /// masks with the supplied [`FontBook`]/[`TextStyle`] and uploads them as
    /// a bounded glyph atlas texture.
    pub fn with_fonts(
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
        book: FontBook,
        style: TextStyle,
    ) -> Self {
        Self::with_font_config(
            device,
            queue,
            format,
            Some(FontConfig {
                book: Arc::new(book),
                style,
            }),
        )
    }

    fn with_font_config(
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
        fonts: Option<FontConfig>,
    ) -> Self {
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
        let gradient_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gudea-renderer gradient bind group layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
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
        let gradient_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gudea-renderer gradient shader"),
            source: wgpu::ShaderSource::Wgsl(GRADIENT_SHADER.into()),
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
        let gradient_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("gudea-renderer gradient layout"),
                bind_group_layouts: &[&gradient_layout],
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
        let gradient_pipeline = make_pipeline(&gradient_module, &gradient_pipeline_layout);
        let nearest_sampler = sampler(wgpu::FilterMode::Nearest);
        let bilinear_sampler = sampler(wgpu::FilterMode::Linear);
        Self {
            device,
            queue,
            format,
            solid_pipeline,
            textured_pipeline,
            gradient_pipeline,
            bind_group_layout,
            gradient_layout,
            nearest_sampler,
            bilinear_sampler,
            fonts,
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

        let font_context = self.fonts.as_ref().map(|f| FontContext {
            book: &f.book,
            style: &f.style,
        });
        let mut quads = Vec::new();
        translate_display_list_with_fonts(list, width, height, font_context, &mut quads);
        let frame = build_gpu_passes(&quads, width, height);
        let vertices = build_frame_vertices(&frame, width, height);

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

        // Offscreen targets for groups. Kept in `group_textures`, views in
        // `group_views`, and bind groups for compositing in `group_bind_groups`.
        let mut group_textures: Vec<wgpu::Texture> = Vec::with_capacity(frame.group_count);
        let mut group_views: Vec<wgpu::TextureView> = Vec::with_capacity(frame.group_count);
        let mut group_bind_groups: Vec<wgpu::BindGroup> = Vec::with_capacity(frame.group_count);
        for index in 0..frame.group_count {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("gudea-renderer group target"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                // Match the target format so the same render pipelines are
                // valid when compositing into a BGRA readback surface.
                format: self.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("gudea-renderer group bind group"),
                layout: &self.bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.nearest_sampler),
                    },
                ],
            });
            group_bind_groups.push(bind_group);
            group_views.push(view);
            group_textures.push(texture);
            let _ = index;
        }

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

        let resources = self.prepare_resources(&frame);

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
        let mut global_ordinal = 0usize;
        for pass in &frame.passes {
            let view = if pass.target == 0 {
                &target_view
            } else {
                &group_views[pass.target - 1]
            };
            let load = if pass.clear {
                wgpu::LoadOp::Clear(wgpu::Color {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.0,
                })
            } else {
                wgpu::LoadOp::Load
            };
            let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("gudea-renderer gpu pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
            });
            if !pass.draws.is_empty() {
                render_pass.set_vertex_buffer(0, vertex_buffer.slice(..));
            }
            for draw in &pass.draws {
                let ordinal = global_ordinal;
                global_ordinal += 1;
                let scissor = match draw.quad.scissor {
                    Some(s) => {
                        if s.width == 0 || s.height == 0 {
                            continue;
                        }
                        match effective_scissor(Some(s), width, height) {
                            Some(sc) => sc,
                            None => continue,
                        }
                    }
                    None => super::PixelRect::new(0, 0, width, height),
                };
                // Always set the scissor: a later unclipped draw in the same
                // pass must not inherit an earlier clip's scissor.
                render_pass.set_scissor_rect(scissor.x, scissor.y, scissor.width, scissor.height);
                set_pipeline_for(
                    &mut render_pass,
                    self,
                    &resources,
                    &group_bind_groups,
                    &draw.quad,
                    ordinal,
                );
                render_pass.draw(
                    draw.vertex_start..draw.vertex_start + VERTS_PER_QUAD as u32,
                    0..1,
                );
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

    /// Uploads every texture/uniform needed by the frame. Returned handles
    /// are kept alive until after `queue.submit`.
    fn prepare_resources(&self, frame: &GpuFrame) -> Resources {
        let mut resources = Resources::default();
        for pass in &frame.passes {
            for draw in &pass.draws {
                // One gradient-uniform slot per draw, in paint order, so the
                // render loop can index it by its global draw ordinal.
                resources.gradient_groups.push(None);
                let slot = resources.gradient_groups.len() - 1;
                match &draw.quad.kind {
                    GpuQuadKind::Image | GpuQuadKind::Shadow { .. } => {
                        if let Some(image) = &draw.quad.image {
                            self.upload_image(&mut resources, image, draw.quad.filter);
                        }
                    }
                    GpuQuadKind::Text { atlas, .. } => {
                        if resources.atlas_key.is_none() {
                            let image = atlas.image_snapshot();
                            let key = Arc::as_ptr(&image) as usize;
                            self.upload_image(
                                &mut resources,
                                &image,
                                crate::display_list::ImageFilter::Nearest,
                            );
                            resources.atlas_key = Some(key);
                        }
                    }
                    GpuQuadKind::Gradient {
                        gradient,
                        local_rect,
                    } => {
                        let bytes = gradient_uniform(gradient, *local_rect);
                        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("gudea-renderer gradient uniforms"),
                            size: bytes.len() as u64,
                            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        });
                        self.queue.write_buffer(&buffer, 0, &bytes);
                        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("gudea-renderer gradient bind group"),
                            layout: &self.gradient_layout,
                            entries: &[wgpu::BindGroupEntry {
                                binding: 0,
                                resource: buffer.as_entire_binding(),
                            }],
                        });
                        resources.gradient_groups[slot] = Some((buffer, group));
                    }
                    _ => {}
                }
            }
        }
        resources
    }

    /// Uploads one RGBA8 image if it has not already been uploaded (identity
    /// by `Arc` pointer), and records its bind group.
    fn upload_image(
        &self,
        resources: &mut Resources,
        image: &Arc<RgbaImage>,
        filter: crate::display_list::ImageFilter,
    ) {
        let key = Arc::as_ptr(image) as usize;
        if resources.image_groups.contains_key(&key) {
            return;
        }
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
        let sampler = match filter {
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
        resources.image_groups.insert(key, bind_group);
        resources.textures.push(texture);
    }
}

/// Uploaded GPU resources for one frame. Textures/buffers are retained until
/// the command buffer has been submitted.
#[derive(Default)]
struct Resources {
    #[allow(dead_code)]
    textures: Vec<wgpu::Texture>,
    image_groups: HashMap<usize, wgpu::BindGroup>,
    atlas_key: Option<usize>,
    gradient_groups: Vec<Option<(wgpu::Buffer, wgpu::BindGroup)>>,
}

/// Packs gradient geometry and stops into the WGSL uniform block (224 bytes).
fn gradient_uniform(gradient: &Gradient, local_rect: gudea_layout::Rect) -> Vec<u8> {
    let (kind, line, radial, stops) = match gradient {
        Gradient::Linear(g) => (
            0.0f32,
            [g.start.0, g.start.1, g.end.0, g.end.1],
            [0.0f32; 4],
            &g.stops,
        ),
        Gradient::Radial(g) => (
            1.0f32,
            [0.0f32; 4],
            [g.center.0, g.center.1, g.radius, 0.0],
            &g.stops,
        ),
    };
    let count = stops.len().min(MAX_GRADIENT_STOPS);
    let mut words: Vec<f32> = Vec::with_capacity(56);
    words.extend_from_slice(&[kind, count as f32, 0.0, 0.0]);
    words.extend_from_slice(&line);
    words.extend_from_slice(&radial);
    words.extend_from_slice(&[
        local_rect.x,
        local_rect.y,
        local_rect.width,
        local_rect.height,
    ]);
    for stop in stops.iter().take(MAX_GRADIENT_STOPS) {
        words.extend_from_slice(&[
            stop.color.r as f32 / 255.0,
            stop.color.g as f32 / 255.0,
            stop.color.b as f32 / 255.0,
            stop.color.a as f32 / 255.0,
        ]);
    }
    for _ in count..MAX_GRADIENT_STOPS {
        words.extend_from_slice(&[0.0; 4]);
    }
    let mut offsets = [0.0f32; 8];
    for (i, stop) in stops.iter().take(MAX_GRADIENT_STOPS).enumerate() {
        offsets[i] = stop.offset;
    }
    words.extend_from_slice(&offsets);
    f32_to_bytes(&words)
}

/// Selects the pipeline and bind group for one draw. `ordinal` is the draw's
/// global index in paint order, which indexes the gradient uniform list.
fn set_pipeline_for<'a>(
    pass: &mut wgpu::RenderPass<'a>,
    rasterizer: &'a GpuRasterizer,
    resources: &'a Resources,
    group_bind_groups: &'a [wgpu::BindGroup],
    quad: &crate::gpu::GpuQuad,
    ordinal: usize,
) {
    match &quad.kind {
        GpuQuadKind::Solid => pass.set_pipeline(&rasterizer.solid_pipeline),
        GpuQuadKind::Image | GpuQuadKind::Shadow { .. } => {
            pass.set_pipeline(&rasterizer.textured_pipeline);
            if let Some(image) = &quad.image {
                let key = Arc::as_ptr(image) as usize;
                if let Some(group) = resources.image_groups.get(&key) {
                    pass.set_bind_group(0, group, &[]);
                }
            }
        }
        GpuQuadKind::Text { .. } => {
            pass.set_pipeline(&rasterizer.textured_pipeline);
            if let Some(key) = resources.atlas_key {
                if let Some(group) = resources.image_groups.get(&key) {
                    pass.set_bind_group(0, group, &[]);
                }
            }
        }
        GpuQuadKind::Gradient { .. } => {
            pass.set_pipeline(&rasterizer.gradient_pipeline);
            if let Some(Some((_, group))) = resources.gradient_groups.get(ordinal) {
                pass.set_bind_group(0, group, &[]);
            }
        }
        GpuQuadKind::GroupComposite { group } => {
            pass.set_pipeline(&rasterizer.textured_pipeline);
            if let Some(group) = group_bind_groups.get(*group) {
                pass.set_bind_group(0, group, &[]);
            }
        }
        GpuQuadKind::GroupBegin { .. } | GpuQuadKind::GroupEnd { .. } => {}
    }
}

/// Returns the scissor to use, or `None` when the quad is fully clipped away.
fn effective_scissor(
    scissor: Option<super::PixelRect>,
    width: u32,
    height: u32,
) -> Option<super::PixelRect> {
    let rect = scissor.unwrap_or(super::PixelRect::new(0, 0, width, height));
    rect.clamp_to(width, height)
        .filter(|r| r.width > 0 && r.height > 0)
}

fn build_frame_vertices(frame: &GpuFrame, width: u32, height: u32) -> Vec<f32> {
    let mut out = Vec::new();
    for pass in &frame.passes {
        for draw in &pass.draws {
            out.extend_from_slice(&quad_vertices(&draw.quad, width, height));
        }
    }
    out
}

fn quad_vertices(quad: &crate::gpu::GpuQuad, width: u32, height: u32) -> Vec<f32> {
    let mut out = Vec::with_capacity(VERTS_PER_QUAD * VERTEX_FLOATS);
    let r = &quad.rect;
    let w = width as f32;
    let h = height as f32;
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
    let (u0, v0, u1, v1) = quad.uv.unwrap_or((0.0, 0.0, 1.0, 1.0));
    // (x, y, u, v, r, g, b, a) — two triangles, top-left → bottom-right.
    out.extend_from_slice(&[x0, y0, u0, v0, c[0], c[1], c[2], c[3]]);
    out.extend_from_slice(&[x1, y0, u1, v0, c[0], c[1], c[2], c[3]]);
    out.extend_from_slice(&[x0, y1, u0, v1, c[0], c[1], c[2], c[3]]);
    out.extend_from_slice(&[x1, y0, u1, v0, c[0], c[1], c[2], c[3]]);
    out.extend_from_slice(&[x1, y1, u1, v1, c[0], c[1], c[2], c[3]]);
    out.extend_from_slice(&[x0, y1, u0, v1, c[0], c[1], c[2], c[3]]);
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
