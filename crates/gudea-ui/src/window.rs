//! Native window: winit for the OS window/events, wgpu to display the
//! engine's raster output as a texture.
//!
//! All web content — including the browser chrome — comes from GUDEA's own
//! engine (`gudea_browser::render_html_source`). The page and the chrome are
//! rasterized into two RGBA canvases, composited into one buffer (chrome on
//! top) and uploaded as a single GPU texture. wgpu is only infrastructure:
//! it puts first-party pixels on screen, it is not a browser engine.

use std::sync::Arc;

use gudea_browser::Viewport;
use gudea_devtools::{
    data_from_source, overlay_html, DevToolsData, DevToolsKey, DevToolsState, SnapshotOptions,
    BUNDLED_BENCHMARK_JSON,
};
use gudea_platform::ipc::FrameCap;
use gudea_platform::supervisor::SupervisorOptions;
use gudea_security::SiteIsolationPolicy;

use winit::dpi::PhysicalSize;
use winit::event::{ElementState, Event, KeyEvent, MouseButton, WindowEvent};
use winit::event_loop::{ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::{Window, WindowBuilder};

use crate::chrome::{
    compose_frame, omnibox_text, render_chrome, render_overlay, BrowserTabs, RenderedChrome,
};
use crate::devtools_ui::{route_key, KeyRoute, OverlayFocus};
use crate::navigation::{
    download_url, source_for_location, source_label, strip_download_prefix, title_for,
    AddressInput, InputAction, InputKey,
};
use crate::options::{PageSource, UiOptions};
use crate::palette::{Command, CommandPalette, PaletteAction, PaletteKey};
use crate::panels::{
    download_rows, load_panel_data, panel_html, PanelData, PanelKey, PanelKind, PanelState,
    MAX_PANEL_ROWS,
};
use crate::pixels::{block_on, pad_rows, padded_row_bytes, ROW_ALIGNMENT};
use crate::process_navigator::ProcessBackedNavigator;
use crate::scripts::PrivacyStats;
use crate::settings::{self, Settings};
use crate::shell_downloads::ProductionShellDownloads;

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
    load_source_for_with_settings(source, &Settings::default())
}

/// Source loader that can generate the settings page from live settings.
/// The plain [`load_source_for`] uses defaults for callers without a profile.
pub fn load_source_for_with_settings(
    source: &PageSource,
    app_settings: &Settings,
) -> Result<String, String> {
    match source {
        PageSource::Welcome => Ok(crate::options::welcome_html().to_string()),
        PageSource::Settings => Ok(settings::settings_html(app_settings)),
        PageSource::File(path) => std::fs::read_to_string(path)
            .map_err(|error| format!("gudea-window: cannot read {}: {error}", path.display())),
        PageSource::Url(url) => crate::navigation::load_location(url),
    }
}

/// Reads the page source selected by [`UiOptions`].
pub fn load_source(options: &UiOptions) -> Result<String, String> {
    load_source_for(&options.source)
}

/// Viewport context handed to the engine's viewport-aware style API for a
/// given window size. DPR is 1.0: the initial window is sized in physical
/// pixels and no HiDPI scaling is applied yet (documented simplification).
pub fn viewport_for_resize(width: u32, height: u32) -> Viewport {
    Viewport {
        width: width.max(1) as f32,
        height: height.max(1) as f32,
        device_pixel_ratio: 1.0,
        ..Viewport::default()
    }
}

/// Initial viewport derived from [`UiOptions`]: the width is the CSS-pixel
/// layout width; the height is a nominal 4:3 used until the first resize.
pub fn initial_viewport(options: &UiOptions) -> Viewport {
    viewport_for_resize(
        options.viewport_width,
        (options.viewport_width * 3).max(1) / 4,
    )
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
            KeyCode::KeyK => return InputKey::OpenPalette,
            KeyCode::KeyH => return InputKey::OpenHistory,
            KeyCode::KeyB => return InputKey::OpenBookmarks,
            KeyCode::KeyJ => return InputKey::OpenDownloads,
            KeyCode::KeyP => return InputKey::ToggleProcessMode,
            KeyCode::Delete => return InputKey::ClearBrowsingData,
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
        KeyCode::Tab => InputKey::Tab,
        KeyCode::ArrowUp => InputKey::Up,
        KeyCode::ArrowDown => InputKey::Down,
        KeyCode::F5 => InputKey::Reload,
        KeyCode::F3 => InputKey::ToggleReader,
        KeyCode::F12 => InputKey::ToggleDevTools,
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
    let viewport = initial_viewport(&options);
    let profile = settings::profile_dir();
    let app_settings = settings::load_settings(&profile).unwrap_or_else(|error| {
        eprintln!("{error}");
        Settings::default()
    });
    let initial_html = load_source_for_with_settings(&source, &app_settings)?;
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
    let mut app = App::new(AppInit {
        window: Arc::clone(&window),
        source,
        source_html: initial_html,
        viewport,
        profile,
        app_settings,
        process_backed: options.process_backed,
        download_dir: options.download_dir.clone(),
    })?;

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
                        // Precedence is evaluated before any state is touched:
                        // DevTools > panels > command palette > address bar.
                        // The overlays are mutually exclusive.
                        let focus = app.overlay_focus();
                        match route_key(focus, key) {
                            KeyRoute::DevTools(key) => app.handle_devtools_key(key),
                            KeyRoute::Panels(key) => app.handle_panel_key(key),
                            KeyRoute::Palette(key) => app.handle_palette_key(key),
                            KeyRoute::Address(key) => {
                                let action = app.input.process(key);
                                if app.apply_address_action(action) {
                                    target.exit();
                                }
                            }
                            KeyRoute::OpenDevTools => app.toggle_devtools(),
                            KeyRoute::OpenPalette => app.open_palette(),
                            KeyRoute::OpenPanel(kind) => app.open_panel(kind),
                        }
                    }
                    WindowEvent::CursorMoved { position, .. } => {
                        app.cursor = Some((position.x, position.y));
                    }
                    WindowEvent::MouseInput {
                        state: ElementState::Pressed,
                        button: MouseButton::Left,
                        ..
                    } => app.handle_page_click(),
                    WindowEvent::RedrawRequested => app.draw(),
                    _ => {}
                },
                Event::AboutToWait => {
                    app.pump_downloads();
                    app.draw();
                }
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
    layout: Option<gudea_browser::LayoutResult>,
    anchors: Vec<gudea_browser::AnchorTarget>,
}

/// The GPU-side state owned by the event loop.
struct App {
    window: Arc<Window>,
    viewport_width: u32,
    /// Live style viewport; re-evaluated by the engine on resize.
    viewport: Viewport,
    tabs: BrowserTabs,
    input: AddressInput,
    modifiers: ModifiersState,
    address_focused: bool,
    /// Ctrl+K palette state and its engine-rasterized overlay.
    palette: CommandPalette,
    overlay: Option<RenderedChrome>,
    /// History/bookmarks/downloads panel state, one independent copy per tab:
    /// open/closed, active panel and highlighted row never leak between tabs.
    panels: Vec<PanelState>,
    /// Read-only snapshot of real profile data behind the panels, refreshed
    /// whenever a panel opens. Data is profile-wide; navigation state is per tab.
    panel_data: PanelData,
    /// F12 DevTools state, one independent copy per tab. Panel selection and
    /// node selection never leak between tabs.
    devtools: Vec<DevToolsState>,
    /// Per-tab cached DevTools data. Built once per source/viewport from the
    /// cached original HTML; opening the overlay never re-runs page scripts.
    devtools_data: Vec<Option<DevToolsData>>,
    /// Settings data and the profile directory it is persisted in.
    settings: Settings,
    profile: std::path::PathBuf,
    /// Privacy Shield toggle and the rule text loaded from the profile.
    privacy_enabled: bool,
    privacy_rules: String,
    privacy_stats: Option<PrivacyStats>,
    /// Status line shown on the settings page after clearing browsing data.
    clear_status: Option<String>,
    /// Opt-in process-backed navigation demonstration (off by default).
    /// Children are NOT sandboxed; the child's hash is data only.
    process_navigator: ProcessBackedNavigator,
    /// Shell downloads (`download:<url>` entries): an in-memory manager
    /// over the network transport, writing files into the download
    /// directory. Records are not persisted to the profile store.
    downloads: ProductionShellDownloads,
    /// Last process-backed dispatch/fallback status, for diagnostics.
    process_status: Option<String>,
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
    /// Last known physical cursor position (MouseInput carries none).
    cursor: Option<(f64, f64)>,
}

/// Owned inputs to [`App::new`]: the remaining five parameters are
/// grouped here so the constructor stays under clippy's arity limit.
struct AppInit {
    window: Arc<Window>,
    source: PageSource,
    source_html: String,
    viewport: Viewport,
    profile: std::path::PathBuf,
    app_settings: Settings,
    process_backed: bool,
    download_dir: Option<std::path::PathBuf>,
}

impl App {
    fn new(init: AppInit) -> Result<Self, String> {
        let AppInit {
            window,
            source,
            source_html,
            viewport,
            profile,
            app_settings,
            process_backed,
            download_dir,
        } = init;
        let viewport_width = viewport.width.max(1.0) as u32;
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

        // Privacy Shield rules come from the profile only. An absent file is
        // an empty (no-op) policy — no rules are invented on the user's behalf.
        let privacy_rules =
            std::fs::read_to_string(profile.join("blocklist.txt")).unwrap_or_default();
        let privacy_enabled = app_settings.privacy_mode.enabled();

        // The supervisor re-runs this same executable in child mode. No OS
        // sandbox is applied; the toggle only opts into the demonstrated IPC
        // placement/hash path, and the parent keeps rendering locally.
        let binary = std::env::current_exe()
            .map_err(|error| format!("gudea-window: cannot locate child binary: {error}"))?;
        let supervisor_options = SupervisorOptions {
            // Page sources are sent as the request payload; allow up to the
            // IPC hard maximum so ordinary documents are not rejected.
            frame_cap: FrameCap::MAX,
            ..SupervisorOptions::default()
        };
        let process_navigator =
            ProcessBackedNavigator::new(binary, SiteIsolationPolicy::default(), supervisor_options)
                .map_err(|error| format!("gudea-window: process supervisor unavailable: {error}"))?
                .with_enabled(process_backed);

        // Downloads default to <profile>/downloads (the same profile the
        // panels read), unless --download-dir chose another directory.
        let download_dir = download_dir.unwrap_or_else(|| profile.join("downloads"));
        let downloads = ProductionShellDownloads::production(download_dir)
            .map_err(|error| format!("gudea-window: cannot initialise downloads: {error}"))?;

        let tabs = BrowserTabs::new(source_label(&source), source);
        let tab_count = tabs.len();
        let pages = vec![None; tab_count];
        let mut app = App {
            window,
            viewport_width,
            viewport,
            tabs,
            input: AddressInput::new(),
            modifiers: ModifiersState::empty(),
            address_focused: false,
            palette: CommandPalette::new(),
            overlay: None,
            panels: vec![PanelState::new(); tab_count],
            panel_data: PanelData::default(),
            devtools: vec![DevToolsState::new(); tab_count],
            devtools_data: vec![None; tab_count],
            settings: app_settings,
            profile,
            privacy_enabled,
            privacy_rules,
            privacy_stats: None,
            clear_status: None,
            process_navigator,
            process_status: None,
            downloads,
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
            cursor: None,
        };
        app.store_source(0, &source_html)?;
        app.sync_chrome();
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
        if self.privacy_enabled {
            title.push_str(" [Privacy]");
        }
        if self.palette.is_open() {
            title.push_str(" [Commands]");
        }
        if self.panels[self.tabs.active_index()].is_open() {
            let label = self.panels[self.tabs.active_index()].active().label();
            title.push_str(&format!(" [{label}]"));
        }
        if self.devtools[self.tabs.active_index()].is_open() {
            title.push_str(" [DevTools]");
        }
        if self.process_navigator.enabled() {
            title.push_str(" [ProcessDemo]");
        }
        self.window.set_title(&title);
    }

    /// Rebuilds the overlay (when the palette is open), the chrome strip and
    /// the combined GPU texture. Called on every keystroke, navigation,
    /// reload, tab switch and resize so the on-screen layers stay current.
    fn sync_chrome(&mut self) {
        if let Err(error) = self.upload_chrome_and_compose() {
            eprintln!("{error}");
        }
        self.update_title();
    }

    /// Rerenders the active overlay HTML at the current width. DevTools, the
    /// panels and the palette share this single overlay slot because they are
    /// mutually exclusive; closing all restores the plain page composite.
    /// Only freshly generated, script-free HTML is rasterized here — the page
    /// source is never re-rendered, so page scripts never re-run.
    fn refresh_overlay(&mut self) -> Result<(), String> {
        let index = self.tabs.active_index();
        let devtools_html = if self.devtools[index].is_open() {
            self.ensure_devtools_data(index)?;
            let state = &self.devtools[index];
            let data = self.devtools_data[index].as_ref();
            data.map(|data| overlay_html(data, state))
        } else {
            None
        };
        self.overlay = if let Some(html) = devtools_html {
            Some(render_overlay(&html, self.viewport_width)?)
        } else if self.panels[index].is_open() {
            let html = panel_html(&self.panel_data, &self.panels[index]);
            Some(render_overlay(&html, self.viewport_width)?)
        } else if self.palette.is_open() {
            let html = crate::palette::palette_html(&self.palette);
            Some(render_overlay(&html, self.viewport_width)?)
        } else {
            None
        };
        Ok(())
    }

    /// Which keyboard consumer owns input right now. Precedence:
    /// DevTools > panels > command palette > address bar.
    fn overlay_focus(&self) -> OverlayFocus {
        let index = self.tabs.active_index();
        if self.devtools[index].is_open() {
            OverlayFocus::DevTools
        } else if self.panels[index].is_open() {
            OverlayFocus::Panels
        } else if self.palette.is_open() {
            OverlayFocus::Palette
        } else {
            OverlayFocus::Page
        }
    }

    /// Builds (once) the DevTools data for a tab from its cached original
    /// source. The script-free parse/layout pass is documented in
    /// `gudea_devtools::data_from_source`; no page script is evaluated here.
    fn ensure_devtools_data(&mut self, index: usize) -> Result<(), String> {
        if self.devtools_data[index].is_some() {
            return Ok(());
        }
        let original = self.originals[index]
            .clone()
            .ok_or_else(|| "gudea-window: no cached source for DevTools".to_string())?;
        let data = data_from_source(
            &original,
            self.viewport,
            Some(BUNDLED_BENCHMARK_JSON),
            &SnapshotOptions::default(),
        )?;
        self.devtools[index].set_node_count(data.node_count());
        self.devtools_data[index] = Some(data);
        Ok(())
    }

    /// F12: open or close the DevTools overlay for the active tab. Opening
    /// closes the command palette first, enforcing the documented precedence.
    fn toggle_devtools(&mut self) {
        let index = self.tabs.active_index();
        if self.devtools[index].is_open() {
            self.devtools[index].close();
            self.sync_chrome();
            return;
        }
        self.palette.close();
        if let Err(error) = self.ensure_devtools_data(index) {
            eprintln!("{error}");
            return;
        }
        let selected = self.devtools_data[index]
            .as_ref()
            .map_or(0, |data| data.default_selection());
        let count = self.devtools[index].node_count();
        self.devtools[index].open_with(count, selected);
        self.sync_chrome();
    }

    /// Ctrl+K from any focus: close DevTools if open, then open the palette.
    fn open_palette(&mut self) {
        let index = self.tabs.active_index();
        if self.devtools[index].is_open() {
            self.devtools[index].close();
        }
        self.palette.open();
        self.sync_chrome();
    }

    /// Ctrl+H/B/J: open a panel for the active tab, or close it when the same
    /// panel is requested again. Store access is read-only; the overlay is
    /// rasterized through the same compositing path as the palette/DevTools.
    fn open_panel(&mut self, kind: PanelKind) {
        let index = self.tabs.active_index();
        self.devtools[index].close();
        self.palette.close();
        if self.panels[index].toggle(kind) {
            match load_panel_data(&self.profile) {
                Ok(data) => {
                    self.panel_data = data;
                    let counts = self.panel_data.counts();
                    self.panels[index].clamp_selections(&counts);
                    // Shell downloads live in memory, not in the profile
                    // store the load above reads; overlay them so the
                    // downloads panel shows this session's real records.
                    self.refresh_shell_download_rows();
                }
                Err(error) => eprintln!("{error}"),
            }
        }
        self.sync_chrome();
    }

    /// Replace the downloads panel rows with this session's shell-download
    /// records (most recent first, like the profile load). A no-op while the
    /// shell has no records, so persisted `downloads.log` rows stay visible
    /// until a session download exists.
    fn refresh_shell_download_rows(&mut self) {
        let mut records = self.downloads.list();
        if records.is_empty() {
            return;
        }
        records.reverse();
        records.truncate(MAX_PANEL_ROWS);
        self.panel_data.downloads = download_rows(&records);
        let index = self.tabs.active_index();
        let counts = self.panel_data.counts();
        self.panels[index].clamp_selections(&counts);
    }

    /// Pump shell downloads on `AboutToWait`, before drawing. When a record
    /// completed or failed, refresh the (possibly open) downloads panel rows
    /// from the shell records and recomposite; errors are logged by the
    /// pump itself and never panic the event loop.
    fn pump_downloads(&mut self) {
        let report = self.downloads.pump();
        if report.changed() {
            self.refresh_shell_download_rows();
            self.sync_chrome();
        }
    }

    /// Enqueue one `download:<url>` entry. The transfer itself happens on
    /// the next `AboutToWait` pump, like every other active record.
    fn enqueue_download(&mut self, url: &str) -> Result<(), String> {
        let id = self
            .downloads
            .enqueue(url)
            .map_err(|error| format!("gudea-window: cannot enqueue download {url}: {error}"))?;
        eprintln!("gudea-window: download {id} queued for {url}");
        self.input.clear();
        self.address_focused = false;
        Ok(())
    }

    /// Routes a key while a panel owns input. Enter on a history/bookmark row
    /// navigates the active tab; Enter on a download row is deliberately inert.
    fn handle_panel_key(&mut self, key: InputKey) {
        let panel_key = match key {
            InputKey::Tab => PanelKey::Tab,
            InputKey::Up => PanelKey::Up,
            InputKey::Down => PanelKey::Down,
            InputKey::Enter => PanelKey::Enter,
            InputKey::Escape => PanelKey::Escape,
            _ => PanelKey::Other,
        };
        let index = self.tabs.active_index();
        if let crate::panels::PanelAction::Navigate(url) =
            self.panels[index].process(panel_key, &self.panel_data)
        {
            self.panels[index].close();
            if let Err(error) = self.go_to_location(&url) {
                eprintln!("{error}");
            }
        }
        self.sync_chrome();
    }

    /// Routes a key while DevTools owns input. Tab/Up/Down/Escape/F12 go to
    /// the pure state machine; every other key is deliberately swallowed.
    fn handle_devtools_key(&mut self, key: InputKey) {
        let devtools_key = match key {
            InputKey::ToggleDevTools => DevToolsKey::Toggle,
            InputKey::Escape => DevToolsKey::Escape,
            InputKey::Tab => DevToolsKey::Tab,
            InputKey::Up => DevToolsKey::Up,
            InputKey::Down => DevToolsKey::Down,
            _ => DevToolsKey::Other,
        };
        let index = self.tabs.active_index();
        let _ = self.devtools[index].process(devtools_key);
        self.sync_chrome();
    }

    /// Applies one address-bar/page action. Returns `true` when the window
    /// should exit (Escape), so the caller can stop the event loop.
    fn apply_address_action(&mut self, action: InputAction) -> bool {
        match action {
            InputAction::None => self.sync_chrome(),
            InputAction::Exit => return true,
            InputAction::Reload => {
                if let Err(error) = self.reload_active() {
                    eprintln!("{error}");
                }
                self.sync_chrome();
            }
            InputAction::ToggleReader => {
                if let Err(error) = self.toggle_reader_active() {
                    eprintln!("{error}");
                }
                self.sync_chrome();
            }
            InputAction::Navigate(location) => {
                if let Err(error) = self.go_to_location(&location) {
                    eprintln!("{error}");
                }
                self.sync_chrome();
            }
            InputAction::Download(url) => {
                if let Err(error) = self.enqueue_download(&url) {
                    eprintln!("{error}");
                }
                self.sync_chrome();
            }
            InputAction::NextTab => {
                self.tabs.activate_next();
                if let Err(error) = self.activate_tab() {
                    eprintln!("{error}");
                }
                self.sync_chrome();
            }
            InputAction::SelectTab(number) => {
                self.tabs.activate_number(number);
                if let Err(error) = self.activate_tab() {
                    eprintln!("{error}");
                }
                self.sync_chrome();
            }
            InputAction::OpenPalette => self.open_palette(),
            // Defensive fallbacks: route_key normally intercepts these before
            // the address buffer sees them, but keeping the mapping explicit
            // means a future routing change cannot silently drop a panel key.
            InputAction::OpenHistory => self.open_panel(PanelKind::History),
            InputAction::OpenBookmarks => self.open_panel(PanelKind::Bookmarks),
            InputAction::OpenDownloads => self.open_panel(PanelKind::Downloads),
            InputAction::ClearBrowsingData => {
                if let Err(error) = self.clear_and_save_settings() {
                    eprintln!("{error}");
                }
                self.sync_chrome();
            }
            InputAction::ToggleProcessMode => {
                let enabled = !self.process_navigator.enabled();
                self.process_navigator.set_enabled(enabled);
                self.process_status = Some(format!(
                    "process-backed demonstration {} (children are NOT sandboxed)",
                    if enabled { "enabled" } else { "disabled" }
                ));
                eprintln!("{}", self.process_status.as_deref().unwrap_or(""));
                self.sync_chrome();
            }
            // Arrow keys only move the palette selection; in page mode they
            // are deliberately ignored. Panel cycling is handled by DevTools.
            InputAction::Up
            | InputAction::Down
            | InputAction::NextPanel
            | InputAction::ToggleDevTools => {}
        }
        false
    }

    /// Renders the effective HTML for a tab — the reader transform when that
    /// tab has reader mode on, otherwise the untouched original source — and
    /// caches the resulting RGBA canvas. Both the no-privacy and Privacy
    /// Shield paths use the live viewport, so `@media` is re-evaluated here.
    fn render_source(&mut self, index: usize, original: &str) -> Result<(), String> {
        let effective = if self.tabs.reader_active_at(index) {
            crate::reader::to_reader_html(original)
        } else {
            original.to_string()
        };
        let viewport = self.viewport;
        let page = if self.privacy_enabled {
            let page_url = source_label(&self.tabs.tab(index).source);
            let (page, stats) = crate::scripts::render_page_with_privacy_in_viewport(
                &effective,
                viewport,
                &self.privacy_rules,
                &page_url,
            )?;
            if index == self.tabs.active_index() {
                self.privacy_stats = Some(stats);
            }
            page
        } else {
            if index == self.tabs.active_index() {
                self.privacy_stats = None;
            }
            crate::scripts::render_page_in_viewport(&effective, viewport)?
        };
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
            layout: page.layout,
            anchors: page.anchors,
        });
        Ok(())
    }

    /// Left-click on the page: follow the nearest enclosing anchor, if any.
    /// Chrome, overlays and panels ignore mouse input (keyboard only), and
    /// no JavaScript click event is dispatched.
    fn handle_page_click(&mut self) {
        if !matches!(self.overlay_focus(), OverlayFocus::Page) {
            return;
        }
        let Some(cursor) = self.cursor else {
            return;
        };
        let index = self.tabs.active_index();
        let href = {
            let Some(page) = self.pages[index].as_ref() else {
                return;
            };
            let Some(layout) = page.layout.as_ref() else {
                return;
            };
            let frame = (self.chrome.width, self.chrome.height + page.height);
            let Some((x, y)) = crate::hit::window_to_page(
                cursor,
                (self.config.width, self.config.height),
                frame,
                self.chrome.height,
            ) else {
                return;
            };
            let Some(raw) = crate::hit::anchor_at(layout, &page.anchors, x, y) else {
                return;
            };
            let base = source_label(&self.tabs.tab(index).source);
            crate::hit::resolve_href(&base, &raw)
        };
        let Some(href) = href else {
            return;
        };
        if let Err(error) = self.go_to_location(&href) {
            eprintln!("gudea-window: link navigation to {href} failed: {error}");
            return;
        }
        self.sync_chrome();
    }

    /// Remembers the unmodified source for `index` and renders it under the
    /// tab's current reader state.
    fn store_source(&mut self, index: usize, html: &str) -> Result<(), String> {
        self.originals[index] = Some(html.to_string());
        // A new document invalidates the cached DevTools data and all panel
        // state for this tab, so nothing carries over to the next page.
        self.devtools_data[index] = None;
        self.devtools[index].reset();
        // A new document invalidates any open panel: its rows point at the
        // previous page's profile snapshot and must not be reused.
        self.panels[index].close();
        self.render_source(index, html)
    }

    /// Ensures the tab at `index` has a cached page and original source,
    /// loading it from disk/network when it is shown for the first time.
    fn ensure_page(&mut self, index: usize) -> Result<(), String> {
        if self.pages[index].is_some() && self.originals[index].is_some() {
            return Ok(());
        }
        let html = load_source_for_with_settings(&self.tabs.tab(index).source, &self.settings)?;
        self.tabs
            .set_reader_active_at(index, self.settings.reader_mode_default);
        self.store_source(index, &html)
    }

    /// Navigate the active tab to a typed location and remember its source.
    /// The tab's reader state is preserved; F3 toggles it independently.
    fn navigate_active(&mut self, location: &str) -> Result<(), String> {
        let html = crate::navigation::load_location(location)?;
        // Demonstration only: when enabled, place the navigation in a child
        // across a site boundary and dispatch a typed render request. The
        // response hash is recorded as data; the local render below is still
        // the pixels shown on screen. A failure never blocks navigation.
        if self.process_navigator.enabled() {
            let outcome = self.process_navigator.navigate(location, &html);
            self.process_status = Some(outcome.status_line());
            eprintln!("{}", self.process_status.as_deref().unwrap_or(""));
        }
        let index = self.tabs.active_index();
        self.tabs
            .set_reader_active_at(index, self.settings.reader_mode_default);
        self.store_source(index, &html)?;
        self.tabs.set_active_url(location.to_string());
        self.tabs.set_active_source(source_for_location(location));
        self.input.clear();
        self.address_focused = false;
        Ok(())
    }

    /// Handles `download:<url>` locations, built-in `about:` pages, then
    /// normal URLs/paths. A `download:` location with no valid http(s) /
    /// file URL is an error, never a navigation or a file path.
    fn go_to_location(&mut self, location: &str) -> Result<(), String> {
        if strip_download_prefix(location).is_some() {
            match download_url(location) {
                Some(url) => self.enqueue_download(url),
                None => Err(format!(
                    "gudea-window: {location:?} is not a download: expected download:<http(s):// or file:// URL>"
                )),
            }
        } else if location.eq_ignore_ascii_case("about:welcome") {
            self.open_builtin(PageSource::Welcome, crate::options::welcome_html())
        } else if location.eq_ignore_ascii_case("about:settings") {
            self.open_settings()
        } else {
            self.navigate_active(location)
        }
    }

    /// Replaces the active tab's source with a built-in document.
    fn open_builtin(&mut self, source: PageSource, html: &str) -> Result<(), String> {
        let label = source_label(&source);
        let index = self.tabs.active_index();
        self.tabs
            .set_reader_active_at(index, self.settings.reader_mode_default);
        self.store_source(index, html)?;
        self.tabs.set_active_url(label);
        self.tabs.set_active_source(source);
        self.input.clear();
        self.address_focused = false;
        Ok(())
    }

    /// Opens the engine-rendered settings page from the current settings data.
    fn open_settings(&mut self) -> Result<(), String> {
        let html = settings::settings_html_with_status(
            &self.settings,
            self.clear_status.as_deref().unwrap_or(""),
        );
        self.open_builtin(PageSource::Settings, &html)
    }

    /// Re-fetch/re-read the current tab's source with the engine. Any reader
    /// transformation is re-applied, and the original source is refreshed.
    fn reload_active(&mut self) -> Result<(), String> {
        let index = self.tabs.active_index();
        let html = load_source_for_with_settings(self.tabs.active_source(), &self.settings)?;
        self.store_source(index, &html)?;
        self.input.clear();
        Ok(())
    }

    /// F3: flip the active tab's reader state and re-render from the cached
    /// original source. On a render failure the state is reverted so the
    /// chrome never claims a mode the canvas is not showing.
    fn toggle_reader_active(&mut self) -> Result<(), String> {
        let index = self.tabs.active_index();
        self.ensure_page(index)?;
        let previous = self.tabs.reader_active_at(index);
        self.tabs.set_reader_active_at(index, !previous);
        let original = self.originals[index]
            .clone()
            .ok_or_else(|| "gudea-window: no source cached for reader toggle".to_string())?;
        if let Err(error) = self.render_source(index, &original) {
            self.tabs.set_reader_active_at(index, previous);
            return Err(error);
        }
        Ok(())
    }

    /// Common work after Ctrl+Tab / Ctrl+1 / Ctrl+2 and tab commands.
    fn activate_tab(&mut self) -> Result<(), String> {
        self.input.clear();
        self.address_focused = false;
        let index = self.tabs.active_index();
        self.ensure_page(index)?;
        Ok(())
    }

    /// Rasterize the palette overlay and chrome from current state, composite
    /// them above the active page, and upload the combined texture.
    fn upload_chrome_and_compose(&mut self) -> Result<(), String> {
        self.refresh_overlay()?;
        let typed = self.input.buffer();
        let mut text = omnibox_text(typed, &self.tabs);
        if self.address_focused && typed.is_empty() {
            text.push('_');
        }
        self.chrome = render_chrome(&text, &self.tabs, self.viewport_width)?;

        let index = self.tabs.active_index();
        let page = self.pages[index]
            .as_ref()
            .ok_or_else(|| "gudea-window: no page cached for active tab".to_string())?;
        let (pixels, page_width, page_height) = (&page.pixels, page.width, page.height);
        let combined = compose_frame(
            &self.chrome,
            self.overlay.as_ref(),
            8,
            pixels,
            page_width,
            page_height,
        );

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

    /// Window resize: reconfigure the surface, then re-evaluate `@media`
    /// rules for every cached tab through the engine's viewport-aware style
    /// API (a fresh render per tab with the new viewport) and recomposite.
    fn resize(&mut self, width: u32, height: u32) {
        if self.config.width == width
            && self.config.height == height
            && self.viewport_width == width
        {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);

        let viewport = viewport_for_resize(width, height);
        self.viewport_width = viewport.width.max(1.0) as u32;
        self.viewport = viewport;

        let active = self.tabs.active_index();
        for index in 0..self.tabs.len() {
            let Some(original) = self.originals[index].clone() else {
                continue;
            };
            if let Err(error) = self.render_source(index, &original) {
                eprintln!("gudea-window: reflow of tab {} failed: {error}", index + 1);
                self.pages[index] = None;
            }
            // Cached media-query-dependent DevTools data must be rebuilt for
            // the new viewport. Closing avoids showing a stale overlay.
            self.devtools_data[index] = None;
            self.devtools[index].reset();
        }
        if self.pages[active].is_none() {
            if let Err(error) = self.ensure_page(active) {
                eprintln!("{error}");
            }
        }
        self.sync_chrome();
    }

    /// Routes keys while the palette is open. Printable text and Backspace
    /// edit the filter; Up/Down move the highlight; Enter executes; Escape
    /// (and a second Ctrl+K) closes. The address buffer is never touched.
    fn handle_palette_key(&mut self, key: InputKey) {
        let action = match key {
            InputKey::Char(c) => self.palette.process(PaletteKey::Char(c)),
            InputKey::Backspace => self.palette.process(PaletteKey::Backspace),
            InputKey::Up => self.palette.process(PaletteKey::Up),
            InputKey::Down => self.palette.process(PaletteKey::Down),
            InputKey::Enter => self.palette.process(PaletteKey::Enter),
            InputKey::Escape => self.palette.process(PaletteKey::Escape),
            InputKey::OpenPalette => {
                self.palette.toggle();
                PaletteAction::Close
            }
            _ => PaletteAction::None,
        };
        if let PaletteAction::Execute(command) = action {
            if let Err(error) = self.execute_command(command) {
                eprintln!("{error}");
            }
        }
        self.sync_chrome();
    }

    /// Executes one palette command against the live tab model and settings.
    fn execute_command(&mut self, command: Command) -> Result<(), String> {
        self.address_focused = false;
        match command {
            Command::NewTab => {
                let index = self.tabs.add_tab("about:welcome", PageSource::Welcome);
                self.pages.push(None);
                self.originals.push(None);
                self.devtools.push(DevToolsState::new());
                self.devtools_data.push(None);
                self.panels.push(PanelState::new());
                self.tabs
                    .set_reader_active_at(index, self.settings.reader_mode_default);
                self.activate_tab()?;
            }
            Command::CloseTab => {
                if let Some(removed) = self.tabs.close_active() {
                    self.pages.remove(removed);
                    self.originals.remove(removed);
                    self.devtools.remove(removed);
                    self.devtools_data.remove(removed);
                    self.panels.remove(removed);
                    self.activate_tab()?;
                }
            }
            Command::Reload => self.reload_active()?,
            Command::ToggleReader => self.toggle_reader_active()?,
            Command::OpenSettings => self.open_settings()?,
            Command::FocusAddressBar => {
                self.input.clear();
                self.address_focused = true;
            }
            Command::NavigateHome => {
                let home = self.settings.home_page_url.clone();
                self.go_to_location(&home)?;
            }
            Command::TogglePrivacy => {
                self.privacy_enabled = !self.privacy_enabled;
                let index = self.tabs.active_index();
                let original = self.originals[index].clone().ok_or_else(|| {
                    "gudea-window: no source cached for privacy toggle".to_string()
                })?;
                self.render_source(index, &original)?;
            }
        }
        Ok(())
    }

    /// Wires the settings-page "clear browsing data" action to gudea-storage
    /// and refreshes the page so the report is visible. Settings themselves
    /// are saved to the profile JSON here as well.
    fn clear_and_save_settings(&mut self) -> Result<(), String> {
        let report = settings::clear_browsing_data(&self.profile)?;
        self.clear_status = Some(report.summary());
        settings::save_settings(&self.profile, &self.settings)?;
        self.open_settings()
    }

    fn draw(&mut self) {
        // The event loop polls for redraws; cap presentation to ~60 Hz so an
        // idle window does not burn a full core.
        let now = std::time::Instant::now();
        if self
            .last_draw
            .is_some_and(|last| now.duration_since(last) < std::time::Duration::from_millis(16))
        {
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

    #[test]
    fn ctrl_k_opens_the_palette_only_with_control() {
        assert_eq!(
            map_code(KeyCode::KeyK, Some("k"), true),
            InputKey::OpenPalette
        );
        assert_eq!(
            map_code(KeyCode::KeyK, Some("k"), false),
            InputKey::Char('k')
        );
    }

    #[test]
    fn ctrl_h_ctrl_b_ctrl_j_map_to_panel_intents() {
        assert_eq!(
            map_code(KeyCode::KeyH, Some("h"), true),
            InputKey::OpenHistory
        );
        assert_eq!(
            map_code(KeyCode::KeyB, Some("b"), true),
            InputKey::OpenBookmarks
        );
        assert_eq!(
            map_code(KeyCode::KeyJ, Some("j"), true),
            InputKey::OpenDownloads
        );
    }

    #[test]
    fn panel_shortcuts_without_control_are_plain_characters() {
        assert_eq!(
            map_code(KeyCode::KeyH, Some("h"), false),
            InputKey::Char('h')
        );
        assert_eq!(
            map_code(KeyCode::KeyJ, Some("j"), false),
            InputKey::Char('j')
        );
    }

    #[test]
    fn arrow_keys_map_to_palette_movement() {
        assert_eq!(map_code(KeyCode::ArrowUp, None, false), InputKey::Up);
        assert_eq!(map_code(KeyCode::ArrowDown, None, false), InputKey::Down);
        assert_eq!(map_code(KeyCode::ArrowLeft, None, false), InputKey::Other);
    }

    #[test]
    fn f12_maps_to_the_devtools_toggle_intent() {
        assert_eq!(
            map_code(KeyCode::F12, None, false),
            InputKey::ToggleDevTools
        );
        assert_eq!(map_code(KeyCode::F12, None, true), InputKey::ToggleDevTools);
    }

    #[test]
    fn plain_tab_maps_to_next_panel_but_ctrl_tab_still_switches_tabs() {
        assert_eq!(map_code(KeyCode::Tab, None, false), InputKey::Tab);
        assert_eq!(map_code(KeyCode::Tab, None, true), InputKey::NextTab);
    }

    #[test]
    fn ctrl_delete_maps_to_clear_browsing_data() {
        assert_eq!(
            map_code(KeyCode::Delete, None, true),
            InputKey::ClearBrowsingData
        );
        assert_eq!(map_code(KeyCode::Delete, None, false), InputKey::Other);
    }

    #[test]
    fn ctrl_p_maps_to_the_process_mode_toggle() {
        assert_eq!(
            map_code(KeyCode::KeyP, None, true),
            InputKey::ToggleProcessMode
        );
        assert_eq!(
            map_code(KeyCode::KeyP, Some("p"), false),
            InputKey::Char('p')
        );
    }

    #[test]
    fn resize_viewport_clamps_and_uses_dpr_one() {
        let vp = viewport_for_resize(1024, 768);
        assert_eq!(vp.width, 1024.0);
        assert_eq!(vp.height, 768.0);
        assert_eq!(vp.device_pixel_ratio, 1.0);
        let zero = viewport_for_resize(0, 0);
        assert_eq!(zero.width, 1.0);
        assert_eq!(zero.height, 1.0);
    }

    #[test]
    fn initial_viewport_uses_a_nominal_three_to_four_height() {
        let options = UiOptions {
            viewport_width: 800,
            ..UiOptions::default()
        };
        let vp = initial_viewport(&options);
        assert_eq!(vp.width, 800.0);
        assert_eq!(vp.height, 600.0);
    }

    #[test]
    fn settings_source_uses_live_settings_data() {
        let settings = Settings {
            home_page_url: "https://home.test/".to_string(),
            ..Settings::default()
        };
        let html = load_source_for_with_settings(&PageSource::Settings, &settings).unwrap();
        assert!(html.contains("GUDEA Settings"));
        assert!(html.contains("https://home.test/"));
        let fallback = load_source_for(&PageSource::Settings).unwrap();
        assert!(fallback.contains("about:welcome"));
    }
}
