//! Native window: winit for the OS window/events, wgpu to display the
//! engine's raster output as a texture.
//!
//! All web content still comes from GUDEA's own engine
//! (`gudea_browser::render_html_source`). wgpu is used only to put the
//! resulting RGBA pixels on screen — it is infrastructure, not a browser
//! engine.

use std::sync::Arc;

use winit::dpi::PhysicalSize;
use winit::event::{ElementState, Event, KeyEvent, WindowEvent};
use winit::event_loop::{ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::{Window, WindowBuilder};

use crate::navigation::{
    source_for_location, source_label, title_for, AddressInput, InputAction, InputKey,
};
use crate::options::{PageSource, UiOptions};
use crate::pixels::{block_on, pad_rows, padded_row_bytes, ROW_ALIGNMENT};

/// Fullscreen-triangle vertex shader and nearest-filtered texture sample.
const SHADER: &str = "
struct Out {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
};

@vertex
fn vs(@builtin(vertex_index) index: u32) -> Out {
    var positions = array<vec2f, 3>(
        vec2f(-1.0, -1.0),
        vec2f( 3.0, -1.0),
        vec2f(-1.0,  3.0),
    );
    let p = positions[index];
    var out: Out;
    out.position = vec4f(p, 0.0, 1.0);
    out.uv = vec2f((p.x + 1.0) * 0.5, 1.0 - (p.y + 1.0) * 0.5);
    return out;
}

@group(0) @binding(0) var page_texture: texture_2d<f32>;
@group(0) @binding(1) var page_sampler: sampler;

@fragment
fn fs(in: Out) -> @location(0) vec4f {
    return textureSample(page_texture, page_sampler, in.uv);
}
";

/// Reads the HTML for a [`PageSource`]: welcome document, local file, or a
/// fetched URL decoded lossily as UTF-8.
pub fn load_source_for(source: &PageSource) -> Result<String, String> {
    match source {
        PageSource::Welcome => Ok(crate::options::welcome_html().to_string()),
        PageSource::File(path) => std::fs::read_to_string(path)
            .map_err(|error| format!("gudea-window: cannot read {}: {error}", path.display())),
        PageSource::Url(url) => crate::navigation::load_location(url),
    }
}

/// Reads the page source selected by [`UiOptions`].
pub fn load_source(options: &UiOptions) -> Result<String, String> {
    load_source_for(&options.source)
}

/// Map a winit key event to a toolkit-independent intent. Ctrl+R is kept as
/// an alias for F5 so the previous reload behaviour still works.
fn map_key(event: &KeyEvent, ctrl: bool) -> InputKey {
    match event.physical_key {
        PhysicalKey::Code(KeyCode::Backspace) => InputKey::Backspace,
        PhysicalKey::Code(KeyCode::Enter) | PhysicalKey::Code(KeyCode::NumpadEnter) => {
            InputKey::Enter
        }
        PhysicalKey::Code(KeyCode::Escape) => InputKey::Escape,
        PhysicalKey::Code(KeyCode::F5) => InputKey::Reload,
        PhysicalKey::Code(KeyCode::KeyR) if ctrl => InputKey::Reload,
        _ => event
            .text
            .as_deref()
            .and_then(|text| text.chars().next())
            .map(InputKey::Char)
            .unwrap_or(InputKey::Other),
    }
}

/// Opens the window and runs the event loop until the user closes it.
pub fn run(options: UiOptions) -> Result<(), String> {
    let source = options.source.clone();
    let viewport_width = options.viewport_width;
    let initial_html = load_source_for(&source)?;
    let event_loop = EventLoop::new()
        .map_err(|error| format!("gudea-window: cannot create event loop: {error}"))?;
    let window = Arc::new(
        WindowBuilder::new()
            .with_title(title_for(&source_label(&source), &AddressInput::new()))
            .with_inner_size(PhysicalSize::new(
                options.window_width,
                options.window_height,
            ))
            .build(&event_loop)
            .map_err(|error| format!("gudea-window: cannot create window: {error}"))?,
    );

    let window_id = window.id();
    let mut app = App::new(Arc::clone(&window), source, &initial_html, viewport_width)?;

    event_loop
        .run(move |event, target| {
            target.set_control_flow(ControlFlow::Poll);
            match event {
                Event::WindowEvent {
                    window_id: id,
                    event,
                } if id == window_id => match event {
                    WindowEvent::CloseRequested => target.exit(),
                    WindowEvent::Resized(size) => {
                        if size.width > 0 && size.height > 0 {
                            app.resize(size.width, size.height);
                        }
                    }
                    WindowEvent::ModifiersChanged(mods) => app.modifiers = mods.state(),
                    WindowEvent::KeyboardInput { event, .. }
                        if event.state == ElementState::Pressed =>
                    {
                        match app
                            .input
                            .process(map_key(&event, app.modifiers.control_key()))
                        {
                            InputAction::None => app.update_title(),
                            InputAction::Exit => target.exit(),
                            InputAction::Reload => {
                                if let Err(error) = app.reload(viewport_width) {
                                    eprintln!("{error}");
                                }
                            }
                            InputAction::Navigate(location) => {
                                if let Err(error) = app.navigate(&location, viewport_width) {
                                    eprintln!("{error}");
                                }
                                app.update_title();
                            }
                        }
                    }
                    WindowEvent::RedrawRequested => app.draw(),
                    _ => {}
                },
                Event::AboutToWait => app.draw(),
                _ => {}
            }
        })
        .map_err(|error| format!("gudea-window: event loop error: {error}"))
}

/// The GPU-side state owned by the event loop.
struct App {
    window: Arc<Window>,
    source: PageSource,
    input: AddressInput,
    modifiers: ModifiersState,
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    texture: Option<wgpu::Texture>,
    view: Option<wgpu::TextureView>,
    bind_group: Option<wgpu::BindGroup>,
    last_draw: Option<std::time::Instant>,
}

impl App {
    fn new(
        window: Arc<Window>,
        source: PageSource,
        source_html: &str,
        viewport_width: u32,
    ) -> Result<Self, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::PRIMARY,
            ..Default::default()
        });
        let size = window.inner_size();
        // The surface shares an Arc of the window handle: it keeps a `'static`
        // source for the event loop while we retain a handle for the title.
        // No unsafe code is involved.
        let surface = instance
            .create_surface(Arc::clone(&window))
            .map_err(|error| format!("gudea-window: cannot create GPU surface: {error}"))?;
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }))
        .ok_or_else(|| "gudea-window: no compatible GPU adapter found".to_string())?;
        let (device, queue) = block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("gudea-device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
            },
            None,
        ))
        .map_err(|error| format!("gudea-window: GPU device request failed: {error}"))?;

        let capabilities = surface.get_capabilities(&adapter);
        let format = *capabilities
            .formats
            .first()
            .ok_or_else(|| "gudea-window: GPU surface offers no formats".to_string())?;
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: capabilities.present_modes[0],
            alpha_mode: capabilities.alpha_modes[0],
            view_formats: Vec::new(),
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gudea-page-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gudea-page-bindings"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("gudea-page-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: "vs",
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: "fs",
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("gudea-page-sampler"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        let mut app = App {
            window,
            source,
            input: AddressInput::new(),
            modifiers: ModifiersState::empty(),
            device,
            queue,
            surface,
            config,
            pipeline,
            bind_group_layout,
            sampler,
            texture: None,
            view: None,
            bind_group: None,
            last_draw: None,
        };
        app.upload_page(source_html, viewport_width)?;
        Ok(app)
    }

    /// Reflect the current location (or the text being typed) in the title.
    /// There is no address-bar widget in this milestone.
    fn update_title(&self) {
        let label = source_label(&self.source);
        self.window.set_title(&title_for(&label, &self.input));
    }

    /// Navigate to a typed location: fetch/read the bytes, decode, render and
    /// remember the new source so F5 can reload it.
    fn navigate(&mut self, location: &str, viewport_width: u32) -> Result<(), String> {
        let html = crate::navigation::load_location(location)?;
        self.upload_page(&html, viewport_width)?;
        self.source = source_for_location(location);
        self.input.clear();
        Ok(())
    }

    /// Re-fetch/re-read the current source with the engine and upload it.
    fn reload(&mut self, viewport_width: u32) -> Result<(), String> {
        let html = load_source_for(&self.source)?;
        self.upload_page(&html, viewport_width)?;
        self.input.clear();
        Ok(())
    }

    /// Runs the page's inline scripts (through the shared `gudea_browser`
    /// runner) before CSS collection/layout/raster, then uploads the painted
    /// canvas. Called on initial load, navigation and reload alike; script
    /// errors are printed to stderr and never abort the upload.
    fn upload_page(&mut self, source: &str, viewport_width: u32) -> Result<(), String> {
        let page = crate::scripts::render_page(source, viewport_width)?;
        let width = page.canvas.width() as u32;
        let height = page.canvas.height() as u32;
        let limit = self.device.limits().max_texture_dimension_2d;
        if width == 0 || height == 0 || width > limit || height > limit {
            return Err(format!(
                "gudea-window: page {width}x{height} is outside the GPU texture limit ({limit})"
            ));
        }

        let padded = pad_rows(
            page.canvas.pixels(),
            width as usize,
            height as usize,
            ROW_ALIGNMENT,
        );
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("gudea-page-texture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            wgpu::ImageCopyTexture {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &padded,
            wgpu::ImageDataLayout {
                offset: 0,
                bytes_per_row: Some(padded_row_bytes(width as usize, ROW_ALIGNMENT) as u32),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let view = texture.create_view(&Default::default());
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gudea-page-bind-group"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        self.texture = Some(texture);
        self.view = Some(view);
        self.bind_group = Some(bind_group);
        Ok(())
    }

    fn resize(&mut self, width: u32, height: u32) {
        if self.config.width == width && self.config.height == height {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
    }

    fn draw(&mut self) {
        // The event loop polls for redraws; cap presentation to ~60 Hz so an
        // idle window does not burn a full core.
        let now = std::time::Instant::now();
        if self.last_draw.map_or(false, |last| {
            now.duration_since(last) < std::time::Duration::from_millis(16)
        }) {
            return;
        }
        self.last_draw = Some(now);
        let Some(bind_group) = self.bind_group.as_ref() else {
            return;
        };
        let frame = match self.surface.get_current_texture() {
            Ok(frame) => frame,
            Err(wgpu::SurfaceError::Lost)
            | Err(wgpu::SurfaceError::Timeout)
            | Err(wgpu::SurfaceError::OutOfMemory) => return,
            Err(error) => {
                eprintln!("gudea-window: surface error: {error}");
                return;
            }
        };
        let target = frame.texture.create_view(&Default::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("gudea-page-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit(std::iter::once(encoder.finish()));
        frame.present();
    }
}
