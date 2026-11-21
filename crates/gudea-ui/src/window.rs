//! Native window: winit for the OS window/events, wgpu to display the
//! engine's raster output as a texture.
//!
//! All web content — including the browser chrome — comes from GUDEA's own
//! engine (`gudea_browser::render_html_source`). The page and the chrome are
//! rasterized into two RGBA canvases, composited into one buffer (chrome on
//! top) and uploaded as a single GPU texture. wgpu is only infrastructure:
//! it puts first-party pixels on screen, it is not a browser engine.

use std::sync::Arc;

use winit::dpi::PhysicalSize;
use winit::event::{ElementState, Event, KeyEvent, WindowEvent};
use winit::event_loop::{ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::{Window, WindowBuilder};

use crate::chrome::{
    composite_chrome_above_page, omnibox_text, render_chrome, BrowserTabs, RenderedChrome,
};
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
/// an alias for F5; Ctrl+Tab and Ctrl+1/Ctrl+2 switch tabs; F3 toggles reader
/// mode for the active tab.
fn map_key(event: &KeyEvent, ctrl: bool) -> InputKey {
    let code = match event.physical_key {
        PhysicalKey::Code(code) => code,
        PhysicalKey::Unidentified(_) => return text_key(event.text.as_deref()),
    };
    map_code(code, event.text.as_deref(), ctrl)
}

/// Pure key mapping, kept separate from winit's `KeyEvent` (which downstream
/// code cannot construct) so the bindings are directly unit-testable.
fn map_code(code: KeyCode, text: Option<&str>, ctrl: bool) -> InputKey {
    if ctrl {
        match code {
            KeyCode::KeyR => return InputKey::Reload,
            KeyCode::Tab => return InputKey::NextTab,
            KeyCode::Digit1 | KeyCode::Numpad1 => return InputKey::TabNumber(1),
            KeyCode::Digit2 | KeyCode::Numpad2 => return InputKey::TabNumber(2),
            _ => {}
        }
    }
    match code {
        KeyCode::Backspace => InputKey::Backspace,
        KeyCode::Enter | KeyCode::NumpadEnter => InputKey::Enter,
        KeyCode::Escape => InputKey::Escape,
        KeyCode::F5 => InputKey::Reload,
        KeyCode::F3 => InputKey::ToggleReader,
        _ => text_key(text),
    }
}

fn text_key(text: Option<&str>) -> InputKey {
    text.and_then(|text| text.chars().next())
        .map(InputKey::Char)
        .unwrap_or(InputKey::Other)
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
                        let key = map_key(&event, app.modifiers.control_key());
                        match app.input.process(key) {
                            InputAction::None => app.sync_chrome(),
                            InputAction::Exit => target.exit(),
                            InputAction::Reload => {
                                if let Err(error) = app.reload_active(viewport_width) {
                                    eprintln!("{error}");
                                }
                            }
                            InputAction::ToggleReader => {
                                if let Err(error) = app.toggle_reader_active(viewport_width) {
                                    eprintln!("{error}");
                                }
                                app.sync_chrome();
                            }
                            InputAction::Navigate(location) => {
                                if let Err(error) = app.navigate_active(&location, viewport_width) {
                                    eprintln!("{error}");
                                }
                                app.sync_chrome();
                            }
                            InputAction::NextTab => {
                                app.tabs.activate_next();
                                if let Err(error) = app.activate_tab(viewport_width) {
                                    eprintln!("{error}");
                                }
                            }
                            InputAction::SelectTab(number) => {
                                app.tabs.activate_number(number);
                                if let Err(error) = app.activate_tab(viewport_width) {
                                    eprintln!("{error}");
                                }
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

/// A rendered page canvas cached for one tab.
#[derive(Clone)]
struct CachedPage {
    pixels: Vec<u8>,
    width: u32,
    height: u32,
}

/// The GPU-side state owned by the event loop.
struct App {
    window: Arc<Window>,
    viewport_width: u32,
    tabs: BrowserTabs,
    input: AddressInput,
    modifiers: ModifiersState,
    /// One cached render per tab; `None` until that tab is first displayed.
    pages: Vec<Option<CachedPage>>,
    /// Unmodified HTML source per tab, kept so F3 can re-render without a
    /// network/disk fetch and toggle back to the exact original page.
    originals: Vec<Option<String>>,
    /// The engine-rasterized chrome strip (tab labels + address bar).
    chrome: RenderedChrome,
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

        let tabs = BrowserTabs::new(source_label(&source), source);
        let tab_count = tabs.len();
        let pages = vec![None; tab_count];
        let mut app = App {
            window,
            viewport_width,
            tabs,
            input: AddressInput::new(),
            modifiers: ModifiersState::empty(),
            pages,
            originals: vec![None; tab_count],
            chrome: RenderedChrome {
                pixels: Vec::new(),
                width: viewport_width,
                height: 0,
            },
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
        app.store_source(0, source_html, viewport_width)?;
        app.upload_chrome_and_compose(viewport_width)?;
        Ok(app)
    }

    /// Reflect the current location (or the text being typed) in the title.
    /// The on-screen address bar is refreshed separately by `sync_chrome`.
    fn update_title(&self) {
        let label = source_label(self.tabs.active_source());
        let mut title = title_for(&label, &self.input);
        if self.tabs.reader_active() {
            title.push_str(" [Reader]");
        }
        self.window.set_title(&title);
    }

    /// Rebuild the chrome strip and the combined GPU texture. Called on every
    /// keystroke, navigation, reload and tab switch so the on-screen bar is
    /// always current.
    fn sync_chrome(&mut self) {
        let viewport_width = self.viewport_width;
        if let Err(error) = self.upload_chrome_and_compose(viewport_width) {
            eprintln!("{error}");
        }
        self.update_title();
    }

    /// Renders the effective HTML for a tab — the reader transform when that
    /// tab has reader mode on, otherwise the untouched original source — and
    /// caches the resulting RGBA canvas.
    fn render_source(
        &mut self,
        index: usize,
        original: &str,
        viewport_width: u32,
    ) -> Result<(), String> {
        let effective = if self.tabs.reader_active_at(index) {
            crate::reader::to_reader_html(original)
        } else {
            original.to_string()
        };
        let page = crate::scripts::render_page(&effective, viewport_width)?;
        let width = page.canvas.width() as u32;
        let height = page.canvas.height() as u32;
        let limit = self.device.limits().max_texture_dimension_2d;
        if width == 0 || height == 0 || width > limit || height > limit {
            return Err(format!(
                "gudea-window: page {width}x{height} is outside the GPU texture limit ({limit})"
            ));
        }
        self.pages[index] = Some(CachedPage {
            pixels: page.canvas.pixels().to_vec(),
            width,
            height,
        });
        Ok(())
    }

    /// Remembers the unmodified source for `index` and renders it under the
    /// tab's current reader state.
    fn store_source(
        &mut self,
        index: usize,
        html: &str,
        viewport_width: u32,
    ) -> Result<(), String> {
        self.originals[index] = Some(html.to_string());
        self.render_source(index, html, viewport_width)
    }

    /// Ensures the tab at `index` has a cached page and original source,
    /// loading it from disk/network when it is shown for the first time.
    fn ensure_page(&mut self, index: usize, viewport_width: u32) -> Result<(), String> {
        if self.pages[index].is_some() && self.originals[index].is_some() {
            return Ok(());
        }
        let html = load_source_for(&self.tabs.tab(index).source)?;
        self.store_source(index, &html, viewport_width)
    }

    /// Navigate the active tab to a typed location and remember its source.
    /// The tab's reader state is preserved; F3 toggles it independently.
    fn navigate_active(&mut self, location: &str, viewport_width: u32) -> Result<(), String> {
        let html = crate::navigation::load_location(location)?;
        let index = self.tabs.active_index();
        self.store_source(index, &html, viewport_width)?;
        self.tabs.set_active_url(location.to_string());
        self.tabs.set_active_source(source_for_location(location));
        self.input.clear();
        self.upload_chrome_and_compose(viewport_width)?;
        Ok(())
    }

    /// Re-fetch/re-read the current tab's source with the engine. Any reader
    /// transformation is re-applied, and the original source is refreshed.
    fn reload_active(&mut self, viewport_width: u32) -> Result<(), String> {
        let index = self.tabs.active_index();
        let html = load_source_for(self.tabs.active_source())?;
        self.store_source(index, &html, viewport_width)?;
        self.input.clear();
        self.upload_chrome_and_compose(viewport_width)?;
        self.update_title();
        Ok(())
    }

    /// F3: flip the active tab's reader state and re-render from the cached
    /// original source. On a render failure the state is reverted so the
    /// chrome never claims a mode the canvas is not showing.
    fn toggle_reader_active(&mut self, viewport_width: u32) -> Result<(), String> {
        let index = self.tabs.active_index();
        self.ensure_page(index, viewport_width)?;
        let previous = self.tabs.reader_active_at(index);
        self.tabs.set_reader_active_at(index, !previous);
        let original = self.originals[index]
            .clone()
            .ok_or_else(|| "gudea-window: no source cached for reader toggle".to_string())?;
        if let Err(error) = self.render_source(index, &original, viewport_width) {
            self.tabs.set_reader_active_at(index, previous);
            return Err(error);
        }
        Ok(())
    }

    /// Common work after Ctrl+Tab / Ctrl+1 / Ctrl+2.
    fn activate_tab(&mut self, viewport_width: u32) -> Result<(), String> {
        self.input.clear();
        let index = self.tabs.active_index();
        self.ensure_page(index, viewport_width)?;
        self.upload_chrome_and_compose(viewport_width)?;
        self.update_title();
        Ok(())
    }

    /// Rasterize the chrome from the current tab model and typed buffer, then
    /// composite it above the active page and upload the combined texture.
    fn upload_chrome_and_compose(&mut self, viewport_width: u32) -> Result<(), String> {
        let typed = self.input.buffer().to_string();
        let text = omnibox_text(&typed, &self.tabs);
        self.chrome = render_chrome(&text, &self.tabs, viewport_width)?;

        let index = self.tabs.active_index();
        let page = self.pages[index]
            .as_ref()
            .ok_or_else(|| "gudea-window: no page cached for active tab".to_string())?;
        let (pixels, page_width, page_height) = (&page.pixels, page.width, page.height);
        let combined = composite_chrome_above_page(&self.chrome, pixels, page_width, page_height);

        let width = self.chrome.width;
        let height = self.chrome.height + page_height;
        let limit = self.device.limits().max_texture_dimension_2d;
        if width == 0 || height == 0 || width > limit || height > limit {
            return Err(format!(
                "gudea-window: composed frame {width}x{height} is outside the GPU texture limit ({limit})"
            ));
        }
        let padded = pad_rows(&combined, width as usize, height as usize, ROW_ALIGNMENT);
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("gudea-frame-texture"),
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
            label: Some("gudea-frame-bind-group"),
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
                label: Some("gudea-frame-pass"),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f3_maps_to_the_reader_toggle_intent() {
        assert_eq!(map_code(KeyCode::F3, None, false), InputKey::ToggleReader);
        assert_eq!(map_code(KeyCode::F3, None, true), InputKey::ToggleReader);
    }

    #[test]
    fn existing_reload_and_tab_bindings_still_map_correctly() {
        assert_eq!(map_code(KeyCode::F5, None, false), InputKey::Reload);
        assert_eq!(map_code(KeyCode::KeyR, None, true), InputKey::Reload);
        assert_eq!(map_code(KeyCode::Tab, None, true), InputKey::NextTab);
        assert_eq!(
            map_code(KeyCode::Digit2, None, true),
            InputKey::TabNumber(2)
        );
    }

    #[test]
    fn printable_keys_still_produce_characters() {
        assert_eq!(
            map_code(KeyCode::KeyA, Some("a"), false),
            InputKey::Char('a')
        );
        assert_eq!(map_code(KeyCode::KeyA, None, false), InputKey::Other);
    }
}
