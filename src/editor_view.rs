//! Native editor renderer for L2J collision context and editable cells.

use std::{
    borrow::Cow,
    cmp::Reverse,
    collections::{BinaryHeap, HashMap, HashSet},
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
    time::Instant,
};

use crate::{
    editor::{self, EditorMemory, EditorOptions, EditorTheme, MapType},
    error::{AppError, Result},
    geometry::{Box3, Triangle, Vec3},
    l2j::{self, Direction, Document, EditableBlockType, Layer, LayerAddress, NULL_HEIGHT},
    unreal::{PackageLoader, SourceMap, VisualBatch, VisualBlend, VisualMaterialState},
};
use bytemuck::{Pod, Zeroable};
use dpi::PhysicalSize;
use wgpu::util::DeviceExt;

mod frames;
mod loading;
mod overlays;
mod session;
use session::{EditorSession, Number};

mod gpui_viewport;

pub fn run_editor(options: EditorOptions) -> Result<()> {
    gpui_viewport::run(options)
}

/// A confirmation the editor is waiting on: the selected client flavour has
/// no package for the region, but the other one does.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PendingFlavour {
    /// Package the user's current selection asked for, and which is absent.
    missing: String,
    /// Package that does exist, and the flavour it belongs to.
    available: String,
    available_type: MapType,
}

impl PendingFlavour {
    fn question(&self) -> String {
        format!(
            "O mapa {} não existe, mas o {} existe. Quer usar ele?",
            self.missing, self.available
        )
    }
}

/// What the client actually ships for a region, before asking anything.
#[derive(Debug, PartialEq, Eq)]
enum PackageAvailability {
    /// The selected map type's package is there.
    Selected(String),
    /// Only the other flavour is there.
    OnlyOther(MapType, String),
    Neither,
}

/// A classic client names a region `25_25_Classic` and a normal one `25_25`,
/// and plenty of clients ship only one of the two for a given region.
fn map_package_availability(
    loader: &PackageLoader,
    region: &str,
    map_type: MapType,
) -> PackageAvailability {
    let selected = map_type.package_name(region);
    if loader.has_package(&selected) {
        return PackageAvailability::Selected(selected);
    }
    let other_type = map_type.other();
    let other = other_type.package_name(region);
    if loader.has_package(&other) {
        return PackageAvailability::OnlyOther(other_type, other);
    }
    PackageAvailability::Neither
}

/// Turns availability into either a package to load right away or a
/// confirmation to put in front of the user.
fn map_package_or_prompt(
    loader: &PackageLoader,
    region: &str,
    map_type: MapType,
) -> std::result::Result<String, Option<PendingFlavour>> {
    match map_package_availability(loader, region, map_type) {
        PackageAvailability::Selected(package) => Ok(package),
        PackageAvailability::Neither => Err(None),
        PackageAvailability::OnlyOther(available_type, available) => Err(Some(PendingFlavour {
            missing: map_type.package_name(region),
            available,
            available_type,
        })),
    }
}

/// Placeholder map shown while no project is loaded.
fn welcome_source_map(options: &EditorOptions) -> SourceMap {
    let name = options
        .input
        .as_ref()
        .and_then(|path| path.file_stem())
        .and_then(|name| name.to_str())
        .unwrap_or("Selecione o cliente e a geodata")
        .to_owned();
    SourceMap {
        name,
        // Only used while the welcome screen is visible. A real map is
        // required before the document can be shown or edited.
        bounds: Box3::new(
            Vec3::new(0.0, -32_768.0, 0.0),
            Vec3::new(32_768.0, 32_768.0, 32_768.0),
        ),
        triangles: Vec::new(),
        geometry: Default::default(),
    }
}

const WINDOW_TITLE: &str = concat!("Geodata Editor By Mk — v", env!("CARGO_PKG_VERSION"));
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24Plus;
const DEFAULT_SAMPLES: u32 = 4;
const MOUSE_LOOK_SENSITIVITY: f32 = 0.002;
const MOUSE_ELEVATION_SENSITIVITY: f32 = 0.0012;
// Keyboard navigation is intentionally precise; hold Shift to return to the
// original full traversal speed for moving across an entire map.
const NORMAL_MOVE_SPEED: f32 = 0.08;

struct SampleSupport {
    x2: bool,
    x4: bool,
}

impl SampleSupport {
    fn for_adapter(adapter: &wgpu::Adapter, format: wgpu::TextureFormat) -> Self {
        Self::from_flags(
            adapter.features(),
            adapter.get_texture_format_features(format).flags,
            adapter.get_texture_format_features(DEPTH_FORMAT).flags,
        )
    }

    fn from_flags(
        features: wgpu::Features,
        color: wgpu::TextureFormatFeatureFlags,
        depth: wgpu::TextureFormatFeatureFlags,
    ) -> Self {
        let can_resolve = |count| {
            color.contains(wgpu::TextureFormatFeatureFlags::MULTISAMPLE_RESOLVE)
                && color.sample_count_supported(count)
                && depth.sample_count_supported(count)
        };
        Self {
            // WebGPU only exposes 1x and 4x without the native format feature.
            x2: features.contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES)
                && can_resolve(2),
            x4: can_resolve(4),
        }
    }

    fn required_features(&self) -> wgpu::Features {
        if self.x2 {
            wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES
        } else {
            wgpu::Features::empty()
        }
    }

    fn supports(&self, count: u32) -> bool {
        match count {
            1 => true,
            2 => self.x2,
            4 => self.x4,
            _ => false,
        }
    }

    fn default_samples(&self) -> u32 {
        if self.x4 { DEFAULT_SAMPLES } else { 1 }
    }
}

struct Preview {
    surface: wgpu::Surface<'static>,
    adapter_info: wgpu::AdapterInfo,
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
    config: wgpu::SurfaceConfiguration,
    size: PhysicalSize<u32>,
    samples: u32,
    sample_support: SampleSupport,
    targets: RenderTargets,
    pipeline_resources: PreviewPipelineResources,
    pipelines: PreviewPipelines,
    nswe_icon_bind_group: wgpu::BindGroup,
    textured_pipelines: Arc<TexturedPipelineResources>,
    material_texture_layout: Arc<wgpu::BindGroupLayout>,
    camera_buffer: wgpu::Buffer,
    camera_bind_group: wgpu::BindGroup,
    camera: Camera,
    input: CameraInput,
    last_frame: Instant,
    source_map: SourceMap,
    collision_meshes: CollisionMeshes,
    ui: PreviewUi,
}

impl Preview {
    async fn new(
        instance: wgpu::Instance,
        surface: wgpu::Surface<'static>,
        size: PhysicalSize<u32>,
        source_map: SourceMap,
    ) -> Result<Self> {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
            })
            .await
            .ok_or_else(|| {
                AppError::Missing(
                    "Nenhuma GPU compatível com a API gráfica selecionada para o mapa.".into(),
                )
            })?;
        let capabilities = surface.get_capabilities(&adapter);
        let format = capabilities
            .formats
            .iter()
            .copied()
            .find(wgpu::TextureFormat::is_srgb)
            .or_else(|| capabilities.formats.first().copied())
            .ok_or_else(|| AppError::Missing("graphics adapter has no surface format".into()))?;
        let sample_support = SampleSupport::for_adapter(&adapter, format);
        let samples = sample_support.default_samples();
        let (device, queue) = adapter
            .request_device(
                &wgpu::DeviceDescriptor {
                    label: Some("geodata-editor-device"),
                    required_features: sample_support.required_features(),
                    required_limits: wgpu::Limits::default(),
                },
                None,
            )
            .await
            .map_err(|error| AppError::InvalidData(format!("can't create GPU device: {error}")))?;
        let present_mode = capabilities
            .present_modes
            .iter()
            .copied()
            .find(|mode| *mode == wgpu::PresentMode::Fifo)
            .or_else(|| capabilities.present_modes.first().copied())
            .ok_or_else(|| AppError::Missing("graphics adapter has no presentation mode".into()))?;
        let alpha_mode = capabilities
            .alpha_modes
            .first()
            .copied()
            .ok_or_else(|| AppError::Missing("graphics adapter has no alpha mode".into()))?;
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode,
            alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);
        let origin = map_origin(source_map.bounds);
        let camera = Camera::for_bounds(source_map.bounds);
        let camera_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("editor-camera"),
            contents: bytemuck::bytes_of(&CameraUniform::new(
                camera.matrix(config.width, config.height),
                camera.position,
            )),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let camera_layout = create_camera_layout(&device);
        let camera_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("editor-camera-bind-group"),
            layout: &camera_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: camera_buffer.as_entire_binding(),
            }],
        });
        let (atlas_layout, nswe_icon_bind_group) = create_nswe_icon_resources(&device, &queue);
        let pipeline_resources =
            PreviewPipelineResources::new(&device, &camera_layout, &atlas_layout);
        let pipelines = pipeline_resources.compile(&device, format, samples);
        let material_texture_layout = create_material_texture_layout(&device);
        let textured_pipelines = Arc::new(TexturedPipelineResources::new(
            &device,
            &camera_layout,
            &material_texture_layout,
            format,
            samples,
        ));
        let targets = RenderTargets::new(&device, &config, samples);
        let collision_meshes = CollisionMeshes::new(&device, &source_map, origin);

        Ok(Self {
            surface,
            adapter_info: adapter.get_info(),
            device: Arc::new(device),
            queue: Arc::new(queue),
            config,
            size,
            samples,
            sample_support,
            targets,
            pipeline_resources,
            pipelines,
            nswe_icon_bind_group,
            textured_pipelines,
            material_texture_layout: Arc::new(material_texture_layout),
            camera_buffer,
            camera_bind_group,
            camera,
            input: CameraInput::default(),
            last_frame: Instant::now(),
            source_map,
            collision_meshes,
            ui: PreviewUi::default(),
        })
    }

    fn supports_samples(&self, count: u32) -> bool {
        self.sample_support.supports(count)
    }

    fn resize(&mut self, size: PhysicalSize<u32>) {
        if size.width == 0 || size.height == 0 {
            return;
        }
        if size != self.size {
            self.size = size;
            self.config.width = size.width;
            self.config.height = size.height;
            self.targets = RenderTargets::new(&self.device, &self.config, self.samples);
        }
        // A lost surface also needs reconfiguration at the same size.
        self.surface.configure(&self.device, &self.config);
    }

    fn draw_collision_meshes<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>, lines: bool) {
        let pipeline = if lines {
            &self.pipelines.line
        } else if self.ui.culling {
            &self.pipelines.triangle
        } else {
            &self.pipelines.triangle_no_cull
        };
        for mesh in [
            &self.collision_meshes.terrain,
            &self.collision_meshes.static_meshes,
            &self.collision_meshes.bsp,
            &self.collision_meshes.blocking_volumes,
        ] {
            draw_mesh(pass, pipeline, mesh, &self.camera_bind_group, lines);
        }
    }
}

struct EditorView {
    preview: Preview,
    host: gpui_viewport::native::Child,
    frames: frames::Frames,
    rendering: editor::RenderPreferences,
    session: EditorSession,
    package_count: usize,
    viewport: Viewport,
    overlays: overlays::OverlayMeshes,
    loading: loading::LoadingState,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Cached GPU form of the textured visualization, built lazily the
    /// first time `ui.filters.textured_view` is enabled for the current project.
    textured_scene: Option<TexturedScene>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum BrushAnchor {
    Left,
    #[default]
    Center,
    Right,
}

impl BrushAnchor {
    const fn label(self) -> &'static str {
        match self {
            Self::Left => "Esquerda",
            Self::Center => "Centro",
            Self::Right => "Direita",
        }
    }

    const fn description(self) -> &'static str {
        match self {
            Self::Left => "O clique inicia à esquerda; a área cresce para a direita e para cima.",
            Self::Center => "A área é distribuída ao redor da célula clicada.",
            Self::Right => "O clique termina à direita; a área cresce para a esquerda e para cima.",
        }
    }
}

#[derive(Clone, Default)]
struct EditorUi {
    open_path: String,
    selection_hidden: bool,
    client_root: String,
    map_type: MapType,
    theme: EditorTheme,
    selected: LayerAddress,
    selection: Vec<LayerAddress>,
    rectangle_start: Option<LayerAddress>,
    line_start: Option<LayerAddress>,
    pending_plain_selection: bool,
    visible_layer: usize,
    brush_width: usize,
    brush_height: usize,
    brush_anchor: BrushAnchor,
    filters: ViewFilters,
    /// Waiting on the user to accept the other client flavour for the
    /// selected region, drawn as an in-app prompt.
    pending_flavour: Option<PendingFlavour>,
    keyboard_height_adjust: bool,
    status: String,
}

#[derive(Clone, Copy, Default)]
struct ViewFilters {
    visual_stride: usize,
    show_nswe_icons: bool,
    textured_view: bool,
    show_selected_layer_only: bool,
    show_all_open_cells: bool,
    hide_fully_open_blocks: bool,
    /// Hides every geodata overlay so only the map itself is visible.
    /// Purely a draw-time filter, so toggling it never rebuilds a mesh.
    hide_all_blocks: bool,
    open_context_radius: usize,
}

#[derive(Clone, Copy)]
enum EditorAction {
    Save,
    ApplyPreset(u8),
    SetHeight(i32),
    Convert(EditableBlockType),
    Undo,
    Redo,
    RestoreBlock,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProjectPicker {
    Client,
    Geodata,
}

#[derive(Clone, Copy)]
struct EditorOverlayOptions {
    selected: LayerAddress,
    open_context_radius: usize,
    show_all_open_cells: bool,
    hide_fully_open_blocks: bool,
    show_selected_layer_only: bool,
}

impl EditorOverlayOptions {
    fn from_ui(ui: &EditorUi) -> Self {
        Self {
            selected: ui.selected,
            open_context_radius: ui.filters.open_context_radius,
            show_all_open_cells: ui.filters.show_all_open_cells,
            hide_fully_open_blocks: ui.filters.hide_fully_open_blocks,
            show_selected_layer_only: ui.filters.show_selected_layer_only,
        }
    }

    fn shows_open_cell(self, x: usize, y: usize) -> bool {
        self.show_all_open_cells
            || (x.abs_diff(self.selected.x) <= self.open_context_radius
                && y.abs_diff(self.selected.y) <= self.open_context_radius)
    }

    fn shows_open_block(self, start_x: usize, start_y: usize) -> bool {
        self.show_all_open_cells
            || start_x <= self.selected.x.saturating_add(self.open_context_radius)
                && start_x + 7 >= self.selected.x.saturating_sub(self.open_context_radius)
                && start_y <= self.selected.y.saturating_add(self.open_context_radius)
                && start_y + 7 >= self.selected.y.saturating_sub(self.open_context_radius)
    }

    fn hides_block(self, document: &Document, block_x: usize, block_y: usize) -> bool {
        self.hide_fully_open_blocks && block_is_fully_open(document, block_x, block_y)
    }

    fn shows_layer(self, layer: usize) -> bool {
        !self.show_selected_layer_only || layer == self.selected.layer
    }
}

#[derive(Default)]
struct EditorSelectionLookup {
    cells: HashSet<(usize, usize, usize)>,
    simple_blocks: HashSet<(usize, usize)>,
}

impl EditorSelectionLookup {
    fn new(document: &Document, selection: &[LayerAddress]) -> Self {
        let mut lookup = Self::default();
        for address in selection {
            let block = (address.x / 8, address.y / 8);
            if document.block_type(block.0, block.1) == Some(EditableBlockType::Simple) {
                lookup.simple_blocks.insert(block);
            } else {
                lookup.cells.insert((address.x, address.y, address.layer));
            }
        }
        lookup
    }

    fn contains_cell(&self, x: usize, y: usize, layer: usize) -> bool {
        self.cells.contains(&(x, y, layer))
    }

    fn contains_simple_block(&self, block_x: usize, block_y: usize) -> bool {
        self.simple_blocks.contains(&(block_x, block_y))
    }

    fn sampled_area_contains_cell(
        &self,
        start_x: usize,
        start_y: usize,
        layer: usize,
        stride: usize,
    ) -> bool {
        let end_x = start_x.saturating_add(stride).min(l2j::MAP_CELLS);
        let end_y = start_y.saturating_add(stride).min(l2j::MAP_CELLS);
        (start_x..end_x).any(|x| (start_y..end_y).any(|y| self.cells.contains(&(x, y, layer))))
    }
}

fn editor_active_selection_count(ui: &EditorUi) -> usize {
    if ui.selection_hidden {
        0
    } else {
        ui.selection.len().max(1)
    }
}

fn decode_nswe_icon_rgba(bytes: &[u8]) -> ([usize; 2], Vec<u8>) {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder
        .read_info()
        .expect("embedded NSWE icon must be a valid PNG");
    let mut decoded = vec![
        0;
        reader
            .output_buffer_size()
            .expect("embedded NSWE icon needs a bounded decode buffer")
    ];
    let info = reader
        .next_frame(&mut decoded)
        .expect("embedded NSWE icon must decode");
    let input = &decoded[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => input.to_vec(),
        png::ColorType::Rgb => input
            .chunks_exact(3)
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2], 255])
            .collect(),
        png::ColorType::Grayscale => input
            .iter()
            .flat_map(|value| [*value, *value, *value, 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => input
            .chunks_exact(2)
            .flat_map(|pixel| [pixel[0], pixel[0], pixel[0], pixel[1]])
            .collect(),
        png::ColorType::Indexed => {
            panic!("embedded NSWE icon should expand palette data during decoding")
        }
    };
    ([info.width as usize, info.height as usize], rgba)
}

fn nswe_icon_bytes(mask: u8) -> &'static [u8] {
    match mask & 0x0f {
        0 => include_bytes!("../assets/editor/nswe/nswe-0.png"),
        1 => include_bytes!("../assets/editor/nswe/nswe-1.png"),
        2 => include_bytes!("../assets/editor/nswe/nswe-2.png"),
        3 => include_bytes!("../assets/editor/nswe/nswe-3.png"),
        4 => include_bytes!("../assets/editor/nswe/nswe-4.png"),
        5 => include_bytes!("../assets/editor/nswe/nswe-5.png"),
        6 => include_bytes!("../assets/editor/nswe/nswe-6.png"),
        7 => include_bytes!("../assets/editor/nswe/nswe-7.png"),
        8 => include_bytes!("../assets/editor/nswe/nswe-8.png"),
        9 => include_bytes!("../assets/editor/nswe/nswe-9.png"),
        10 => include_bytes!("../assets/editor/nswe/nswe-10.png"),
        11 => include_bytes!("../assets/editor/nswe/nswe-11.png"),
        12 => include_bytes!("../assets/editor/nswe/nswe-12.png"),
        13 => include_bytes!("../assets/editor/nswe/nswe-13.png"),
        14 => include_bytes!("../assets/editor/nswe/nswe-14.png"),
        _ => include_bytes!("../assets/editor/nswe/nswe-15.png"),
    }
}

impl EditorView {
    fn with_host(
        host: gpui_viewport::native::Child,
        preview: Preview,
        options: EditorOptions,
        memory: EditorMemory,
    ) -> Self {
        let theme = memory.theme;
        let mut ui = EditorUi {
            open_path: options
                .input
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or(memory.geodata_path),
            client_root: options
                .client_root
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or(memory.client_root),
            map_type: options.map_type.unwrap_or(memory.map_type),
            theme,
            brush_width: 1,
            brush_height: 1,
            filters: ViewFilters {
                visual_stride: 1,
                show_nswe_icons: true,
                open_context_radius: 16,
                ..Default::default()
            },
            ..Default::default()
        };
        ui.status = "Informe o cliente e a geodata para carregar o projeto.".into();
        let overlays = overlays::OverlayMeshes::new(&preview.device);
        Self {
            preview,
            host,
            frames: frames::Frames::default(),
            rendering: memory.rendering,
            session: EditorSession::new(Document::blank(), false, ui),
            package_count: 0,
            viewport: Viewport::default(),
            overlays,
            loading: loading::LoadingState::default(),
            wake: None,
            textured_scene: None,
        }
    }
}

impl EditorView {
    fn set_samples(&mut self, count: u32) {
        let preview = &mut self.preview;
        if count == preview.samples || !preview.supports_samples(count) || self.loading.is_busy() {
            return;
        }

        // The worker drops its GPU context before publishing the completed scene.
        let resources = Arc::get_mut(&mut preview.textured_pipelines)
            .expect("only the active loader shares textured pipeline resources");
        resources.samples = count;
        if let Some(scene) = &mut self.textured_scene {
            scene.rebuild_pipelines(&preview.device, resources);
        }
        preview.pipelines =
            preview
                .pipeline_resources
                .compile(&preview.device, preview.config.format, count);
        preview.targets = RenderTargets::new(&preview.device, &preview.config, count);
        preview.samples = count;
    }

    fn draw_scene<'a>(
        &'a mut self,
        encoder: &'a mut wgpu::CommandEncoder,
        view: &'a wgpu::TextureView,
        viewport: Viewport,
    ) {
        let blocks_visible = self.session.loaded && !self.session.ui.filters.hide_all_blocks;
        if blocks_visible
            && (self.session.overlay_dirty || self.overlays.needs_icons(&self.session.ui))
        {
            self.refresh_editor_meshes();
        }
        let uniform = CameraUniform::new(
            self.preview
                .camera
                .matrix(viewport.width() as u32, viewport.height() as u32),
            self.preview.camera.position,
        );
        self.preview.queue.write_buffer(
            &self.preview.camera_buffer,
            0,
            bytemuck::bytes_of(&uniform),
        );
        if blocks_visible {
            self.overlays.update_visibility(&uniform.view_projection);
        }
        if self.session.ui.filters.textured_view {
            if let Some(scene) = &mut self.textured_scene {
                scene.update_view(&uniform.view_projection, self.preview.camera.forward());
            }
        }
        {
            let mut pass = self.preview.targets.begin_pass(encoder, view);
            pass.set_viewport(
                viewport.left(),
                viewport.top(),
                viewport.width(),
                viewport.height(),
                0.0,
                1.0,
            );
            if self.session.loaded {
                match (self.session.ui.filters.textured_view, &self.textured_scene) {
                    (true, Some(scene)) => {
                        scene.draw(&mut pass, &self.preview.camera_bind_group);
                    }
                    _ => self.preview.draw_collision_meshes(&mut pass, false),
                }
            }
            if blocks_visible {
                self.overlays.draw_geodata(
                    &mut pass,
                    &self.preview.pipelines.geodata_overlay,
                    &self.preview.camera_bind_group,
                    false,
                );
                // The selected cells already use yellow in the base geodata
                // mesh. Draw only their NSWE glyphs over that same surface.
                if self.session.ui.filters.show_nswe_icons {
                    self.overlays.draw_icons(
                        &mut pass,
                        &self.preview.pipelines.nswe_icon,
                        &self.preview.camera_bind_group,
                        &self.preview.nswe_icon_bind_group,
                    );
                }
            }
            if self.preview.ui.wireframe {
                if self.session.loaded {
                    self.preview.draw_collision_meshes(&mut pass, true);
                }
                if blocks_visible {
                    self.overlays.draw_geodata(
                        &mut pass,
                        &self.preview.pipelines.geodata_line,
                        &self.preview.camera_bind_group,
                        true,
                    );
                }
            }
        }
    }
}

impl EditorView {
    fn persist_memory(&self) -> Result<()> {
        if let Some(memory) = self.loading.active_memory(
            &self.session.document,
            self.session.ui.theme,
            self.rendering,
        ) {
            return editor::save_memory(&memory);
        }
        editor::save_memory(&EditorMemory {
            client_root: self.session.ui.client_root.trim().to_owned(),
            geodata_path: self.session.ui.open_path.trim().to_owned(),
            map_type: self.session.ui.map_type,
            theme: self.session.ui.theme,
            rendering: self.rendering,
        })
    }

    fn refresh_editor_meshes(&mut self) {
        self.session.overlay_dirty = false;
        self.overlays.refresh(
            &self.preview.device,
            &self.preview.queue,
            &self.preview.source_map,
            &mut self.session.document,
            &self.session.ui,
        );
    }
}

impl EditorView {
    fn pick_in(&self, viewport: Viewport, point: [f32; 2]) -> Option<LayerAddress> {
        let [x, y] = viewport_ndc(viewport, point)?;
        let width = viewport.width();
        let height = viewport.height();
        // Camera input may already be ahead of the last frame the user saw.
        let camera = self
            .frames
            .displayed
            .as_ref()
            .unwrap_or(&self.preview.camera);
        let forward = camera.forward();
        let right = normalize(cross(forward, [0.0, 1.0, 0.0]));
        let up = cross(right, forward);
        let aspect = width / height;
        let tangent = (55.0_f32.to_radians() * 0.5).tan();
        let ray = normalize(add(
            forward,
            add(scale(right, x * tangent * aspect), scale(up, y * tangent)),
        ));
        if ray[1].abs() < 0.000_1 {
            return None;
        }
        let origin = map_origin(self.preview.source_map.bounds);
        // The preview camera is centred around the map origin, while L2J
        // heights and grid coordinates are in world space.  Walk the ray one
        // L2J cell at a time and test its actual layer height.  The previous
        // two-pass height estimate worked on flat terrain, but could land on a
        // different step (or miss it completely) as soon as the cursor was
        // over stairs, bridges or a multilayer block.
        let ray_origin = [
            camera.position[0] + origin.x,
            camera.position[1] + origin.y,
            camera.position[2] + origin.z,
        ];
        pick_l2j_ray(
            &self.session.document,
            self.preview.source_map.bounds,
            ray_origin,
            ray,
            self.session
                .ui
                .filters
                .show_selected_layer_only
                .then_some(self.session.ui.visible_layer),
            self.session.ui.filters.hide_fully_open_blocks,
        )
    }
}
fn brush_size(requested_size: usize) -> usize {
    requested_size.clamp(1, 256).min(l2j::MAP_CELLS)
}

fn centered_axis_bounds(center: usize, requested_size: usize) -> (usize, usize) {
    let size = brush_size(requested_size);
    let start = center.saturating_sub(size / 2).min(l2j::MAP_CELLS - size);
    (start, start + size)
}

fn forward_axis_bounds(start_pointer: usize, requested_size: usize) -> (usize, usize) {
    let size = brush_size(requested_size);
    let start = start_pointer.min(l2j::MAP_CELLS - size);
    (start, start + size)
}

fn backward_axis_bounds(end_pointer: usize, requested_size: usize) -> (usize, usize) {
    let size = brush_size(requested_size);
    let end = end_pointer.saturating_add(1).max(size).min(l2j::MAP_CELLS);
    (end - size, end)
}

fn brush_area_selection(
    document: &Document,
    center: LayerAddress,
    width: usize,
    height: usize,
    anchor: BrushAnchor,
    hide_fully_open_cells: bool,
) -> Vec<LayerAddress> {
    let ((start_x, end_x), (start_y, end_y)) = match anchor {
        BrushAnchor::Left => (
            forward_axis_bounds(center.x, width),
            backward_axis_bounds(center.y, height),
        ),
        BrushAnchor::Center => (
            centered_axis_bounds(center.x, width),
            centered_axis_bounds(center.y, height),
        ),
        BrushAnchor::Right => (
            backward_axis_bounds(center.x, width),
            backward_axis_bounds(center.y, height),
        ),
    };
    let mut selection = Vec::with_capacity((end_x - start_x) * (end_y - start_y));
    for y in start_y..end_y {
        for x in start_x..end_x {
            let Some(layer_count) = document.layer_count(x, y) else {
                continue;
            };
            if layer_count == 0 {
                continue;
            }
            let address = LayerAddress::new(x, y, center.layer.min(layer_count - 1));
            let Some(layer) = document.cell(address) else {
                continue;
            };
            if layer.height == NULL_HEIGHT || hide_fully_open_cells && layer_is_fully_open(layer) {
                continue;
            }
            selection.push(address);
        }
    }
    selection
}

/// Bresenham over the L2J grid, inclusive at both ends. It is used when no
/// continuous authored strip can be found between the two Ctrl endpoints.
fn rasterized_line(start: LayerAddress, end: LayerAddress) -> Vec<(usize, usize)> {
    let (mut x, mut y) = (start.x as isize, start.y as isize);
    let (end_x, end_y) = (end.x as isize, end.y as isize);
    let delta_x = (end_x - x).abs();
    let delta_y = -(end_y - y).abs();
    let step_x = if x < end_x { 1 } else { -1 };
    let step_y = if y < end_y { 1 } else { -1 };
    let mut error = delta_x + delta_y;
    let mut cells = Vec::with_capacity(delta_x.max((-delta_y) as isize) as usize + 1);
    loop {
        cells.push((x as usize, y as usize));
        if x == end_x && y == end_y {
            break;
        }
        let doubled = error * 2;
        if doubled >= delta_y {
            error += delta_y;
            x += step_x;
        }
        if doubled <= delta_x {
            error += delta_x;
            y += step_y;
        }
    }
    cells
}

fn straight_line_selection(
    document: &Document,
    start: LayerAddress,
    end: LayerAddress,
) -> Vec<LayerAddress> {
    rasterized_line(start, end)
        .into_iter()
        .filter_map(|(x, y)| {
            let layers = document.layer_count(x, y)?;
            Some(LayerAddress::new(
                x,
                y,
                end.layer.min(layers.saturating_sub(1)),
            ))
        })
        .collect()
}

/// Returns the individual L2J cells in one 8×8 block for the requested
/// visible layer.  Simple blocks intentionally expand here even though the
/// renderer shows them as one large quad: an NSWE preset can then promote the
/// block and edit any of its 64 cells independently.
fn block_layer_selection(
    document: &Document,
    block_x: usize,
    block_y: usize,
    layer: usize,
) -> Vec<LayerAddress> {
    if block_x >= 256 || block_y >= 256 {
        return Vec::new();
    }
    let start_x = block_x * 8;
    let start_y = block_y * 8;
    let mut cells = Vec::with_capacity(64);
    for x in start_x..start_x + 8 {
        for y in start_y..start_y + 8 {
            let address = LayerAddress::new(x, y, layer);
            if document.cell(address).is_some() {
                cells.push(address);
            }
        }
    }
    cells
}

/// Coarse state used only for range selection. It matches the three colors in
/// the editor, without requiring every cell in an authored strip to have the
/// exact same directional mask.
fn route_class(layer: Layer) -> u8 {
    match layer.nswe & 0x0f {
        0 => 0,           // blocked / red
        Layer::OPEN => 2, // open / cyan
        _ => 1,           // partially open / orange
    }
}

const FLEX_ROUTE_MARGIN: usize = 64;
const FLEX_ROUTE_MAX_VISITED: usize = 65_536;
const FLEX_ROUTE_MAX_STEP: u16 = 64;
const FLEX_ROUTE_CLASS_CHANGE_COST: u32 = 48;

/// Finds a short cardinal route through one continuous passability family.
/// Open and partial cells may be connected (with a substantial cost) because
/// real routes often switch mask while turning a corner. Blocked cells remain
/// isolated from a walkable route. Cardinal steps deliberately keep a curved
/// row as real L2J cells instead of cutting diagonally across a bend. The
/// state also includes the layer index, so a multilayer cell never silently
/// changes an unrelated ceiling/floor while following a route.
fn flexible_line_selection(
    document: &Document,
    start: LayerAddress,
    end: LayerAddress,
) -> Option<Vec<LayerAddress>> {
    let start_layer = document.cell(start)?;
    let end_layer = document.cell(end)?;
    if start_layer.height == NULL_HEIGHT
        || end_layer.height == NULL_HEIGHT
        || !same_route_family(route_class(start_layer), route_class(end_layer))
    {
        return None;
    }
    if start == end {
        return Some(vec![start]);
    }

    let (map_width, map_height) = Document::dimensions();
    let min_x = start.x.min(end.x).saturating_sub(FLEX_ROUTE_MARGIN);
    let min_y = start.y.min(end.y).saturating_sub(FLEX_ROUTE_MARGIN);
    let max_x = start
        .x
        .max(end.x)
        .saturating_add(FLEX_ROUTE_MARGIN)
        .min(map_width.saturating_sub(1));
    let max_y = start
        .y
        .max(end.y)
        .saturating_add(FLEX_ROUTE_MARGIN)
        .min(map_height.saturating_sub(1));
    let wanted_class = route_class(start_layer);
    let start_key = (start.x, start.y, start.layer);
    let end_key = (end.x, end.y, end.layer);

    // (estimated total, travelled cost, x, y, layer). Reverse turns the
    // standard max heap into a stable min heap without floating point costs.
    let mut frontier = BinaryHeap::new();
    let mut costs = HashMap::new();
    let mut previous = HashMap::new();
    frontier.push(Reverse((
        route_heuristic(start.x, start.y, end.x, end.y),
        0_u32,
        start.x,
        start.y,
        start.layer,
    )));
    costs.insert(start_key, 0_u32);
    let mut visited = 0_usize;

    while let Some(Reverse((_, cost, x, y, layer_index))) = frontier.pop() {
        let key = (x, y, layer_index);
        if costs.get(&key).copied() != Some(cost) {
            continue;
        }
        if key == end_key {
            return reconstruct_route(previous, key);
        }
        visited += 1;
        if visited > FLEX_ROUTE_MAX_VISITED {
            return None;
        }
        let current = document.cell(LayerAddress::new(x, y, layer_index))?;

        for (offset_x, offset_y) in [(0_isize, -1_isize), (0, 1), (-1, 0), (1, 0)] {
            let Some(next_x) = x.checked_add_signed(offset_x) else {
                continue;
            };
            let Some(next_y) = y.checked_add_signed(offset_y) else {
                continue;
            };
            if next_x < min_x || next_x > max_x || next_y < min_y || next_y > max_y {
                continue;
            }
            let Some(layer_count) = document.layer_count(next_x, next_y) else {
                continue;
            };
            for next_layer_index in 0..layer_count {
                let next_address = LayerAddress::new(next_x, next_y, next_layer_index);
                let Some(next) = document.cell(next_address) else {
                    continue;
                };
                let Some(class_cost) = route_class_cost(wanted_class, route_class(next)) else {
                    continue;
                };
                if next.height == NULL_HEIGHT
                    || current.height.abs_diff(next.height) > FLEX_ROUTE_MAX_STEP
                {
                    continue;
                }

                let next_key = (next_x, next_y, next_layer_index);
                let height_cost = u32::from(current.height.abs_diff(next.height)) / 8;
                // Prefer the same mask when both alternatives are present,
                // while permitting turns whose NSWE direction naturally
                // changes along an authored path.
                let mask_cost = u32::from((current.nswe & 0x0f) != (next.nswe & 0x0f));
                let next_cost = cost + 10 + height_cost + mask_cost + class_cost;
                if costs
                    .get(&next_key)
                    .is_some_and(|known| *known <= next_cost)
                {
                    continue;
                }
                costs.insert(next_key, next_cost);
                previous.insert(next_key, key);
                let estimate = next_cost + route_heuristic(next_x, next_y, end.x, end.y);
                frontier.push(Reverse((
                    estimate,
                    next_cost,
                    next_x,
                    next_y,
                    next_layer_index,
                )));
            }
        }
    }
    None
}

fn same_route_family(left: u8, right: u8) -> bool {
    left == right || (left != 0 && right != 0)
}

fn route_class_cost(wanted: u8, candidate: u8) -> Option<u32> {
    if wanted == candidate {
        Some(0)
    } else if wanted != 0 && candidate != 0 {
        // It is still a walkable strip, but preserve a strong preference for
        // the color/mask class selected at the first endpoint.
        Some(FLEX_ROUTE_CLASS_CHANGE_COST)
    } else {
        None
    }
}

fn route_heuristic(x: usize, y: usize, end_x: usize, end_y: usize) -> u32 {
    // The search moves orthogonally, therefore Manhattan distance is an exact
    // admissible lower bound and keeps long rows responsive.
    u32::try_from(x.abs_diff(end_x).saturating_add(y.abs_diff(end_y))).unwrap_or(u32::MAX) * 10
}

fn reconstruct_route(
    previous: HashMap<(usize, usize, usize), (usize, usize, usize)>,
    mut current: (usize, usize, usize),
) -> Option<Vec<LayerAddress>> {
    let mut route = vec![LayerAddress::new(current.0, current.1, current.2)];
    while let Some(&parent) = previous.get(&current) {
        current = parent;
        route.push(LayerAddress::new(current.0, current.1, current.2));
    }
    route.reverse();
    (!route.is_empty()).then_some(route)
}

/// Clamp to the surface even while panels resize or the window is minimized.
#[derive(Clone, Copy, Default)]
struct Viewport {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Viewport {
    fn left(self) -> f32 {
        self.x
    }
    fn top(self) -> f32 {
        self.y
    }
    fn width(self) -> f32 {
        self.w
    }
    fn height(self) -> f32 {
        self.h
    }
    fn right(self) -> f32 {
        self.x + self.w
    }
    fn bottom(self) -> f32 {
        self.y + self.h
    }
}

fn viewport_pixels(rect: Viewport, scale: f32, surface: [u32; 2]) -> Viewport {
    let width = surface[0].max(1) as f32;
    let height = surface[1].max(1) as f32;
    let x = (rect.x * scale).round().clamp(0., width - 1.);
    let y = (rect.y * scale).round().clamp(0., height - 1.);
    Viewport {
        x,
        y,
        w: (rect.right() * scale).round().clamp(x + 1., width) - x,
        h: (rect.bottom() * scale).round().clamp(y + 1., height) - y,
    }
}

fn viewport_ndc(rect: Viewport, [x, y]: [f32; 2]) -> Option<[f32; 2]> {
    if rect.w <= 0.
        || rect.h <= 0.
        || !(rect.x..=rect.right()).contains(&x)
        || !(rect.y..=rect.bottom()).contains(&y)
    {
        return None;
    }
    Some([
        (x - rect.x) / rect.w * 2. - 1.,
        1. - (y - rect.y) / rect.h * 2.,
    ])
}

const NSWE_PRESET_MASKS: [u8; 16] = [15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0];

fn nswe_preset_tooltip(mask: u8) -> String {
    let state = |direction: Direction| {
        if mask & direction.bit() != 0 {
            "aberto"
        } else {
            "bloqueado"
        }
    };
    format!(
        "Aplicar preset NSWE {mask:04b}\nN: {} · S: {} · W: {} · E: {}",
        state(Direction::North),
        state(Direction::South),
        state(Direction::West),
        state(Direction::East),
    )
}

fn dialog_directory(value: &str) -> Option<PathBuf> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let path = PathBuf::from(value);
    if path.is_dir() {
        Some(path)
    } else {
        path.parent()
            .filter(|parent| parent.is_dir())
            .map(Path::to_path_buf)
    }
}

fn layer_is_fully_open(layer: Layer) -> bool {
    layer.height != NULL_HEIGHT && layer.nswe & 0x0f == Layer::OPEN
}

fn block_is_fully_open(document: &Document, block_x: usize, block_y: usize) -> bool {
    let Some(block) = document.block(block_x, block_y) else {
        return false;
    };
    if block.kind() == EditableBlockType::Simple {
        return block
            .layers(0)
            .first()
            .copied()
            .is_some_and(layer_is_fully_open);
    }

    let mut has_surface = false;
    for column in 0..l2j::COLUMNS_PER_BLOCK {
        for layer in block.layers(column) {
            if layer.height == NULL_HEIGHT {
                continue;
            }
            has_surface = true;
            if !layer_is_fully_open(*layer) {
                return false;
            }
        }
    }
    has_surface
}

fn editor_geodata_instances_in_blocks(
    map: &SourceMap,
    document: &Document,
    origin: Vec3,
    stride: usize,
    visibility: EditorOverlayOptions,
    selection: &EditorSelectionLookup,
    block_x: Range<usize>,
    block_y: Range<usize>,
) -> CpuGeodata {
    let mut mesh = CpuGeodata::default();
    let stride = stride.max(1);
    for block_x in block_x {
        for block_y in block_y.clone() {
            let start_x = block_x * 8;
            let start_y = block_y * 8;
            if visibility.hides_block(document, block_x, block_y) {
                continue;
            }
            match document.block_type(block_x, block_y) {
                Some(EditableBlockType::Simple) => {
                    let selected = selection.contains_simple_block(block_x, block_y);
                    if !visibility.shows_layer(0)
                        || !selected && !visibility.shows_open_block(start_x, start_y)
                    {
                        continue;
                    }
                    if let Some(layer) = document.cell(LayerAddress::new(start_x, start_y, 0)) {
                        append_editor_geodata_cell(
                            &mut mesh, map, origin, start_x, start_y, layer, 63.4, selected,
                        );
                    }
                }
                Some(EditableBlockType::Complex | EditableBlockType::Multilayer) => {
                    let sampled_scale = 8.0 * stride as f32 - 0.6;
                    for local_x in 0..8 {
                        for local_y in 0..8 {
                            let x = start_x + local_x;
                            let y = start_y + local_y;
                            let layers = document.layer_count(x, y).unwrap_or(0);
                            for layer in 0..layers {
                                if !visibility.shows_layer(layer) {
                                    continue;
                                }
                                if let Some(cell) = document.cell(LayerAddress::new(x, y, layer)) {
                                    let selected = selection.contains_cell(x, y, layer);
                                    let is_open = layer_is_fully_open(cell);
                                    let sampled_area_selected =
                                        selection.sampled_area_contains_cell(x, y, layer, stride);
                                    if is_open
                                        && (visibility.hide_fully_open_blocks
                                            || !selected
                                                && (!visibility.shows_open_cell(x, y)
                                                    || x % stride != 0
                                                    || y % stride != 0
                                                    || sampled_area_selected))
                                    {
                                        continue;
                                    }
                                    append_editor_geodata_cell(
                                        &mut mesh,
                                        map,
                                        origin,
                                        x,
                                        y,
                                        cell,
                                        if is_open && !selected {
                                            sampled_scale
                                        } else {
                                            7.35
                                        },
                                        selected,
                                    );
                                }
                            }
                        }
                    }
                }
                None => {}
            }
        }
    }
    mesh
}

/// Builds the status-glyph layer that sits directly over the editor's L2J
/// quads.  It intentionally follows the same sampling rules as the coloured
/// cells, so an icon always describes the quad below it.  Partial and blocked
/// columns are never sampled away.
fn editor_nswe_icon_instances_in_blocks(
    map: &SourceMap,
    document: &Document,
    origin: Vec3,
    stride: usize,
    visibility: EditorOverlayOptions,
    selection: &EditorSelectionLookup,
    block_x: Range<usize>,
    block_y: Range<usize>,
) -> CpuNsweIcons {
    let mut mesh = CpuNsweIcons::default();
    let stride = stride.max(1);
    for block_x in block_x {
        for block_y in block_y.clone() {
            let start_x = block_x * 8;
            let start_y = block_y * 8;
            if visibility.hides_block(document, block_x, block_y) {
                continue;
            }
            match document.block_type(block_x, block_y) {
                // Simple is one authored 8×8 surface, so it receives one
                // equally unified glyph instead of 64 repeated cell icons.
                Some(EditableBlockType::Simple) => {
                    let selected = selection.contains_simple_block(block_x, block_y);
                    if visibility.shows_layer(0)
                        && (selected || visibility.shows_open_block(start_x, start_y))
                    {
                        if let Some(layer) = document.cell(LayerAddress::new(start_x, start_y, 0)) {
                            append_editor_nswe_icon(
                                &mut mesh, map, origin, start_x, start_y, layer, 63.4,
                            );
                        }
                    }
                }
                Some(EditableBlockType::Complex | EditableBlockType::Multilayer) => {
                    let sampled_scale = 8.0 * stride as f32 - 0.6;
                    for local_x in 0..8 {
                        for local_y in 0..8 {
                            let x = start_x + local_x;
                            let y = start_y + local_y;
                            let layers = document.layer_count(x, y).unwrap_or(0);
                            for layer_index in 0..layers {
                                if !visibility.shows_layer(layer_index) {
                                    continue;
                                }
                                let Some(layer) =
                                    document.cell(LayerAddress::new(x, y, layer_index))
                                else {
                                    continue;
                                };
                                let selected = selection.contains_cell(x, y, layer_index);
                                let is_open = layer_is_fully_open(layer);
                                let sampled_area_selected =
                                    selection.sampled_area_contains_cell(x, y, layer_index, stride);
                                if is_open
                                    && (visibility.hide_fully_open_blocks
                                        || !selected
                                            && (!visibility.shows_open_cell(x, y)
                                                || x % stride != 0
                                                || y % stride != 0
                                                || sampled_area_selected))
                                {
                                    continue;
                                }
                                append_editor_nswe_icon(
                                    &mut mesh,
                                    map,
                                    origin,
                                    x,
                                    y,
                                    layer,
                                    if is_open && !selected {
                                        sampled_scale
                                    } else {
                                        7.35
                                    },
                                );
                            }
                        }
                    }
                }
                None => {}
            }
        }
    }
    mesh
}

fn append_editor_nswe_icon(
    mesh: &mut CpuNsweIcons,
    map: &SourceMap,
    origin: Vec3,
    x: usize,
    y: usize,
    cell: Layer,
    cell_scale: f32,
) {
    if cell.height == NULL_HEIGHT {
        return;
    }
    mesh.instances.push(NsweIconInstance {
        position: [
            map.bounds.min.x + x as f32 * 16.0 + cell_scale - origin.x,
            cell.height as f32 - origin.y + 2.5,
            map.bounds.min.z + y as f32 * 16.0 + cell_scale - origin.z,
        ],
        // The 256 px glyph remains sharp when enlarged over a Simple block.
        // Complex cells use almost their full surface for legibility at zoom.
        scale: if cell_scale > 8.0 {
            cell_scale * 0.78
        } else {
            cell_scale * 0.92
        },
        mask: (cell.nswe & 0x0f) as f32,
    });
}

/// Finds the first L2J layer actually hit by a view ray. It uses a 2D DDA walk
/// through the fixed 16-unit grid, so a pick is evaluated against each
/// individual stair cell instead of a guessed terrain height or a global layer
/// number that may be hidden below the clicked surface.
fn pick_l2j_ray(
    document: &Document,
    bounds: Box3,
    ray_origin: [f32; 3],
    ray: [f32; 3],
    layer_filter: Option<usize>,
    hide_fully_open_blocks: bool,
) -> Option<LayerAddress> {
    let (mut current_t, end_t) = ray_grid_interval(ray_origin, ray, bounds)?;
    current_t = current_t.max(0.0) + 0.000_1;
    if current_t > end_t {
        return None;
    }

    const CELL_SIZE: f32 = 16.0;
    const GRID_SIZE: isize = 2048;
    let point_x = ray_origin[0] + ray[0] * current_t;
    let point_z = ray_origin[2] + ray[2] * current_t;
    let mut cell_x = ((point_x - bounds.min.x) / CELL_SIZE).floor() as isize;
    let mut cell_y = ((point_z - bounds.min.z) / CELL_SIZE).floor() as isize;
    cell_x = cell_x.clamp(0, GRID_SIZE - 1);
    cell_y = cell_y.clamp(0, GRID_SIZE - 1);

    let step_x = if ray[0] >= 0.0 { 1 } else { -1 };
    let step_y = if ray[2] >= 0.0 { 1 } else { -1 };
    let delta_x = if ray[0].abs() < 0.000_001 {
        f32::INFINITY
    } else {
        CELL_SIZE / ray[0].abs()
    };
    let delta_y = if ray[2].abs() < 0.000_001 {
        f32::INFINITY
    } else {
        CELL_SIZE / ray[2].abs()
    };
    let next_x = bounds.min.x
        + if step_x > 0 {
            (cell_x + 1) as f32 * CELL_SIZE
        } else {
            cell_x as f32 * CELL_SIZE
        };
    let next_y = bounds.min.z
        + if step_y > 0 {
            (cell_y + 1) as f32 * CELL_SIZE
        } else {
            cell_y as f32 * CELL_SIZE
        };
    let mut edge_x = if delta_x.is_finite() {
        (next_x - ray_origin[0]) / ray[0]
    } else {
        f32::INFINITY
    };
    let mut edge_y = if delta_y.is_finite() {
        (next_y - ray_origin[2]) / ray[2]
    } else {
        f32::INFINITY
    };

    // A diagonal ray can cross at most 4,096 cells.  The extra allowance
    // covers exact boundary crossings without risking an unbounded loop.
    for _ in 0..=4_098 {
        if !(0..GRID_SIZE).contains(&cell_x) || !(0..GRID_SIZE).contains(&cell_y) {
            return None;
        }
        let cell_end = edge_x.min(edge_y).min(end_t);
        let x = cell_x as usize;
        let y = cell_y as usize;
        let layers = document.layer_count(x, y)?;
        let hit = (0..layers)
            .filter(|layer| layer_filter.map_or(true, |wanted| *layer == wanted))
            .filter_map(|layer| {
                let cell = document.cell(LayerAddress::new(x, y, layer))?;
                if cell.height == NULL_HEIGHT || hide_fully_open_blocks && layer_is_fully_open(cell)
                {
                    return None;
                }
                let height_t = (cell.height as f32 - ray_origin[1]) / ray[1];
                (height_t >= current_t - 0.001 && height_t <= cell_end + 0.001)
                    .then_some((layer, height_t))
            })
            .min_by(|(_, left), (_, right)| left.total_cmp(right));
        if let Some((layer, _)) = hit {
            return Some(LayerAddress::new(x, y, layer));
        }

        if cell_end >= end_t {
            return None;
        }
        if edge_x < edge_y {
            cell_x += step_x;
            current_t = edge_x;
            edge_x += delta_x;
        } else if edge_y < edge_x {
            cell_y += step_y;
            current_t = edge_y;
            edge_y += delta_y;
        } else {
            // Crossing exactly through a cell corner: advance both axes,
            // otherwise the same corner would be evaluated twice.
            cell_x += step_x;
            cell_y += step_y;
            current_t = edge_x;
            edge_x += delta_x;
            edge_y += delta_y;
        }
    }
    None
}

fn ray_grid_interval(ray_origin: [f32; 3], ray: [f32; 3], bounds: Box3) -> Option<(f32, f32)> {
    let mut enter = f32::NEG_INFINITY;
    let mut exit = f32::INFINITY;
    for (origin, direction, minimum, maximum) in [
        (ray_origin[0], ray[0], bounds.min.x, bounds.max.x),
        (ray_origin[2], ray[2], bounds.min.z, bounds.max.z),
    ] {
        if direction.abs() < 0.000_001 {
            if origin < minimum || origin > maximum {
                return None;
            }
            continue;
        }
        let first = (minimum - origin) / direction;
        let last = (maximum - origin) / direction;
        enter = enter.max(first.min(last));
        exit = exit.min(first.max(last));
        if enter > exit {
            return None;
        }
    }
    Some((enter, exit))
}

fn append_editor_geodata_cell(
    mesh: &mut CpuGeodata,
    map: &SourceMap,
    origin: Vec3,
    x: usize,
    y: usize,
    cell: Layer,
    scale: f32,
    selected: bool,
) {
    if cell.height == NULL_HEIGHT {
        return;
    }
    mesh.instances.push(GeodataInstance {
        position: [
            map.bounds.min.x + x as f32 * 16.0 + scale - origin.x,
            cell.height as f32 - origin.y + 1.25,
            map.bounds.min.z + y as f32 * 16.0 + scale - origin.z,
        ],
        scale,
        color: editor_cell_color(cell, selected),
    });
}

fn editor_cell_color(cell: Layer, selected: bool) -> [u8; 4] {
    if selected {
        return [255, 235, 0, 255];
    }
    match (cell.nswe & 0x0f).count_ones() {
        4 => [0, 205, 230, 165],
        0 => [235, 45, 45, 230],
        _ => [255, 150, 0, 220],
    }
}

struct PreviewUi {
    wireframe: bool,
    culling: bool,
}

impl Default for PreviewUi {
    fn default() -> Self {
        Self {
            wireframe: false,
            culling: true,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Vertex {
    position: [f32; 3],
    color: [f32; 4],
    normal: [f32; 3],
}

impl Vertex {
    const ATTRIBUTES: [wgpu::VertexAttribute; 3] =
        wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4, 2 => Float32x3];

    fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

#[derive(Clone, Default)]
struct CpuMesh {
    vertices: Vec<Vertex>,
    triangles: Vec<u32>,
    lines: Vec<u32>,
}

struct GpuMesh {
    vertices: wgpu::Buffer,
    triangles: wgpu::Buffer,
    lines: wgpu::Buffer,
    triangle_count: u32,
    line_count: u32,
}
impl GpuMesh {
    fn new(device: &wgpu::Device, mesh: &CpuMesh) -> Self {
        let cpu_vertices = if mesh.vertices.is_empty() {
            vec![Vertex {
                position: [0.0; 3],
                color: [0.0; 4],
                normal: [0.0, 1.0, 0.0],
            }]
        } else {
            mesh.vertices.clone()
        };
        let cpu_triangles = if mesh.triangles.is_empty() {
            vec![0u32]
        } else {
            mesh.triangles.clone()
        };
        let cpu_lines = if mesh.lines.is_empty() {
            vec![0u32]
        } else {
            mesh.lines.clone()
        };
        let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("preview-mesh-vertices"),
            contents: bytemuck::cast_slice(&cpu_vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let triangles = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("preview-mesh-triangles"),
            contents: bytemuck::cast_slice(&cpu_triangles),
            usage: wgpu::BufferUsages::INDEX,
        });
        let lines = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("preview-mesh-lines"),
            contents: bytemuck::cast_slice(&cpu_lines),
            usage: wgpu::BufferUsages::INDEX,
        });
        Self {
            vertices,
            triangles,
            lines,
            triangle_count: mesh.triangles.len() as u32,
            line_count: mesh.lines.len() as u32,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct QuadVertex {
    offset: [f32; 2],
}

impl QuadVertex {
    const ATTRIBUTES: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![0 => Float32x2];

    fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GeodataInstance {
    position: [f32; 3],
    scale: f32,
    color: [u8; 4],
}

impl GeodataInstance {
    const ATTRIBUTES: [wgpu::VertexAttribute; 3] = wgpu::vertex_attr_array![
        1 => Float32x3,
        2 => Float32,
        3 => Unorm8x4
    ];

    fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

#[derive(Default)]
struct CpuGeodata {
    instances: Vec<GeodataInstance>,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct NsweIconInstance {
    position: [f32; 3],
    scale: f32,
    mask: f32,
}

impl NsweIconInstance {
    const ATTRIBUTES: [wgpu::VertexAttribute; 3] = wgpu::vertex_attr_array![
        1 => Float32x3,
        2 => Float32,
        3 => Float32
    ];

    fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

#[derive(Default)]
struct CpuNsweIcons {
    instances: Vec<NsweIconInstance>,
}

struct CollisionMeshes {
    terrain: GpuMesh,
    static_meshes: GpuMesh,
    bsp: GpuMesh,
    blocking_volumes: GpuMesh,
}

impl CollisionMeshes {
    fn new(device: &wgpu::Device, map: &SourceMap, origin: Vec3) -> Self {
        let terrain_end = map.geometry.terrain_triangles;
        let meshes_end = terrain_end + map.geometry.static_mesh_triangles;
        let bsp_end = meshes_end + map.geometry.bsp_triangles;
        debug_assert_eq!(
            map.triangles.len(),
            bsp_end + map.geometry.blocking_volume_triangles
        );
        // Do not decimate collision triangles here.  The terrain has two
        // triangles per quad; stepping through that stream to keep a global
        // triangle budget removes one half of many quads and produces the
        // black-and-white checkerboard seen on large underground maps.
        let make = |triangles: &[Triangle], color| {
            GpuMesh::new(device, &source_collision_mesh(triangles, origin, color))
        };
        Self {
            terrain: make(&map.triangles[..terrain_end], [0.85, 0.85, 0.85, 1.0]),
            static_meshes: make(
                &map.triangles[terrain_end..meshes_end],
                [1.0, 0.6, 0.6, 1.0],
            ),
            bsp: make(&map.triangles[meshes_end..bsp_end], [1.0, 1.0, 0.7, 1.0]),
            blocking_volumes: make(&map.triangles[bsp_end..], [1.0, 0.75, 0.35, 1.0]),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct TexturedVertex {
    position: [f32; 3],
    normal: [f32; 3],
    uv: [f32; 2],
}

impl TexturedVertex {
    const ATTRIBUTES: [wgpu::VertexAttribute; 3] =
        wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2];

    fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

/// One independently sortable surface or merged opaque material group.
struct TexturedBatch {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
    material: Arc<wgpu::BindGroup>,
    pipeline: usize,
    center: [f32; 3],
    bounds: [[f32; 3]; 2],
}

/// GPU-resident form of `unreal::VisualScene`, built once when the textured
/// view is enabled (or a new project loads while it's already enabled).
struct TexturedScene {
    /// Estimated GPU payload, excluding driver overhead and transient staging.
    resident_bytes: u64,
    batches: Vec<TexturedBatch>,
    pipelines: Vec<(TexturedPipelineKey, wgpu::RenderPipeline)>,
    visible_order: Vec<usize>,
    view_projection: Option<[[f32; 4]; 4]>,
    opaque_order: Vec<usize>,
    blended_order: Vec<(usize, f32)>,
    sort_direction: Option<[f32; 3]>,
}

impl TexturedScene {
    fn rebuild_pipelines(&mut self, device: &wgpu::Device, resources: &TexturedPipelineResources) {
        // Keep the indices referenced by all batches, including currently hidden ones.
        for (key, pipeline) in &mut self.pipelines {
            *pipeline = create_textured_pipeline(device, resources, *key);
        }
    }

    fn update_view(&mut self, matrix: &[[f32; 4]; 4], forward: [f32; 3]) {
        if self.view_projection == Some(*matrix) && self.sort_direction == Some(forward) {
            return;
        }
        self.sort_blended(forward);
        self.view_projection = Some(*matrix);
        let frustum = ViewFrustum::new(matrix);
        self.visible_order.clear();
        self.visible_order.extend(
            self.opaque_order
                .iter()
                .copied()
                .chain(self.blended_order.iter().map(|(index, _)| *index))
                .filter(|index| frustum.intersects(self.batches[*index].bounds)),
        );
    }

    fn sort_blended(&mut self, forward: [f32; 3]) {
        if self.sort_direction == Some(forward) {
            return;
        }
        self.sort_direction = Some(forward);
        for (index, depth) in &mut self.blended_order {
            // Camera translation subtracts the same value from every depth,
            // so only a changed viewing direction can change this ordering.
            *depth = dot(self.batches[*index].center, forward);
        }
        self.blended_order
            .sort_unstable_by(|left, right| right.1.total_cmp(&left.1).then(left.0.cmp(&right.0)));
    }

    fn draw<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>, camera: &'a wgpu::BindGroup) {
        pass.set_bind_group(0, camera, &[]);
        let mut pipeline = None;
        let mut material: Option<&Arc<wgpu::BindGroup>> = None;
        for index in &self.visible_order {
            let batch = &self.batches[*index];
            if pipeline != Some(batch.pipeline) {
                let (_, variant) = &self.pipelines[batch.pipeline];
                pass.set_pipeline(variant);
                pipeline = Some(batch.pipeline);
            }
            if material.is_none_or(|previous| !Arc::ptr_eq(previous, &batch.material)) {
                pass.set_bind_group(1, &batch.material, &[]);
                material = Some(&batch.material);
            }
            pass.set_vertex_buffer(0, batch.vertices.slice(..));
            pass.set_index_buffer(batch.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..batch.index_count, 0, 0..1);
        }
    }
}

struct ViewFrustum {
    planes: [[f32; 4]; 6],
}

impl ViewFrustum {
    fn new(matrix: &[[f32; 4]; 4]) -> Self {
        let row = |r: usize| std::array::from_fn::<_, 4, _>(|c| matrix[c][r]);
        let x = row(0);
        let y = row(1);
        let z = row(2);
        let w = row(3);
        Self {
            planes: [
                std::array::from_fn(|i| w[i] + x[i]),
                std::array::from_fn(|i| w[i] - x[i]),
                std::array::from_fn(|i| w[i] + y[i]),
                std::array::from_fn(|i| w[i] - y[i]),
                z, // wgpu's near clip plane is z >= 0, not z >= -w.
                std::array::from_fn(|i| w[i] - z[i]),
            ],
        }
    }

    fn intersects(&self, bounds: [[f32; 3]; 2]) -> bool {
        self.planes.iter().all(|plane| {
            let mut distance = plane[3];
            for axis in 0..3 {
                let corner = if plane[axis] >= 0.0 {
                    bounds[1][axis]
                } else {
                    bounds[0][axis]
                };
                distance += plane[axis] * corner;
            }
            // Reject only a box fully outside. Keep plane crossings, boundary
            // contacts and non-finite data conservatively visible.
            !(distance < -0.001)
        })
    }
}

/// Rebases a visual batch onto the preview's origin-relative space.
///
/// `VisualScene` carries absolute Lineage II world coordinates, but every
/// mesh the preview renders (collision geometry, geodata cells, NSWE icons)
/// is expressed relative to `map_origin` so the camera can work near zero
/// and keep f32 precision. Skipping this rebase puts the textured scene
/// tens of thousands of units away from the geodata it is meant to overlay.
fn textured_batch_vertices(batch: &VisualBatch, origin: Vec3) -> Vec<TexturedVertex> {
    batch
        .vertices
        .iter()
        .map(|(position, normal, uv)| TexturedVertex {
            position: [
                position.x - origin.x,
                position.y - origin.y,
                position.z - origin.z,
            ],
            normal: [normal.x, normal.y, normal.z],
            uv: *uv,
        })
        .collect()
}

fn source_collision_mesh(triangles: &[Triangle], origin: Vec3, color: [f32; 4]) -> CpuMesh {
    let mut mesh = CpuMesh::default();
    for triangle in triangles {
        append_triangle(&mut mesh, *triangle, origin, color);
    }
    mesh
}

fn append_triangle(mesh: &mut CpuMesh, triangle: Triangle, origin: Vec3, color: [f32; 4]) {
    let base = mesh.vertices.len() as u32;
    let normal = (triangle.b - triangle.a)
        .cross(triangle.c - triangle.a)
        .normalize_or_zero();
    for point in [triangle.a, triangle.b, triangle.c] {
        mesh.vertices.push(Vertex {
            position: [point.x - origin.x, point.y - origin.y, point.z - origin.z],
            color,
            normal: [normal.x, normal.y, normal.z],
        });
    }
    mesh.triangles
        .extend_from_slice(&[base, base + 1, base + 2]);
    mesh.lines
        .extend_from_slice(&[base, base + 1, base + 1, base + 2, base + 2, base]);
}

fn draw_mesh<'a>(
    pass: &mut wgpu::RenderPass<'a>,
    pipeline: &'a wgpu::RenderPipeline,
    mesh: &'a GpuMesh,
    camera: &'a wgpu::BindGroup,
    lines: bool,
) {
    let count = if lines {
        mesh.line_count
    } else {
        mesh.triangle_count
    };
    if count == 0 {
        return;
    }
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, camera, &[]);
    pass.set_vertex_buffer(0, mesh.vertices.slice(..));
    pass.set_index_buffer(
        if lines {
            mesh.lines.slice(..)
        } else {
            mesh.triangles.slice(..)
        },
        wgpu::IndexFormat::Uint32,
    );
    pass.draw_indexed(0..count, 0, 0..1);
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CameraUniform {
    view_projection: [[f32; 4]; 4],
    position: [f32; 3],
    _padding: f32,
}

impl CameraUniform {
    fn new(view_projection: [[f32; 4]; 4], position: [f32; 3]) -> Self {
        Self {
            view_projection,
            position,
            _padding: 0.0,
        }
    }
}

fn create_camera_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("editor-camera-layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    })
}

#[derive(Clone, Copy, PartialEq)]
struct Camera {
    position: [f32; 3],
    yaw: f32,
    pitch: f32,
    speed: f32,
}

impl Camera {
    fn for_bounds(bounds: Box3) -> Self {
        let width = bounds.max.x - bounds.min.x;
        let depth = bounds.max.z - bounds.min.z;
        let extent = width.max(depth).max(2_000.0);
        let position = [extent * 0.72, extent * 0.65, extent * 0.72];
        let horizontal = (position[0] * position[0] + position[2] * position[2]).sqrt();
        Self {
            position,
            yaw: (-position[2]).atan2(-position[0]),
            pitch: (-position[1]).atan2(horizontal),
            speed: extent * 0.7,
        }
    }

    fn reset(&mut self, bounds: Box3) {
        *self = Self::for_bounds(bounds);
    }

    fn matrix(&self, width: u32, height: u32) -> [[f32; 4]; 4] {
        let forward = self.forward();
        let target = add(self.position, forward);
        let aspect = width.max(1) as f32 / height.max(1) as f32;
        multiply(
            perspective_rh(55.0_f32.to_radians(), aspect, 1.0, 250_000.0),
            look_at_rh(self.position, target, [0.0, 1.0, 0.0]),
        )
    }

    fn forward(&self) -> [f32; 3] {
        [
            self.yaw.cos() * self.pitch.cos(),
            self.pitch.sin(),
            self.yaw.sin() * self.pitch.cos(),
        ]
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum KeyCode {
    KeyW,
    KeyS,
    KeyA,
    KeyD,
    KeyQ,
    KeyE,
    Shift,
}
#[derive(Default)]
struct CameraInput {
    pressed: HashSet<KeyCode>,
    left_pressed: bool,
    right_pressed: bool,
    dual_button_navigation: bool,
}

impl CameraInput {
    fn set_button(&mut self, session: &mut EditorSession, right: bool, down: bool) {
        if right {
            self.right_pressed = down;
        } else {
            self.left_pressed = down;
        }
        self.update_dual_button_navigation();
        if self.dual_button_navigation {
            session.cancel_gesture();
        }
    }
    fn update_dual_button_navigation(&mut self) {
        if self.left_pressed && self.right_pressed {
            self.dual_button_navigation = true;
        } else if !self.left_pressed && !self.right_pressed {
            self.dual_button_navigation = false;
        }
    }

    fn uses_left_for_vertical_navigation(&self) -> bool {
        self.right_pressed || self.dual_button_navigation
    }

    fn apply_mouse_motion(&self, camera: &mut Camera, delta_x: f64, delta_y: f64) {
        if self.left_pressed && self.right_pressed {
            elevate_camera(camera, delta_y);
        } else {
            rotate_camera(camera, delta_x, delta_y);
        }
    }

    fn update_camera(&self, camera: &mut Camera, elapsed: f32) {
        let forward = camera.forward();
        let horizontal_forward = normalize([forward[0], 0.0, forward[2]]);
        let right = normalize([-horizontal_forward[2], 0.0, horizontal_forward[0]]);
        let moving_fast = self.pressed.contains(&KeyCode::Shift);
        let speed = if moving_fast { 1.0 } else { NORMAL_MOVE_SPEED };
        let distance = camera.speed * elapsed * speed;
        if self.pressed.contains(&KeyCode::KeyW) {
            camera.position = add(camera.position, scale(forward, distance));
        }
        if self.pressed.contains(&KeyCode::KeyS) {
            camera.position = add(camera.position, scale(forward, -distance));
        }
        if self.pressed.contains(&KeyCode::KeyD) {
            camera.position = add(camera.position, scale(right, distance));
        }
        if self.pressed.contains(&KeyCode::KeyA) {
            camera.position = add(camera.position, scale(right, -distance));
        }
        if self.pressed.contains(&KeyCode::KeyE) {
            camera.position[1] += distance;
        }
        if self.pressed.contains(&KeyCode::KeyQ) {
            camera.position[1] -= distance;
        }
    }
}

fn rotate_camera(camera: &mut Camera, delta_x: f64, delta_y: f64) {
    camera.yaw += delta_x as f32 * MOUSE_LOOK_SENSITIVITY;
    camera.pitch = (camera.pitch - delta_y as f32 * MOUSE_LOOK_SENSITIVITY).clamp(-1.52, 1.52);
}

fn elevate_camera(camera: &mut Camera, delta_y: f64) {
    camera.position[1] -= delta_y as f32 * camera.speed * MOUSE_ELEVATION_SENSITIVITY;
}

struct PreviewPipelines {
    triangle: wgpu::RenderPipeline,
    triangle_no_cull: wgpu::RenderPipeline,
    line: wgpu::RenderPipeline,
    geodata_overlay: wgpu::RenderPipeline,
    geodata_line: wgpu::RenderPipeline,
    nswe_icon: wgpu::RenderPipeline,
}

/// Shader modules and layouts outlive the sample-count-specific pipelines.
struct PreviewPipelineResources {
    collision: wgpu::ShaderModule,
    geodata: wgpu::ShaderModule,
    icons: wgpu::ShaderModule,
    mesh_layout: wgpu::PipelineLayout,
    icon_layout: wgpu::PipelineLayout,
}

impl PreviewPipelineResources {
    fn new(
        device: &wgpu::Device,
        camera_layout: &wgpu::BindGroupLayout,
        atlas_layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let shader = |label, source: &'static str| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            })
        };
        Self {
            collision: shader("preview-shader", PREVIEW_SHADER),
            geodata: shader("geodata-preview-shader", GEODATA_SHADER),
            icons: shader("editor-nswe-icon-shader", NSWE_ICON_SHADER),
            mesh_layout: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("preview-pipeline-layout"),
                bind_group_layouts: &[camera_layout],
                push_constant_ranges: &[],
            }),
            icon_layout: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("editor-nswe-icon-pipeline-layout"),
                bind_group_layouts: &[camera_layout, atlas_layout],
                push_constant_ranges: &[],
            }),
        }
    }

    fn compile(
        &self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        samples: u32,
    ) -> PreviewPipelines {
        let make = |label,
                    layout: &wgpu::PipelineLayout,
                    module: &wgpu::ShaderModule,
                    buffers: &[wgpu::VertexBufferLayout<'_>],
                    topology,
                    cull_mode,
                    depth_write_enabled,
                    depth_compare| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: "vs_main",
                    buffers,
                },
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: "fs_main",
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    topology,
                    cull_mode,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled,
                    depth_compare,
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: msaa_state(samples),
                multiview: None,
            })
        };
        let collision = |label, topology, cull_mode| {
            make(
                label,
                &self.mesh_layout,
                &self.collision,
                &[Vertex::layout()],
                topology,
                cull_mode,
                true,
                wgpu::CompareFunction::Less,
            )
        };
        let geodata = |label, topology| {
            make(
                label,
                &self.mesh_layout,
                &self.geodata,
                &[QuadVertex::layout(), GeodataInstance::layout()],
                topology,
                None,
                // Retain the nearest surface in multilayer blocks.
                true,
                wgpu::CompareFunction::LessEqual,
            )
        };
        PreviewPipelines {
            triangle: collision(
                "preview-triangles-cull",
                wgpu::PrimitiveTopology::TriangleList,
                Some(wgpu::Face::Back),
            ),
            triangle_no_cull: collision(
                "preview-triangles-no-cull",
                wgpu::PrimitiveTopology::TriangleList,
                None,
            ),
            line: collision("preview-lines", wgpu::PrimitiveTopology::LineList, None),
            geodata_overlay: geodata(
                "geodata-editor-overlay",
                wgpu::PrimitiveTopology::TriangleList,
            ),
            geodata_line: geodata("geodata-preview-lines", wgpu::PrimitiveTopology::LineList),
            nswe_icon: make(
                "editor-nswe-icon-pipeline",
                &self.icon_layout,
                &self.icons,
                &[QuadVertex::layout(), NsweIconInstance::layout()],
                wgpu::PrimitiveTopology::TriangleList,
                None,
                // Glyphs obey the cell's depth without hiding other glyphs.
                false,
                wgpu::CompareFunction::LessEqual,
            ),
        }
    }
}

fn create_nswe_icon_resources(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
) -> (wgpu::BindGroupLayout, wgpu::BindGroup) {
    const ICON_SIDE: u32 = 256;
    const ATLAS_SIDE: u32 = ICON_SIDE * 4;
    let pixels = nswe_icon_atlas();
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("editor-nswe-icon-atlas"),
        size: wgpu::Extent3d {
            width: ATLAS_SIDE,
            height: ATLAS_SIDE,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::ImageCopyTexture {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &pixels,
        wgpu::ImageDataLayout {
            offset: 0,
            bytes_per_row: Some(4 * ATLAS_SIDE),
            rows_per_image: Some(ATLAS_SIDE),
        },
        wgpu::Extent3d {
            width: ATLAS_SIDE,
            height: ATLAS_SIDE,
            depth_or_array_layers: 1,
        },
    );
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("editor-nswe-icon-sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::FilterMode::Nearest,
        ..Default::default()
    });
    let atlas_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("editor-nswe-icon-atlas-layout"),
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
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("editor-nswe-icon-atlas-bind-group"),
        layout: &atlas_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&sampler),
            },
        ],
    });
    (atlas_layout, bind_group)
}

/// Bind group layout shared by every material texture in the textured
/// visualization. Kept separate from the NSWE icon atlas layout because
/// material textures need `Repeat` addressing (terrain/wall tiling) instead
/// of the icon atlas's `ClampToEdge`.
fn create_material_texture_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("editor-material-texture-layout"),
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
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    })
}

/// sRGB byte -> linear float, for the 256 possible channel values.
///
/// The client's bitmaps are sRGB-encoded and the GPU samples them through
/// `Rgba8UnormSrgb`, so any CPU-side filtering has to leave gamma space too:
/// averaging the raw bytes darkens every mip level (a 0/255 checkerboard
/// averages to 128, which is ~22% light instead of 50%), which is exactly
/// what makes a distant tiled wall read as a dark smear.
static SRGB_TO_LINEAR: LazyLock<[f32; 256]> = LazyLock::new(|| {
    let mut table = [0.0; 256];
    for (value, slot) in table.iter_mut().enumerate() {
        let channel = value as f32 / 255.0;
        *slot = if channel <= 0.040_45 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        };
    }
    table
});

fn linear_to_srgb(channel: f32) -> u8 {
    let encoded = if channel <= 0.003_130_8 {
        channel * 12.92
    } else {
        1.055 * channel.powf(1.0 / 2.4) - 0.055
    };
    (encoded * 255.0 + 0.5).clamp(0.0, 255.0) as u8
}

/// Downsamples one RGBA8 level to half its size using a 2×2 box filter in
/// linear light (clamping at odd edges). Used to build a full mip chain on
/// the CPU, since decoded client textures arrive as a single top-level
/// bitmap. Alpha is linear already, so it is averaged directly.
fn downsample_rgba(width: u32, height: u32, rgba: &[u8]) -> (u32, u32, Vec<u8>) {
    let next_width = (width / 2).max(1);
    let next_height = (height / 2).max(1);
    let to_linear = &*SRGB_TO_LINEAR;
    let at = |x: u32, y: u32| -> usize {
        let x = x.min(width - 1);
        let y = y.min(height - 1);
        ((y * width + x) * 4) as usize
    };
    let mut next = vec![0u8; (next_width * next_height * 4) as usize];
    for y in 0..next_height {
        for x in 0..next_width {
            let corners = [
                at(x * 2, y * 2),
                at(x * 2 + 1, y * 2),
                at(x * 2, y * 2 + 1),
                at(x * 2 + 1, y * 2 + 1),
            ];
            let target = ((y * next_width + x) * 4) as usize;
            for channel in 0..3 {
                let sum: f32 = corners
                    .iter()
                    .map(|corner| to_linear[rgba[corner + channel] as usize])
                    .sum();
                next[target + channel] = linear_to_srgb(sum * 0.25);
            }
            let alpha: u32 = corners
                .iter()
                .map(|corner| rgba[corner + 3] as u32)
                .sum::<u32>();
            next[target + 3] = (alpha / 4) as u8;
        }
    }
    (next_width, next_height, next)
}

/// Uploads the borrowed base level plus a full generated mip chain. The
/// worker caches views so independently sortable surfaces sharing a bitmap
/// do not each allocate another copy of that texture on the GPU.
fn create_material_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> wgpu::TextureView {
    let mip_level_count = u32::BITS - width.max(height).leading_zeros();
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("editor-material-texture"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let (mut level_width, mut level_height) = (width, height);
    let mut level_rgba = Cow::Borrowed(rgba);
    for level in 0..mip_level_count {
        queue.write_texture(
            wgpu::ImageCopyTexture {
                texture: &texture,
                mip_level: level,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &level_rgba,
            wgpu::ImageDataLayout {
                offset: 0,
                bytes_per_row: Some(4 * level_width),
                rows_per_image: Some(level_height),
            },
            wgpu::Extent3d {
                width: level_width,
                height: level_height,
                depth_or_array_layers: 1,
            },
        );
        if level + 1 < mip_level_count {
            let (next_width, next_height, next_rgba) =
                downsample_rgba(level_width, level_height, &level_rgba);
            level_width = next_width;
            level_height = next_height;
            level_rgba = Cow::Owned(next_rgba);
        }
    }
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

fn create_material_sampler(device: &wgpu::Device) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("editor-material-sampler"),
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        address_mode_w: wgpu::AddressMode::Repeat,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::FilterMode::Linear,
        // Terrain and wall textures are almost always seen at a grazing
        // angle, where isotropic mip selection blurs along the wrong axis
        // and smears the tiling into vertical streaks. All three filters
        // are Linear, which is what wgpu requires to accept this.
        anisotropy_clamp: 8,
        ..Default::default()
    })
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MaterialUniform {
    alpha_cutoff: f32,
    alpha_source: u32,
    _padding: [u32; 2],
}

fn create_material_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    texture: &wgpu::TextureView,
    opacity: Option<&wgpu::TextureView>,
    state: VisualMaterialState,
) -> wgpu::BindGroup {
    let uniform = MaterialUniform {
        alpha_cutoff: state
            .alpha_cutoff
            .map_or(-1.0, |value| f32::from(value) / 255.0),
        alpha_source: if opacity.is_some() {
            2
        } else {
            u32::from(state.use_texture_alpha)
        },
        _padding: [0; 2],
    };
    let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("editor-material-uniform"),
        contents: bytemuck::bytes_of(&uniform),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("editor-material-bind-group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(texture),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(opacity.unwrap_or(texture)),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: buffer.as_entire_binding(),
            },
        ],
    })
}

/// Flat neutral gray used for surfaces whose material didn't resolve to a
/// decodable texture (unsupported bitmap format or unresolved material graph).
const FALLBACK_MATERIAL_RGBA: [u8; 4] = [170, 170, 170, 255];

/// Only blend and depth affect pipeline compilation; authored alpha source
/// and cutoff are material uniforms and must not multiply pipeline variants.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct TexturedPipelineKey {
    blend: VisualBlend,
    depth_write: bool,
    depth_test: bool,
}

impl From<VisualMaterialState> for TexturedPipelineKey {
    fn from(state: VisualMaterialState) -> Self {
        Self {
            blend: state.blend,
            depth_write: state.depth_write,
            depth_test: state.depth_test,
        }
    }
}

/// The loader and runtime MSAA changes compile variants from the same program.
struct TexturedPipelineResources {
    shader: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    samples: u32,
}

impl TexturedPipelineResources {
    fn new(
        device: &wgpu::Device,
        camera_layout: &wgpu::BindGroupLayout,
        material_layout: &wgpu::BindGroupLayout,
        format: wgpu::TextureFormat,
        samples: u32,
    ) -> Self {
        Self {
            shader: device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("editor-textured-shader"),
                source: wgpu::ShaderSource::Wgsl(TEXTURED_SHADER.into()),
            }),
            layout: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("editor-textured-pipeline-layout"),
                bind_group_layouts: &[camera_layout, material_layout],
                push_constant_ranges: &[],
            }),
            format,
            samples,
        }
    }
}

fn material_blend(blend: VisualBlend) -> Option<wgpu::BlendState> {
    let (src_factor, dst_factor) = match blend {
        VisualBlend::Opaque | VisualBlend::Invisible => return None,
        VisualBlend::Alpha => (
            wgpu::BlendFactor::SrcAlpha,
            wgpu::BlendFactor::OneMinusSrcAlpha,
        ),
        VisualBlend::AlphaModulate => (wgpu::BlendFactor::Dst, wgpu::BlendFactor::OneMinusSrcAlpha),
        VisualBlend::Translucent => (wgpu::BlendFactor::One, wgpu::BlendFactor::OneMinusSrc),
        VisualBlend::Modulate => (wgpu::BlendFactor::Dst, wgpu::BlendFactor::Src),
        VisualBlend::Brighten => (wgpu::BlendFactor::One, wgpu::BlendFactor::One),
        VisualBlend::Darken => (wgpu::BlendFactor::Zero, wgpu::BlendFactor::OneMinusSrc),
    };
    Some(wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor,
            dst_factor,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent::OVER,
    })
}

/// No culling: the visual mesh/BSP winding is not normalized.
fn create_textured_pipeline(
    device: &wgpu::Device,
    resources: &TexturedPipelineResources,
    key: TexturedPipelineKey,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("editor-textured-pipeline"),
        layout: Some(&resources.layout),
        vertex: wgpu::VertexState {
            module: &resources.shader,
            entry_point: "vs_main",
            buffers: &[TexturedVertex::layout()],
        },
        fragment: Some(wgpu::FragmentState {
            module: &resources.shader,
            entry_point: "fs_main",
            targets: &[Some(wgpu::ColorTargetState {
                format: resources.format,
                blend: material_blend(key.blend),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            polygon_mode: wgpu::PolygonMode::Fill,
            unclipped_depth: false,
            conservative: false,
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: key.depth_write,
            depth_compare: if key.depth_test {
                wgpu::CompareFunction::Less
            } else {
                wgpu::CompareFunction::Always
            },
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: msaa_state(resources.samples),
        multiview: None,
    })
}

fn nswe_icon_atlas() -> Vec<u8> {
    const ICON_SIDE: usize = 256;
    const ATLAS_SIDE: usize = ICON_SIDE * 4;
    let mut atlas = vec![0; ATLAS_SIDE * ATLAS_SIDE * 4];
    for mask in 0..16_usize {
        let (size, icon) = decode_nswe_icon_rgba(nswe_icon_bytes(mask as u8));
        assert_eq!(size, [ICON_SIDE, ICON_SIDE], "NSWE icon must be 256×256");
        let origin_x = (mask % 4) * ICON_SIDE;
        let origin_y = (mask / 4) * ICON_SIDE;
        for row in 0..ICON_SIDE {
            let source = &icon[row * ICON_SIDE * 4..(row + 1) * ICON_SIDE * 4];
            let start = ((origin_y + row) * ATLAS_SIDE + origin_x) * 4;
            atlas[start..start + ICON_SIDE * 4].copy_from_slice(source);
        }
    }
    atlas
}

/// Multisample state shared by every pipeline drawing into the preview's
/// render pass. All of them must agree with the attachments' sample count.
fn msaa_state(count: u32) -> wgpu::MultisampleState {
    wgpu::MultisampleState {
        count,
        ..Default::default()
    }
}

struct RenderTargets {
    depth: wgpu::TextureView,
    msaa: Option<wgpu::TextureView>,
}

impl RenderTargets {
    fn new(device: &wgpu::Device, config: &wgpu::SurfaceConfiguration, samples: u32) -> Self {
        let attachment = |label, format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: config.width,
                        height: config.height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: samples,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        Self {
            depth: attachment("preview-depth", DEPTH_FORMAT),
            msaa: (samples > 1).then(|| attachment("preview-msaa-color", config.format)),
        }
    }

    fn begin_pass<'a>(
        &'a self,
        encoder: &'a mut wgpu::CommandEncoder,
        target: &'a wgpu::TextureView,
    ) -> wgpu::RenderPass<'a> {
        // At 1x the surface itself is the color attachment and must be stored.
        let (view, resolve_target, store) = match &self.msaa {
            Some(color) => (color, Some(target), wgpu::StoreOp::Discard),
            None => (target, None, wgpu::StoreOp::Store),
        };
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("editor-render-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
        })
    }
}

fn map_origin(bounds: Box3) -> Vec3 {
    Vec3::new(
        (bounds.min.x + bounds.max.x) * 0.5,
        (bounds.min.y + bounds.max.y) * 0.5,
        (bounds.min.z + bounds.max.z) * 0.5,
    )
}

/// Reports the preview camera in the Lineage/Unreal order used by the old UI:
/// X, Y, Z. Preview rendering uses Recast's swapped X, Z, Y basis and recenters
/// map meshes around their bounds, so both transforms are reversed here.
fn camera_location(bounds: Box3, position: [f32; 3]) -> [i32; 3] {
    let origin = map_origin(bounds);
    [
        (position[0] + origin.x) as i32,
        (position[2] + origin.z) as i32,
        (position[1] + origin.y) as i32,
    ]
}

fn add(lhs: [f32; 3], rhs: [f32; 3]) -> [f32; 3] {
    [lhs[0] + rhs[0], lhs[1] + rhs[1], lhs[2] + rhs[2]]
}

fn subtract(lhs: [f32; 3], rhs: [f32; 3]) -> [f32; 3] {
    [lhs[0] - rhs[0], lhs[1] - rhs[1], lhs[2] - rhs[2]]
}

fn scale(value: [f32; 3], amount: f32) -> [f32; 3] {
    [value[0] * amount, value[1] * amount, value[2] * amount]
}

fn dot(lhs: [f32; 3], rhs: [f32; 3]) -> f32 {
    lhs[0] * rhs[0] + lhs[1] * rhs[1] + lhs[2] * rhs[2]
}

fn cross(lhs: [f32; 3], rhs: [f32; 3]) -> [f32; 3] {
    [
        lhs[1] * rhs[2] - lhs[2] * rhs[1],
        lhs[2] * rhs[0] - lhs[0] * rhs[2],
        lhs[0] * rhs[1] - lhs[1] * rhs[0],
    ]
}

fn normalize(value: [f32; 3]) -> [f32; 3] {
    let length = dot(value, value).sqrt();
    if length > 0.000_001 {
        scale(value, 1.0 / length)
    } else {
        [0.0, 0.0, 0.0]
    }
}

fn multiply(lhs: [[f32; 4]; 4], rhs: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let mut result = [[0.0; 4]; 4];
    for column in 0..4 {
        for row in 0..4 {
            result[column][row] = (0..4)
                .map(|index| lhs[index][row] * rhs[column][index])
                .sum();
        }
    }
    result
}

fn perspective_rh(fov_y: f32, aspect: f32, near: f32, far: f32) -> [[f32; 4]; 4] {
    let f = 1.0 / (fov_y * 0.5).tan();
    [
        [f / aspect, 0.0, 0.0, 0.0],
        [0.0, f, 0.0, 0.0],
        [0.0, 0.0, far / (near - far), -1.0],
        [0.0, 0.0, near * far / (near - far), 0.0],
    ]
}

fn look_at_rh(eye: [f32; 3], target: [f32; 3], up: [f32; 3]) -> [[f32; 4]; 4] {
    let forward = normalize(subtract(target, eye));
    let side = normalize(cross(forward, up));
    let up = cross(side, forward);
    [
        [side[0], up[0], -forward[0], 0.0],
        [side[1], up[1], -forward[1], 0.0],
        [side[2], up[2], -forward[2], 0.0],
        [-dot(side, eye), -dot(up, eye), dot(forward, eye), 1.0],
    ]
}

const PREVIEW_SHADER: &str = r#"
struct Camera {
    view_projection: mat4x4<f32>,
    position: vec3<f32>,
    _padding: f32,
};

@group(0) @binding(0)
var<uniform> camera: Camera;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) color: vec4<f32>,
    @location(2) normal: vec3<f32>,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) world_position: vec3<f32>,
    @location(2) normal: vec3<f32>,
};

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    var output: VertexOutput;
    output.position = camera.view_projection * vec4<f32>(input.position, 1.0);
    output.color = input.color;
    output.world_position = input.position;
    output.normal = input.normal;
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let base_color = input.color.rgb;
    let light = normalize(camera.position - input.world_position);
    let front_face = dot(input.normal, light) >= 0.0;
    let normal = select(-input.normal, input.normal, front_face);
    let shaded_color = select(base_color * 0.5, base_color, front_face);
    let diffuse = shaded_color * max(dot(normal, light), 0.0);
    let display_color = clamp(shaded_color * (base_color * 0.25 + diffuse), vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(srgb_to_linear(display_color), input.color.a);
}

fn srgb_to_linear(color: vec3<f32>) -> vec3<f32> {
    let lower = color / vec3<f32>(12.92);
    let upper = pow((color + vec3<f32>(0.055)) / vec3<f32>(1.055), vec3<f32>(2.4));
    return select(lower, upper, color > vec3<f32>(0.04045));
}
"#;

const GEODATA_SHADER: &str = r#"
struct Camera {
    view_projection: mat4x4<f32>,
    position: vec3<f32>,
    _padding: f32,
};

@group(0) @binding(0)
var<uniform> camera: Camera;

struct VertexInput {
    @location(0) offset: vec2<f32>,
    @location(1) position: vec3<f32>,
    @location(2) scale: f32,
    @location(3) color: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    var output: VertexOutput;
    let point = input.position + vec3<f32>(input.offset.x * input.scale, 0.0, input.offset.y * input.scale);
    output.position = camera.view_projection * vec4<f32>(point, 1.0);
    output.color = input.color;
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(srgb_to_linear(input.color.rgb), input.color.a);
}


fn srgb_to_linear(color: vec3<f32>) -> vec3<f32> {
    let lower = color / vec3<f32>(12.92);
    let upper = pow((color + vec3<f32>(0.055)) / vec3<f32>(1.055), vec3<f32>(2.4));
    return select(lower, upper, color > vec3<f32>(0.04045));

}
"#;

const NSWE_ICON_SHADER: &str = r#"
struct Camera {
    view_projection: mat4x4<f32>,
    position: vec3<f32>,
    _padding: f32,
};

@group(0) @binding(0)
var<uniform> camera: Camera;

@group(1) @binding(0)
var icon_atlas: texture_2d<f32>;
@group(1) @binding(1)
var icon_sampler: sampler;

struct VertexInput {
    @location(0) offset: vec2<f32>,
    @location(1) position: vec3<f32>,
    @location(2) scale: f32,
    @location(3) mask: f32,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    var output: VertexOutput;
    let point = input.position + vec3<f32>(input.offset.x * input.scale, 0.0, input.offset.y * input.scale);
    output.position = camera.view_projection * vec4<f32>(point, 1.0);
    let local_uv = input.offset * 0.5 + vec2<f32>(0.5, 0.5);
    let column = input.mask - 4.0 * floor(input.mask / 4.0);
    let row = floor(input.mask / 4.0);
    output.uv = (vec2<f32>(column, row) + local_uv) * 0.25;
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let icon = textureSample(icon_atlas, icon_sampler, input.uv);
    if icon.a < 0.02 {
        discard;
    }
    return icon;
}
"#;

const TEXTURED_SHADER: &str = r#"
struct Camera {
    view_projection: mat4x4<f32>,
    position: vec3<f32>,
    _padding: f32,
};

@group(0) @binding(0)
var<uniform> camera: Camera;

@group(1) @binding(0)
var material_texture: texture_2d<f32>;
@group(1) @binding(1)
var material_sampler: sampler;
@group(1) @binding(2)
var opacity_texture: texture_2d<f32>;

struct Material {
    alpha_cutoff: f32,
    alpha_source: u32,
    _padding: vec2<u32>,
};
@group(1) @binding(3)
var<uniform> material: Material;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

// Stand-in for the client's baked lightmaps, which this viewer cannot read.
// The three terms are budgeted so a surface facing both the sun and the
// camera lands just under 1.0: any more and light-coloured stone clips to
// flat white and loses all its texture detail.
const SKY_COLOR: vec3<f32> = vec3<f32>(0.36, 0.39, 0.45);
const GROUND_COLOR: vec3<f32> = vec3<f32>(0.20, 0.18, 0.16);
const SUN_DIRECTION: vec3<f32> = vec3<f32>(0.45, 0.80, 0.40);
const SUN_COLOR: vec3<f32> = vec3<f32>(1.05, 0.98, 0.88);
const SUN_INTENSITY: f32 = 0.50;
const HEADLAMP_INTENSITY: f32 = 0.12;

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    var output: VertexOutput;
    output.position = camera.view_projection * vec4<f32>(input.position, 1.0);
    output.world_position = input.position;
    output.normal = input.normal;
    output.uv = input.uv;
    return output;
}

// Lighting has to stand in for the client's baked lightmaps, which this
// viewer has no access to. A camera headlamp alone leaves every surface
// facing away from the viewer flat black, so the shading is built from
// three cheap terms that keep detail readable from any angle:
//   * a hemisphere ambient (sky above, bounce below) that never reaches 0,
//   * a fixed world sun, so geometry keeps stable orientation cues while
//     the camera moves,
//   * a weak headlamp, which keeps caves and interiors legible.
// All of it runs in linear light: the texture is sampled through an sRGB
// view and the surface re-encodes on write.
@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let sample = textureSample(material_texture, material_sampler, input.uv);
    // Raw diffuse alpha can be specularity, not coverage. Only the resolved
    // material graph may opt into it or into a distinct opacity bitmap.
    var alpha = 1.0;
    if material.alpha_source == 1u {
        alpha = sample.a;
    } else if material.alpha_source == 2u {
        alpha = textureSample(opacity_texture, material_sampler, input.uv).a;
    }
    if alpha < material.alpha_cutoff {
        discard;
    }

    let normal = normalize(input.normal);
    let view_direction = normalize(camera.position - input.world_position);

    // Everything below uses the stored normal as-is, and every two-sided
    // term uses the magnitude of its angle.
    //
    // Flipping the normal to face the viewer (`dot(normal, view) < 0`) is
    // the obvious way to light single-sided walls and leaf cards, and it is
    // a trap: for any up-facing surface that dot changes sign exactly at
    // the camera's altitude, and the points at the camera's altitude
    // project to a perfectly straight horizontal line. The result is a
    // razor-sharp seam across the screen at eye level, with all the terrain
    // beyond it flipped to lit-from-below. The rasterizer's `front_facing`
    // is no help either: this scene's winding does not agree with its
    // normals (hence `cull_mode: None`), so it darkens the terrain wholesale.
    let hemisphere = mix(GROUND_COLOR, SKY_COLOR, normal.y * 0.5 + 0.5);
    // Two-sided wrapped diffuse: the magnitude keeps a card lit from either
    // side, and the wrap softens the terminator so a surface just past
    // grazing incidence still shows its texture instead of going black.
    let sun = max((abs(dot(normal, normalize(SUN_DIRECTION))) + 0.3) / 1.3, 0.0);
    let headlamp = HEADLAMP_INTENSITY * abs(dot(normal, view_direction));
    let light = hemisphere + SUN_COLOR * (sun * SUN_INTENSITY) + vec3<f32>(headlamp);

    return vec4<f32>(sample.rgb * light, alpha);
}
"#;

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use crate::unreal::{VisualMaterial, VisualScene, VisualTexture};

    use super::*;

    #[test]
    fn view_frustum_preserves_crossings_and_rejects_fully_outside_bounds() {
        let frustum = ViewFrustum::new(&[
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]);
        assert!(frustum.intersects([[-0.5, -0.5, 0.0], [0.5, 0.5, 1.0]]));
        // A visible box may have its centre outside the view.
        assert!(frustum.intersects([[-20.0, -0.5, 0.2], [0.1, 0.5, 0.8]]));
        for axis in 0..3 {
            let lower = if axis == 2 { 0.0 } else { -1.0 };
            let mut min = [-0.5, -0.5, 0.2];
            let mut max = [0.5, 0.5, 0.8];
            min[axis] = lower - 2.0;
            max[axis] = lower;
            assert!(
                frustum.intersects([min, max]),
                "touching lower plane {axis}"
            );
            max[axis] = lower - 0.1;
            assert!(
                !frustum.intersects([min, max]),
                "outside lower plane {axis}"
            );
            min[axis] = 1.0;
            max[axis] = 3.0;
            assert!(
                frustum.intersects([min, max]),
                "touching upper plane {axis}"
            );
            min[axis] = 1.1;
            assert!(
                !frustum.intersects([min, max]),
                "outside upper plane {axis}"
            );
        }
    }

    #[test]
    fn viewport_picking_tracks_panel_bounds_and_display_scale() {
        let logical = Viewport {
            x: 0.,
            y: 112.,
            w: 1088.,
            h: 832.,
        };
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let viewport = viewport_pixels(
                logical,
                scale,
                [(1440.0 * scale) as u32, (1000.0 * scale) as u32],
            );
            assert_eq!(
                viewport_ndc(viewport, [544. * scale, 528. * scale]),
                Some([0.0, 0.0])
            );
            assert_eq!(
                viewport_ndc(viewport, [0., 112. * scale]),
                Some([-1.0, 1.0])
            );
            assert_eq!(
                viewport_ndc(viewport, [1088. * scale, 944. * scale]),
                Some([1.0, -1.0])
            );
            assert_eq!(
                viewport_ndc(viewport, [1088. * scale + 1., 528. * scale]),
                None
            );
            assert_eq!(viewport_ndc(viewport, [100., 20.]), None);
        }
    }

    #[test]
    fn viewport_remains_valid_when_panels_exceed_a_small_surface() {
        let rect = viewport_pixels(
            Viewport {
                x: 0.,
                y: 112.,
                w: -200.,
                h: -142.,
            },
            1.5,
            [120, 90],
        );
        assert!(rect.width() >= 1.0 && rect.height() >= 1.0);
        assert!(rect.left() >= 0.0 && rect.top() >= 0.0);
        assert!(rect.right() <= 120.0 && rect.bottom() <= 90.0);
    }

    #[test]
    fn msaa_requires_matching_attachments_resolve_and_device_features() {
        let native = wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES;
        let x2 = wgpu::TextureFormatFeatureFlags::MULTISAMPLE_X2;
        let x4 = wgpu::TextureFormatFeatureFlags::MULTISAMPLE_X4;
        let resolve = wgpu::TextureFormatFeatureFlags::MULTISAMPLE_RESOLVE;
        let color = x2 | x4 | resolve;
        let depth = x2 | x4;
        let both = SampleSupport::from_flags(native, color, depth);
        assert!(both.supports(2) && both.supports(4));
        assert!(both.required_features().contains(native));
        assert!(!both.supports(8));
        for support in [
            SampleSupport::from_flags(wgpu::Features::empty(), color, depth),
            SampleSupport::from_flags(native, x4 | resolve, depth),
            SampleSupport::from_flags(native, color, x4),
        ] {
            assert!(!support.supports(2));
            assert!(support.supports(4));
            assert!(support.required_features().is_empty());
        }
        let no_resolve = SampleSupport::from_flags(native, x2 | x4, depth);
        assert!(no_resolve.supports(1));
        assert!(!no_resolve.supports(2) && !no_resolve.supports(4));
        assert_eq!(no_resolve.default_samples(), 1);
    }

    #[test]
    #[ignore = "requires a working GPU adapter"]
    fn msaa_switches_coverage_on_the_same_textured_scene() {
        let mut triangle = material_triangle([255; 4], 0.5, Default::default(), None);
        triangle.vertices[1].0.x = 0.75;
        triangle.vertices[2].0.y = 0.0;
        let camera = CameraUniform::new(
            [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
            [0.0, 1000.0, 0.0],
        );
        let (_, frames) = render_visual_frames(
            &[VisualScene {
                batches: vec![triangle],
            }],
            &[(camera, 1), (camera, 2), (camera, 4), (camera, 1)],
        )
        .expect("GPU adapter");
        // The lit interior is bright; only resolved edge pixels are intermediate.
        for (index, pixels) in frames.iter().enumerate() {
            let mut red = pixels.iter().step_by(4).copied();
            assert!(red.clone().any(|value| value > 200));
            assert!(red.clone().any(|value| value == 0));
            let partial = red.any(|value| (1..200).contains(&value));
            assert_eq!(partial, index != 0 && index + 1 != frames.len());
        }
    }

    #[test]
    #[ignore = "requires a working GPU adapter"]
    fn opaque_material_keeps_pixels_with_specular_alpha() {
        let opaque = render_textured_pixel([190, 150, 110, 255]).expect("GPU adapter");
        let specular_alpha = render_textured_pixel([190, 150, 110, 0]).expect("GPU adapter");
        assert_eq!(
            specular_alpha, opaque,
            "an opaque material must not turn its specularity mask into transparency"
        );
    }

    #[test]
    #[ignore = "requires a working GPU adapter"]
    fn textured_scene_uses_updated_camera_uniform() {
        let mut triangle = material_triangle([255; 4], 0.5, Default::default(), None);
        for (position, _, _) in &mut triangle.vertices {
            position.x = position.x * 0.25 - 0.5;
            position.y *= 0.25;
        }
        let camera = CameraUniform::new(
            [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
            [0.0, 1000.0, 0.0],
        );
        let mut shifted = camera;
        shifted.view_projection[3][0] = 1.0;
        let (side, frames) = render_visual_frames(
            &[VisualScene {
                batches: vec![triangle],
            }],
            &[(camera, DEFAULT_SAMPLES), (shifted, DEFAULT_SAMPLES)],
        )
        .expect("GPU adapter");
        let left = ((side / 2 * side + side / 4) * 4) as usize;
        let right = ((side / 2 * side + side * 3 / 4) * 4) as usize;
        assert!(frames[0][left] > 100 && frames[0][right] == 0);
        assert!(
            frames[1][left] == 0 && frames[1][right] > 100,
            "the existing scene must move the triangle after a camera uniform write"
        );
    }

    /// Renders one full-viewport, up-facing triangle through the real
    /// textured pipeline and returns the resolved frame. Exercises the WGSL,
    /// the MSAA attachments and the resolve in one shot.
    ///
    /// The triangle's world positions are its NDC positions (the view
    /// projection is identity), so `camera_position[1]` decides where the
    /// camera's eye level falls inside the frame.
    fn render_textured_frame(texel: [u8; 4], camera_position: [f32; 3]) -> Option<(u32, Vec<u8>)> {
        render_visual_frame(
            &[VisualScene {
                batches: vec![material_triangle(texel, 0.0, Default::default(), None)],
            }],
            camera_position,
        )
    }

    fn material_triangle(
        texel: [u8; 4],
        depth: f32,
        state: VisualMaterialState,
        opacity: Option<[u8; 4]>,
    ) -> VisualBatch {
        let texture = |rgba: [u8; 4]| VisualTexture {
            width: 1,
            height: 1,
            rgba: Rc::from(rgba.as_slice()),
        };
        VisualBatch {
            material: VisualMaterial {
                texture: Some(texture(texel)),
                opacity: opacity.map(texture),
                state,
            },
            vertices: [
                Vec3::new(-1.0, -1.0, depth),
                Vec3::new(3.0, -1.0, depth),
                Vec3::new(-1.0, 3.0, depth),
            ]
            .into_iter()
            .map(|position| (position, Vec3::new(0.0, 1.0, 0.0), [0.0, 0.0]))
            .collect(),
            indices: vec![0, 1, 2],
        }
    }

    fn render_visual_frame(
        scenes: &[VisualScene],
        camera_position: [f32; 3],
    ) -> Option<(u32, Vec<u8>)> {
        // Identity view projection: vertices are given directly in NDC.
        let camera = CameraUniform::new(
            [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
            camera_position,
        );
        let (side, mut frames) = render_visual_frames(scenes, &[(camera, DEFAULT_SAMPLES)])?;
        Some((side, frames.pop()?))
    }

    fn render_visual_frames(
        scenes: &[VisualScene],
        requests: &[(CameraUniform, u32)],
    ) -> Option<(u32, Vec<Vec<u8>>)> {
        const SIDE: u32 = 64;

        let instance = wgpu::Instance::default();
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))?;
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let support = SampleSupport::for_adapter(&adapter, format);
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("shading-test-device"),
                required_features: support.required_features(),
                required_limits: wgpu::Limits::default(),
            },
            None,
        ))
        .ok()?;

        let mut requests = requests
            .iter()
            .filter(|(_, count)| support.supports(*count))
            .peekable();
        let (initial_camera, samples) = *requests.peek()?;
        let camera_layout = create_camera_layout(&device);
        let camera_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::bytes_of(initial_camera),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let camera_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &camera_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: camera_buffer.as_entire_binding(),
            }],
        });

        let material_layout = create_material_texture_layout(&device);
        let mut resources = TexturedPipelineResources::new(
            &device,
            &camera_layout,
            &material_layout,
            format,
            *samples,
        );
        let mut scenes: Vec<_> = scenes
            .iter()
            .map(|scene| {
                let mut scene = TexturedScene::new(
                    &device,
                    &queue,
                    &material_layout,
                    &resources,
                    scene,
                    Vec3::new(0.0, 0.0, 0.0),
                );
                // Identity projection uses increasing Z for farther surfaces.
                scene.sort_blended([0.0, 0.0, 1.0]);
                scene
            })
            .collect();

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: SIDE,
            height: SIDE,
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        let mut targets = RenderTargets::new(&device, &config, resources.samples);
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: SIDE,
                height: SIDE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (SIDE * SIDE * 4) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        // Keep the same target, geometry and materials across MSAA changes.
        let mut frames = Vec::new();
        for (camera, count) in requests {
            if resources.samples != *count {
                resources.samples = *count;
                targets = RenderTargets::new(&device, &config, *count);
                for scene in &mut scenes {
                    scene.rebuild_pipelines(&device, &resources);
                }
            }
            queue.write_buffer(&camera_buffer, 0, bytemuck::bytes_of(camera));
            for scene in &mut scenes {
                scene.update_view(&camera.view_projection, [0.0, 0.0, 1.0]);
            }
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            {
                let mut pass = targets.begin_pass(&mut encoder, &target_view);
                for scene in &scenes {
                    scene.draw(&mut pass, &camera_bind_group);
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
                    buffer: &readback,
                    layout: wgpu::ImageDataLayout {
                        offset: 0,
                        bytes_per_row: Some(SIDE * 4),
                        rows_per_image: Some(SIDE),
                    },
                },
                wgpu::Extent3d {
                    width: SIDE,
                    height: SIDE,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit([encoder.finish()]);

            let slice = readback.slice(..);
            slice.map_async(wgpu::MapMode::Read, |_| {});
            device.poll(wgpu::Maintain::Wait);
            let data = slice.get_mapped_range();
            frames.push(data.to_vec());
            drop(data);
            readback.unmap();
        }
        Some((SIDE, frames))
    }

    /// Centre pixel of the default overhead-camera frame.
    fn render_textured_pixel(texel: [u8; 4]) -> Option<[u8; 4]> {
        render_material_pixel(texel, Default::default(), None)
    }

    fn render_material_pixel(
        texel: [u8; 4],
        state: VisualMaterialState,
        opacity: Option<[u8; 4]>,
    ) -> Option<[u8; 4]> {
        render_scene_pixel(&[VisualScene {
            batches: vec![material_triangle(texel, 0.0, state, opacity)],
        }])
    }

    fn render_scene_pixel(scenes: &[VisualScene]) -> Option<[u8; 4]> {
        let (side, pixels) = render_visual_frame(scenes, [0.0, 1000.0, 0.0])?;
        let middle = ((side / 2 * side + side / 2) * 4) as usize;
        Some([
            pixels[middle],
            pixels[middle + 1],
            pixels[middle + 2],
            pixels[middle + 3],
        ])
    }

    /// Renders a client map's textured scene offscreen and writes it to a
    /// PNG, through the same pipeline, MSAA attachments and resolve the
    /// editor uses. This is how a render artefact gets inspected without
    /// driving the GUI window.
    ///
    /// `GEODATA_EDITOR_MAP` picks the package (default `17_22_Classic`) and
    /// `GEODATA_EDITOR_CAM` ("x,y,z,yaw_deg,pitch_deg") replaces the
    /// overview shot with a specific viewpoint.
    #[test]
    #[ignore = "renders a PNG for human inspection; requires GEODATA_EDITOR_CLIENT and a GPU"]
    fn renders_client_map_to_png() {
        const WIDTH: u32 = 1280;
        const HEIGHT: u32 = 720;

        let client = std::env::var("GEODATA_EDITOR_CLIENT").expect("set GEODATA_EDITOR_CLIENT");
        let package = std::env::var("GEODATA_EDITOR_MAP").unwrap_or("17_22_Classic".into());
        let loader = PackageLoader::new(PathBuf::from(&client), 0, false);
        let source_map = loader.load_map(&package).expect("load map");
        let scene = loader
            .load_visual_scene(&package)
            .expect("load visual scene");
        let origin = map_origin(source_map.bounds);

        let instance = wgpu::Instance::default();
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
                .expect("no GPU adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("offscreen-device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
            },
            None,
        ))
        .expect("create device");

        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let samples = SampleSupport::for_adapter(&adapter, format).default_samples();
        let camera_layout = create_camera_layout(&device);

        let mut camera = Camera::for_bounds(source_map.bounds);
        // "x,y,z,yaw_deg,pitch_deg" overrides the overview shot.
        if let Ok(values) = std::env::var("GEODATA_EDITOR_CAM") {
            let parsed: Vec<f32> = values
                .split(',')
                .filter_map(|value| value.trim().parse().ok())
                .collect();
            if parsed.len() == 5 {
                camera.position = [parsed[0], parsed[1], parsed[2]];
                camera.yaw = parsed[3].to_radians();
                camera.pitch = parsed[4].to_radians();
            }
        }
        let uniform = CameraUniform::new(camera.matrix(WIDTH, HEIGHT), camera.position);
        let camera_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::bytes_of(&uniform),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let camera_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &camera_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: camera_buffer.as_entire_binding(),
            }],
        });

        let material_layout = create_material_texture_layout(&device);
        let resources = TexturedPipelineResources::new(
            &device,
            &camera_layout,
            &material_layout,
            format,
            samples,
        );
        let mut textured = TexturedScene::new(
            &device,
            &queue,
            &material_layout,
            &resources,
            &scene,
            origin,
        );
        // Keep batch isolation while exercising the same sorted, material-aware
        // drawing path as the interactive editor.
        let only = std::env::var("GEODATA_EDITOR_ONLY_BATCH")
            .ok()
            .and_then(|value| value.parse::<usize>().ok());
        let skip = std::env::var("GEODATA_EDITOR_SKIP_BATCH")
            .ok()
            .and_then(|value| value.parse::<usize>().ok());
        let visible =
            |index: usize| only.is_none_or(|wanted| wanted == index) && skip != Some(index);
        textured.opaque_order.retain(|index| visible(*index));
        textured.blended_order.retain(|(index, _)| visible(*index));
        textured.update_view(&uniform.view_projection, camera.forward());

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: WIDTH,
            height: HEIGHT,
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        let targets = RenderTargets::new(&device, &config, resources.samples);
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: WIDTH,
                height: HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (WIDTH * HEIGHT * 4) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = targets.begin_pass(&mut encoder, &target_view);
            textured.draw(&mut pass, &camera_bind_group);
        }
        encoder.copy_texture_to_buffer(
            wgpu::ImageCopyTexture {
                texture: &target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::ImageCopyBuffer {
                buffer: &readback,
                layout: wgpu::ImageDataLayout {
                    offset: 0,
                    bytes_per_row: Some(WIDTH * 4),
                    rows_per_image: Some(HEIGHT),
                },
            },
            wgpu::Extent3d {
                width: WIDTH,
                height: HEIGHT,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);

        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::Maintain::Wait);
        let pixels = slice.get_mapped_range().to_vec();

        let path = std::env::temp_dir().join(format!("geodata_editor_{package}.png"));
        let file = std::fs::File::create(&path).expect("create png");
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), WIDTH, HEIGHT);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .expect("png header")
            .write_image_data(&pixels)
            .expect("png data");
        println!(
            "camera position {:?} yaw {:.1} pitch {:.1}\nwrote {}",
            camera.position,
            camera.yaw.to_degrees(),
            camera.pitch.to_degrees(),
            path.display()
        );
    }

    #[test]
    #[ignore = "requires a working GPU adapter"]
    fn textured_surfaces_are_lit_without_clipping_to_white() {
        let Some(pixel) = render_textured_pixel([255, 255, 255, 255]) else {
            panic!("no GPU adapter available");
        };

        // A white surface facing both the sun and the camera is the
        // brightest case in the scene. It must stay short of 255: once it
        // clips, light stone loses every bit of texture detail.
        for (channel, value) in pixel[..3].iter().enumerate() {
            assert!(
                (200..255).contains(value),
                "channel {channel} rendered {value}, expected a bright but unclipped value"
            );
        }

        // Mid-grey must land clearly below the white case, otherwise the
        // lighting is washing the albedo out.
        let grey = render_textured_pixel([128, 128, 128, 255]).expect("second render");
        assert!(
            grey[0] < pixel[0] - 30,
            "mid-grey ({}) is too close to white ({})",
            grey[0],
            pixel[0]
        );
        assert!(grey[0] > 60, "mid-grey rendered too dark: {}", grey[0]);
    }

    #[test]
    #[ignore = "requires a working GPU adapter"]
    fn masked_texels_are_cut_out_instead_of_blended() {
        // Foliage cards rely on this: an almost transparent texel has to
        // leave the background untouched and write no depth.
        let pixel = render_material_pixel(
            [255, 255, 255, 25],
            VisualMaterialState {
                alpha_cutoff: Some(128),
                use_texture_alpha: true,
                ..Default::default()
            },
            None,
        )
        .expect("GPU adapter");
        assert_eq!(
            pixel[..3],
            [0, 0, 0],
            "masked texel was drawn instead of discarded"
        );
    }

    #[test]
    #[ignore = "requires a working GPU adapter"]
    fn masked_material_honors_authored_alpha_threshold_boundary() {
        let state = VisualMaterialState {
            alpha_cutoff: Some(20),
            use_texture_alpha: true,
            ..Default::default()
        };
        let below = render_material_pixel([190, 150, 110, 19], state, None).expect("GPU adapter");
        let equal = render_material_pixel([190, 150, 110, 20], state, None).expect("GPU adapter");
        let opaque = render_textured_pixel([190, 150, 110, 255]).expect("GPU adapter");
        assert_eq!(below[..3], [0, 0, 0]);
        assert_eq!(equal[..3], opaque[..3], "the authored cutoff is inclusive");

        let zero = render_material_pixel(
            [190, 150, 110, 0],
            VisualMaterialState {
                alpha_cutoff: Some(0),
                ..state
            },
            None,
        )
        .expect("GPU adapter");
        assert_eq!(
            zero[..3],
            opaque[..3],
            "AlphaRef=0 must not invent a cutoff"
        );
    }

    #[test]
    #[ignore = "requires a working GPU adapter"]
    fn separate_opacity_controls_coverage_without_replacing_diffuse_color() {
        let state = VisualMaterialState {
            alpha_cutoff: Some(20),
            ..Default::default()
        };
        let hidden = render_material_pixel([190, 150, 110, 255], state, Some([255, 255, 255, 19]))
            .expect("GPU adapter");
        let visible = render_material_pixel([190, 150, 110, 0], state, Some([0, 255, 0, 20]))
            .expect("GPU adapter");
        let opaque = render_textured_pixel([190, 150, 110, 255]).expect("GPU adapter");
        assert_eq!(hidden[..3], [0, 0, 0]);
        assert_eq!(
            visible[..3],
            opaque[..3],
            "opacity RGB must not tint diffuse"
        );
    }

    fn assert_linear_pixel(pixel: [u8; 4], expected: [f32; 3]) {
        for channel in 0..3 {
            let expected = linear_to_srgb(expected[channel]);
            assert!(
                pixel[channel].abs_diff(expected) <= 2,
                "channel {channel}: rendered {}, expected {expected} (pixel {pixel:?})",
                pixel[channel],
            );
        }
    }

    #[test]
    #[ignore = "requires a working GPU adapter"]
    fn material_blend_modes_composite_with_unreal_framebuffer_factors() {
        let source_texel = [180, 110, 60, 128];
        let background_texel = [70, 100, 160, 255];
        let source = render_textured_pixel(source_texel).expect("GPU adapter");
        let background = render_textured_pixel(background_texel).expect("GPU adapter");
        let alpha = 128.0 / 255.0;
        for blend in [
            VisualBlend::Alpha,
            VisualBlend::AlphaModulate,
            VisualBlend::Translucent,
            VisualBlend::Modulate,
            VisualBlend::Brighten,
            VisualBlend::Darken,
        ] {
            let pixel = render_scene_pixel(&[VisualScene {
                batches: vec![
                    material_triangle(
                        source_texel,
                        0.2,
                        VisualMaterialState {
                            blend,
                            use_texture_alpha: true,
                            depth_write: false,
                            ..Default::default()
                        },
                        None,
                    ),
                    material_triangle(background_texel, 0.8, Default::default(), None),
                ],
            }])
            .expect("GPU adapter");
            let expected = std::array::from_fn(|channel| {
                let src = SRGB_TO_LINEAR[source[channel] as usize];
                let dst = SRGB_TO_LINEAR[background[channel] as usize];
                match blend {
                    VisualBlend::Alpha => src * alpha + dst * (1.0 - alpha),
                    VisualBlend::AlphaModulate => src * dst + dst * (1.0 - alpha),
                    VisualBlend::Translucent => src + dst * (1.0 - src),
                    VisualBlend::Modulate => 2.0 * src * dst,
                    VisualBlend::Brighten => src + dst,
                    VisualBlend::Darken => dst * (1.0 - src),
                    VisualBlend::Opaque | VisualBlend::Invisible => unreachable!(),
                }
            });
            assert_linear_pixel(pixel, expected);
        }
    }

    #[test]
    #[ignore = "requires a working GPU adapter"]
    fn alpha_surfaces_sort_back_to_front_after_opaque_geometry() {
        let state = VisualMaterialState {
            blend: VisualBlend::Alpha,
            use_texture_alpha: true,
            depth_write: false,
            ..Default::default()
        };
        let near = material_triangle([255, 0, 0, 128], 0.2, state, None);
        let middle = material_triangle([0, 255, 0, 128], 0.5, state, None);
        let far = material_triangle([0, 0, 255, 255], 0.8, Default::default(), None);
        let pixel = render_scene_pixel(&[VisualScene {
            batches: vec![near, far, middle],
        }])
        .expect("GPU adapter");
        let white = render_textured_pixel([255, 255, 255, 255]).expect("GPU adapter");
        let alpha = 128.0 / 255.0;
        assert_linear_pixel(
            pixel,
            [
                SRGB_TO_LINEAR[white[0] as usize] * alpha,
                SRGB_TO_LINEAR[white[1] as usize] * alpha * (1.0 - alpha),
                SRGB_TO_LINEAR[white[2] as usize] * (1.0 - alpha) * (1.0 - alpha),
            ],
        );
    }

    #[test]
    #[ignore = "requires a working GPU adapter"]
    fn blended_material_depth_flags_control_later_fragments() {
        let background = || material_triangle([0, 0, 255, 255], 0.8, Default::default(), None);
        let later = || material_triangle([0, 255, 0, 255], 0.5, Default::default(), None);
        let green = render_scene_pixel(&[VisualScene {
            batches: vec![later()],
        }])
        .expect("GPU adapter");
        let state = VisualMaterialState {
            blend: VisualBlend::Alpha,
            use_texture_alpha: true,
            depth_write: false,
            ..Default::default()
        };
        let near = || material_triangle([255, 0, 0, 128], 0.2, state, None);
        let composed = render_scene_pixel(&[VisualScene {
            batches: vec![background(), near()],
        }])
        .expect("GPU adapter");
        for depth_write in [false, true] {
            let mut near = near();
            near.material.state.depth_write = depth_write;
            let pixel = render_scene_pixel(&[
                VisualScene {
                    batches: vec![background(), near],
                },
                VisualScene {
                    batches: vec![later()],
                },
            ])
            .expect("GPU adapter");
            assert_eq!(pixel, if depth_write { composed } else { green });
        }

        // Disabling depth testing must also let a blended surface behind an
        // opaque wall contribute; enabling it must leave the wall untouched.
        let wall = || material_triangle([0, 255, 0, 255], 0.1, Default::default(), None);
        let wall_pixel = render_scene_pixel(&[VisualScene {
            batches: vec![wall()],
        }])
        .expect("GPU adapter");
        for depth_test in [false, true] {
            let mut behind = near();
            behind.material.state.depth_test = depth_test;
            let pixel = render_scene_pixel(&[VisualScene {
                batches: vec![wall(), behind],
            }])
            .expect("GPU adapter");
            if depth_test {
                assert_eq!(pixel, wall_pixel);
            } else {
                let alpha = 128.0 / 255.0;
                assert_linear_pixel(
                    pixel,
                    [
                        SRGB_TO_LINEAR[composed[0] as usize],
                        SRGB_TO_LINEAR[wall_pixel[1] as usize] * (1.0 - alpha),
                        0.0,
                    ],
                );
            }
        }
    }

    #[test]
    #[ignore = "requires a working GPU adapter"]
    fn shading_has_no_seam_at_the_camera_eye_level() {
        // One flat, up-facing surface straddling the camera's altitude. Any
        // view-dependent normal flip splits it exactly at eye level, which
        // in a real map reads as a straight horizontal line across the
        // screen with all the terrain beyond it darkened.
        let Some((side, pixels)) = render_textured_frame([200, 200, 200, 255], [0.0, 0.0, 2.0])
        else {
            panic!("no GPU adapter available");
        };

        let sample = |row: u32| -> [u8; 3] {
            let offset = ((row * side + side / 2) * 4) as usize;
            [pixels[offset], pixels[offset + 1], pixels[offset + 2]]
        };
        let above = sample(side / 4); // above eye level
        let below = sample(side * 3 / 4); // below eye level

        for channel in 0..3 {
            let difference = above[channel].abs_diff(below[channel]);
            assert!(
                difference <= 4,
                "channel {channel} differs by {difference} across the camera's eye level \
                 ({} above vs {} below)",
                above[channel],
                below[channel]
            );
        }
    }
    #[test]
    #[ignore = "requires GEODATA_EDITOR_CLIENT and GEODATA_EDITOR_L2J pointing to a local client"]
    fn boots_the_client_package_of_each_map_type() {
        let root = std::env::var("GEODATA_EDITOR_CLIENT").expect("set GEODATA_EDITOR_CLIENT");
        let input = std::env::var("GEODATA_EDITOR_L2J").expect("set GEODATA_EDITOR_L2J");
        let region = editor::geodata_region(Path::new(&input)).expect("region of the geodata");
        for map_type in MapType::ALL {
            let loader = PackageLoader::new(PathBuf::from(&root), 0, false);
            let package = map_package_or_prompt(&loader, &region, map_type)
                .expect("both map flavours exist for this region");
            let source_map = loader.load_map(&package).expect("load the client package");
            assert_eq!(source_map.name, map_type.package_name(&region));
        }
    }

    #[test]
    #[ignore = "requires GEODATA_EDITOR_CLIENT pointing to a local real Lineage II client"]
    fn a_real_client_ships_regions_in_only_one_flavour() {
        // Real clients are not symmetric: this is what makes the fallback
        // necessary rather than defensive. Whichever side is missing, the
        // other one has to be the offer.
        let root = std::env::var("GEODATA_EDITOR_CLIENT").expect("set GEODATA_EDITOR_CLIENT");
        let root = PathBuf::from(root);
        let loader = PackageLoader::new(root.clone(), 0, false);

        let mut regions: Vec<String> = std::fs::read_dir(root.join("Maps"))
            .expect("read Maps")
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| {
                let name = entry.file_name().to_str()?.to_owned();
                let stem = name.strip_suffix(".unr")?;
                Some(stem.strip_suffix("_Classic").unwrap_or(stem).to_owned())
            })
            .collect();
        regions.sort();
        regions.dedup();

        let mut only_classic = 0;
        let mut only_normal = 0;
        let mut offered: Option<String> = None;
        for region in &regions {
            match map_package_availability(&loader, region, MapType::Normal) {
                PackageAvailability::OnlyOther(MapType::Classic, package) => {
                    assert_eq!(package, format!("{region}_Classic"));
                    only_classic += 1;
                }
                PackageAvailability::Selected(package) => assert_eq!(&package, region),
                other => panic!("unexpected availability for {region}: {other:?}"),
            }
            match map_package_availability(&loader, region, MapType::Classic) {
                PackageAvailability::OnlyOther(MapType::Normal, package) => {
                    assert_eq!(&package, region);
                    offered.get_or_insert(package);
                    only_normal += 1;
                }
                PackageAvailability::Selected(package) => {
                    assert_eq!(package, format!("{region}_Classic"))
                }
                other => panic!("unexpected availability for {region}: {other:?}"),
            }
        }
        println!(
            "{} regions: {only_classic} only classic, {only_normal} only normal",
            regions.len()
        );
        assert!(
            only_classic + only_normal > 0,
            "expected at least one region shipped in a single flavour"
        );

        // Accepting the offer has to lead somewhere: the package that was
        // proposed must parse, not merely exist on disk.
        let offered = offered.expect("a region shipped only under the normal name");
        let source_map = loader
            .load_map(&offered)
            .expect("the offered package must load");
        assert_eq!(source_map.name, offered);
    }

    #[test]
    fn a_missing_map_flavour_falls_back_to_the_one_the_client_ships() {
        // A classic client names the region `25_25_Classic`, a normal one
        // `25_25`. This client only ships the normal name.
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock is after the epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("geodata-editor-flavour-{nonce}"));
        std::fs::create_dir_all(root.join("Maps")).expect("create fake client");
        std::fs::write(root.join("Maps").join("25_25.unr"), b"not a real package")
            .expect("create fake package");
        let loader = PackageLoader::new(root.clone(), 0, false);

        assert_eq!(
            map_package_availability(&loader, "25_25", MapType::Classic),
            PackageAvailability::OnlyOther(MapType::Normal, "25_25".into()),
            "the classic name is absent, so the normal one must be offered"
        );
        assert_eq!(
            map_package_availability(&loader, "25_25", MapType::Normal),
            PackageAvailability::Selected("25_25".into()),
            "the selected flavour exists and must be used as is"
        );
        assert_eq!(
            map_package_availability(&loader, "26_26", MapType::Classic),
            PackageAvailability::Neither
        );

        // And the reverse direction, on a client that only ships classic.
        std::fs::rename(
            root.join("Maps").join("25_25.unr"),
            root.join("Maps").join("30_30_Classic.unr"),
        )
        .expect("rename fake package");
        assert_eq!(
            map_package_availability(&loader, "30_30", MapType::Normal),
            PackageAvailability::OnlyOther(MapType::Classic, "30_30_Classic".into())
        );

        // The prompt the UI shows carries both names and the flavour to
        // switch to, so accepting it can load without asking again.
        let pending = map_package_or_prompt(&loader, "30_30", MapType::Normal)
            .expect_err("the normal name is absent")
            .expect("the classic name exists, so a prompt is expected");
        assert_eq!(pending.missing, "30_30");
        assert_eq!(pending.available, "30_30_Classic");
        assert_eq!(pending.available_type, MapType::Classic);
        assert_eq!(
            pending.question(),
            "O mapa 30_30 não existe, mas o 30_30_Classic existe. Quer usar ele?"
        );
        assert_eq!(
            map_package_or_prompt(&loader, "26_26", MapType::Classic).expect_err("absent"),
            None,
            "neither flavour exists, so there is nothing to offer"
        );

        // What the "Usar ..." button does: switch the map type, then reopen.
        // The second pass must resolve straight to a package.
        assert_eq!(
            map_package_or_prompt(&loader, "30_30", pending.available_type),
            Ok("30_30_Classic".into()),
            "accepting the offer has to load instead of asking again"
        );

        std::fs::remove_dir_all(&root).expect("remove fake client");
    }

    #[test]
    fn editor_cells_and_selection_use_high_visibility_colours() {
        let open = Layer {
            height: 0,
            nswe: Layer::OPEN,
        };
        assert_eq!(editor_cell_color(open, false), [0, 205, 230, 165]);
        assert_eq!(
            editor_cell_color(Layer { height: 0, nswe: 0 }, false),
            [235, 45, 45, 230]
        );
        assert_eq!(editor_cell_color(open, true), [255, 235, 0, 255]);
        assert_eq!(
            editor_cell_color(Layer { height: 0, nswe: 0 }, true),
            [255, 235, 0, 255]
        );
    }

    #[test]
    fn inspector_coordinates_masks_and_missing_layers_never_edit_a_previous_target() {
        let mut session = EditorSession::new(
            Document::blank(),
            true,
            EditorUi {
                selection_hidden: true,
                brush_width: 1,
                brush_height: 1,
                ..Default::default()
            },
        );
        session.number(Number::BrushWidth, 300);
        session.number(Number::BrushHeight, 0);
        assert_eq!((session.ui.brush_width, session.ui.brush_height), (256, 1));
        session.number(Number::X, 2500);
        session.number(Number::Y, -9);
        let point = LayerAddress::new(2047, 0, 0);
        assert_eq!(session.ui.selected, point);
        for mask in 0..=15 {
            session.apply(EditorAction::ApplyPreset(mask));
            assert_eq!(session.document.cell(point).unwrap().nswe, mask);
        }
        session.number(Number::CellHeight, 20000);
        assert_eq!(
            session.document.cell(point).unwrap().height,
            l2j::MAX_EDITABLE_HEIGHT
        );
        session.number(Number::CellHeight, -20000);
        assert_eq!(
            session.document.cell(point).unwrap().height,
            l2j::MIN_EDITABLE_HEIGHT
        );
        session.select_current_block_cells();
        assert_eq!(editor_active_selection_count(&session.ui), 64);
        session.number(Number::X, 20);
        assert_eq!(editor_active_selection_count(&session.ui), 1);
        session.number(Number::CellHeight, 81);
        assert_eq!(
            session
                .document
                .cell(LayerAddress::new(20, 0, 0))
                .unwrap()
                .height,
            80
        );
        session.max_layer_count = 2;
        session.number(Number::Layer, 1);
        assert!(session.ui.selection_hidden);
        session.apply(EditorAction::SetHeight(128));
        session.apply(EditorAction::ApplyPreset(0));
        assert_eq!(
            session.document.cell(LayerAddress::new(20, 0, 0)),
            Some(Layer {
                height: 80,
                nswe: 15
            })
        );
        assert_eq!(
            session.document.cell(point).unwrap().height,
            l2j::MIN_EDITABLE_HEIGHT
        );
    }

    #[test]
    fn project_error_survives_edits_and_only_marks_its_own_field() {
        let mut session = EditorSession::new(Document::blank(), true, EditorUi::default());
        session.project_failed(ProjectPicker::Client, "Maps/22_22.unr ausente".into());
        session.number(Number::Y, 58);
        assert_eq!(
            session.field_error(ProjectPicker::Client),
            Some("Maps/22_22.unr ausente")
        );
        assert_eq!(session.field_error(ProjectPicker::Geodata), None);
        assert!(session.begin_picker(ProjectPicker::Client));
        session.finish_picker(None);
        assert!(session.field_error(ProjectPicker::Client).is_some());
        assert!(session.begin_picker(ProjectPicker::Client));
        session.finish_picker(Some(PathBuf::from("another-client")));
        assert_eq!(session.field_error(ProjectPicker::Client), None);
    }

    #[test]
    fn session_selects_an_inclusive_rectangle_and_cancels_a_chord_in_both_orders() {
        let mut session = EditorSession::new(
            Document::blank(),
            true,
            EditorUi {
                selection_hidden: true,
                brush_width: 1,
                brush_height: 1,
                ..Default::default()
            },
        );
        let start = LayerAddress::new(20, 40, 0);
        let end = LayerAddress::new(21, 42, 0);
        session.begin_selection(Some(start), true, false);
        session.finish_selection(Some(end));
        assert_eq!(session.ui.selection.len(), 6);
        assert!(session.ui.selection.contains(&start));
        assert!(session.ui.selection.contains(&end));
        for right_first in [false, true] {
            let mut input = CameraInput::default();
            if right_first {
                input.set_button(&mut session, true, true);
            }
            input.set_button(&mut session, false, true);
            if !input.uses_left_for_vertical_navigation() {
                session.begin_selection(Some(start), true, false);
            }
            if !right_first {
                input.set_button(&mut session, true, true);
            }
            input.set_button(&mut session, right_first, false);
            input.set_button(&mut session, !right_first, false);
            session.finish_selection(Some(LayerAddress::new(24, 44, 0)));
            assert_eq!(session.ui.selection.len(), 6);
            assert_eq!(session.ui.selected, end);
        }
    }

    #[test]
    fn opening_keeps_the_form_on_cancel_and_requires_a_real_geodata_name() {
        let mut session = EditorSession::new(
            Document::blank(),
            false,
            EditorUi {
                open_path: "22_22.l2j".into(),
                client_root: "Client".into(),
                ..Default::default()
            },
        );
        assert!(session.begin_picker(ProjectPicker::Geodata));
        assert!(!session.begin_picker(ProjectPicker::Client));
        session.finish_picker(None);
        assert_eq!(session.ui.open_path, "22_22.l2j");
        assert_eq!(session.ui.client_root, "Client");
        for (file, expected) in [
            ("22_22.l2g", true),
            ("22_22_conv.dat", true),
            ("22_22.L2J", true),
            ("22_22.dat", false),
            ("22_22_conv.txt", false),
            ("bad_name.l2j", false),
        ] {
            assert!(session.begin_picker(ProjectPicker::Geodata));
            session.finish_picker(Some(PathBuf::from(file)));
            assert_eq!(
                session.map_package().as_deref(),
                expected.then_some("22_22_Classic")
            );
        }
        session.ui.pending_flavour = Some(PendingFlavour {
            missing: "22_22_Classic".into(),
            available: "22_22".into(),
            available_type: MapType::Normal,
        });
        assert!(!session.begin_picker(ProjectPicker::Client));
        assert!(!session.resolve_flavour(false));
        assert_eq!(session.ui.map_type, MapType::Classic);
        session.ui.pending_flavour = Some(PendingFlavour {
            missing: "22_22_Classic".into(),
            available: "22_22".into(),
            available_type: MapType::Normal,
        });
        assert!(session.resolve_flavour(true));
        assert_eq!(session.ui.map_type, MapType::Normal);
        assert!(session.ui.pending_flavour.is_none());
    }

    #[test]
    fn session_tracks_the_saved_revision_without_replacing_the_restore_base() {
        let dir = std::env::temp_dir().join(format!("geodata-session-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("22_22.l2j");
        let original = Document::blank().to_bytes().unwrap();
        std::fs::write(&path, &original).unwrap();
        let mut session = EditorSession::new(
            Document::open(&path).unwrap(),
            true,
            EditorUi {
                open_path: dir.join("other.l2j").display().to_string(),
                brush_width: 1,
                brush_height: 1,
                selection_hidden: true,
                ..Default::default()
            },
        );
        let cell = LayerAddress::new(4, 5, 0);
        session.apply(EditorAction::ApplyPreset(0));
        assert_eq!(session.document.cell(cell).unwrap().nswe, 15);
        session.select_brush_area(cell);
        session.apply(EditorAction::ApplyPreset(3));
        assert!(session.document.has_unsaved_changes());
        session.apply(EditorAction::Save);
        assert_eq!(Document::open(&path).unwrap().cell(cell).unwrap().nswe, 3);
        assert!(!dir.join("other.l2j").exists());
        assert!(!session.document.has_unsaved_changes());
        assert_eq!(session.document.changed_blocks(), 1);
        session.apply(EditorAction::Undo);
        assert!(session.document.has_unsaved_changes());
        assert_eq!(session.document.cell(cell).unwrap().nswe, 15);
        session.apply(EditorAction::Redo);
        assert!(!session.document.has_unsaved_changes());
        session.apply(EditorAction::RestoreBlock);
        assert_eq!(session.document.to_bytes().unwrap(), original);
        assert!(session.document.has_unsaved_changes());
        session.apply(EditorAction::Undo);
        session.apply(EditorAction::Undo);
        session.apply(EditorAction::ApplyPreset(1));
        assert!(session.document.has_unsaved_changes());
        std::fs::remove_dir_all(dir).unwrap();
        session.apply(EditorAction::Save);
        assert!(session.ui.status.contains("Falha ao salvar"));
        assert!(session.document.has_unsaved_changes());
    }

    #[test]
    fn rectangular_brush_selects_exact_configured_area_around_click() {
        let document = Document::blank();
        let center = LayerAddress::new(100, 200, 0);

        assert_eq!(centered_axis_bounds(center.x, 10), (95, 105));
        assert_eq!(centered_axis_bounds(center.y, 4), (198, 202));

        let selection = brush_area_selection(&document, center, 10, 4, BrushAnchor::Center, false);
        assert_eq!(selection.len(), 40);
        assert!(
            selection
                .iter()
                .all(|cell| { (95..105).contains(&cell.x) && (198..202).contains(&cell.y) })
        );

        assert_eq!(centered_axis_bounds(0, 10), (0, 10));
        assert_eq!(centered_axis_bounds(2047, 4), (2044, 2048));
    }

    #[test]
    fn directional_brush_uses_clicked_cell_as_requested_pointer() {
        let document = Document::blank();
        let pointer = LayerAddress::new(100, 200, 0);

        let from_left = brush_area_selection(&document, pointer, 20, 10, BrushAnchor::Left, false);
        assert_eq!(from_left.len(), 200);
        assert!(
            from_left
                .iter()
                .all(|cell| { (100..120).contains(&cell.x) && (191..201).contains(&cell.y) })
        );

        let from_right =
            brush_area_selection(&document, pointer, 20, 10, BrushAnchor::Right, false);
        assert_eq!(from_right.len(), 200);
        assert!(
            from_right
                .iter()
                .all(|cell| { (81..101).contains(&cell.x) && (191..201).contains(&cell.y) })
        );
    }

    #[test]
    fn simple_selection_colours_the_whole_authored_block() {
        let mut document = Document::blank();
        let address = LayerAddress::new(13, 22, 0);
        let lookup = EditorSelectionLookup::new(&document, &[address]);

        assert!(lookup.contains_simple_block(1, 2));
        assert!(!lookup.contains_cell(13, 22, 0));

        document.convert_simple_to_complex(1, 2).unwrap();
        let lookup = EditorSelectionLookup::new(&document, &[address]);

        assert!(!lookup.contains_simple_block(1, 2));
        assert!(lookup.contains_cell(13, 22, 0));
    }
    #[test]
    fn fully_open_filter_hides_only_blocks_without_restrictions() {
        let mut document = Document::blank();
        assert!(block_is_fully_open(&document, 0, 0));

        document.force_set_nswe([LayerAddress::new(0, 0, 0)], 0, "bloquear");

        assert!(!block_is_fully_open(&document, 0, 0));
        assert!(block_is_fully_open(&document, 1, 0));
    }

    #[test]
    fn hidden_fully_open_blocks_cannot_be_picked() {
        let document = Document::blank();
        let bounds = Box3::new(
            Vec3::new(0.0, -100.0, 0.0),
            Vec3::new(32_768.0, 100.0, 32_768.0),
        );

        assert_eq!(
            pick_l2j_ray(
                &document,
                bounds,
                [8.0, 50.0, 8.0],
                [0.0, -1.0, 0.0],
                None,
                false,
            ),
            Some(LayerAddress::new(0, 0, 0))
        );
        assert_eq!(
            pick_l2j_ray(
                &document,
                bounds,
                [8.0, 50.0, 8.0],
                [0.0, -1.0, 0.0],
                None,
                true,
            ),
            None
        );
    }

    #[test]
    fn hidden_filter_skips_open_cells_inside_mixed_blocks() {
        let mut document = Document::blank();
        document.force_set_nswe([LayerAddress::new(0, 0, 0)], 0, "bloquear");
        let bounds = Box3::new(
            Vec3::new(0.0, -100.0, 0.0),
            Vec3::new(32_768.0, 100.0, 32_768.0),
        );

        assert_eq!(
            pick_l2j_ray(
                &document,
                bounds,
                [8.0, 50.0, 8.0],
                [0.0, -1.0, 0.0],
                None,
                true,
            ),
            Some(LayerAddress::new(0, 0, 0))
        );
        assert_eq!(
            pick_l2j_ray(
                &document,
                bounds,
                [24.0, 50.0, 8.0],
                [0.0, -1.0, 0.0],
                None,
                true,
            ),
            None
        );
    }

    #[test]
    fn nswe_icon_atlas_contains_all_sixteen_status_glyphs() {
        let atlas = nswe_icon_atlas();
        assert_eq!(atlas.len(), 1024 * 1024 * 4);
        for mask in 0..16_usize {
            let origin_x = (mask % 4) * 256;
            let origin_y = (mask / 4) * 256;
            let contains_opaque_pixel = (0..256).any(|row| {
                (0..256)
                    .any(|column| atlas[((origin_y + row) * 1024 + origin_x + column) * 4 + 3] > 0)
            });
            assert!(contains_opaque_pixel, "mask {mask} has no visible glyph");
        }
    }

    #[test]
    fn ray_grid_interval_clips_a_view_ray_to_the_map() {
        let bounds = Box3::new(
            Vec3::new(100.0, -100.0, 200.0),
            Vec3::new(200.0, 100.0, 300.0),
        );
        let (enter, exit) = ray_grid_interval([50.0, 40.0, 250.0], [1.0, -1.0, 0.0], bounds)
            .expect("the ray crosses the map");

        assert!((enter - 50.0).abs() < f32::EPSILON);
        assert!((exit - 150.0).abs() < f32::EPSILON);
    }

    #[test]
    fn ray_grid_interval_rejects_a_parallel_ray_outside_the_map() {
        let bounds = Box3::new(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 100.0));
        assert!(ray_grid_interval([20.0, 0.0, 120.0], [1.0, -1.0, 0.0], bounds).is_none());
    }

    #[test]
    fn l2j_pick_hits_the_real_step_instead_of_a_guessed_height() {
        // The first block is complex.  Its cell (3, 0) is a high step; every
        // other cell and every later block is a flat simple cell at height 0.
        let mut bytes = Vec::with_capacity(crate::l2j::BLOCK_COUNT * 3 + 126);
        bytes.push(1);
        for column in 0..64 {
            let height = if column == 3 * 8 { 160_i16 } else { 0 };
            bytes.extend_from_slice(&((height << 1) | 15).to_le_bytes());
        }
        for _ in 1..crate::l2j::BLOCK_COUNT {
            bytes.push(0);
            bytes.extend_from_slice(&0_i16.to_le_bytes());
        }
        let document = Document::from_bytes(bytes).expect("synthetic L2J is valid");
        let bounds = Box3::new(
            Vec3::new(0.0, -100.0, 0.0),
            Vec3::new(32_768.0, 1_000.0, 32_768.0),
        );

        // At y=160 this ray reaches x=48, exactly inside geo cell (3, 0).
        // A height=0 first-pass estimate would instead jump to x=208.
        assert_eq!(
            pick_l2j_ray(
                &document,
                bounds,
                [8.0, 200.0, 8.0],
                [1.0, -1.0, 0.0],
                None,
                false,
            ),
            Some(LayerAddress::new(3, 0, 0))
        );
    }

    #[test]
    fn editing_a_floor_tracks_its_index_across_reordering_and_history() {
        let mut session = EditorSession::new(two_floors(), true, EditorUi::default());
        session.number(Number::Layer, 1);
        session.number(Number::CellHeight, -64);
        assert_eq!(session.ui.selected.layer, 0);
        session.apply(EditorAction::Undo);
        assert_eq!(session.ui.selected.layer, 1);
        session.apply(EditorAction::Redo);
        session.apply(EditorAction::ApplyPreset(3));
        assert_eq!(
            session.document.cell(LayerAddress::new(0, 0, 0)).unwrap(),
            Layer {
                height: -64,
                nswe: 3
            }
        );
        assert_eq!(
            session.document.cell(LayerAddress::new(0, 0, 1)).unwrap(),
            Layer {
                height: 0,
                nswe: 15
            }
        );
    }

    fn two_floors() -> Document {
        let mut bytes = Vec::with_capacity(crate::l2j::BLOCK_COUNT * 3 + 130);
        bytes.push(2);
        for column in 0..64 {
            if column == 0 {
                bytes.push(2);
                bytes.extend_from_slice(&15_i16.to_le_bytes());
                bytes.extend_from_slice(&((100_i16 << 1) | 15).to_le_bytes());
            } else {
                bytes.push(1);
                bytes.extend_from_slice(&15_i16.to_le_bytes());
            }
        }
        for _ in 1..crate::l2j::BLOCK_COUNT {
            bytes.push(0);
            bytes.extend_from_slice(&0_i16.to_le_bytes());
        }
        Document::from_bytes(bytes).expect("synthetic multilayer L2J is valid")
    }

    #[test]
    fn l2j_pick_selects_the_frontmost_multilayer_surface() {
        let document = two_floors();
        let bounds = Box3::new(
            Vec3::new(0.0, -100.0, 0.0),
            Vec3::new(32_768.0, 1_000.0, 32_768.0),
        );

        assert_eq!(
            pick_l2j_ray(
                &document,
                bounds,
                [8.0, 200.0, 8.0],
                [0.0, -1.0, 0.0],
                None,
                false,
            ),
            Some(LayerAddress::new(0, 0, 1))
        );
        assert_eq!(
            pick_l2j_ray(
                &document,
                bounds,
                [8.0, 200.0, 8.0],
                [0.0, -1.0, 0.0],
                Some(0),
                false,
            ),
            Some(LayerAddress::new(0, 0, 0))
        );
    }

    #[test]
    fn ctrl_line_selection_includes_every_cell_between_two_endpoints() {
        let cells = rasterized_line(LayerAddress::new(1, 9, 0), LayerAddress::new(10, 9, 0));
        assert_eq!(cells.len(), 10);
        assert_eq!(cells.first(), Some(&(1, 9)));
        assert_eq!(cells.last(), Some(&(10, 9)));
        assert!(
            cells
                .iter()
                .enumerate()
                .all(|(index, cell)| *cell == (index + 1, 9))
        );
    }

    #[test]
    fn simple_block_expands_to_its_sixty_four_editable_cells() {
        let document = Document::blank();
        let cells = block_layer_selection(&document, 12, 34, 0);

        assert_eq!(cells.len(), 64);
        assert_eq!(cells.first(), Some(&LayerAddress::new(96, 272, 0)));
        assert_eq!(cells.last(), Some(&LayerAddress::new(103, 279, 0)));
        assert!(
            cells
                .iter()
                .all(|address| document.cell(*address).is_some())
        );
        assert!(block_layer_selection(&document, 12, 34, 1).is_empty());
    }

    #[test]
    fn ctrl_flexible_selection_follows_a_curved_partial_strip() {
        // The only partial cells in the first complex block form an L-shaped
        // strip. A direct range would cut through open cells, while the
        // flexible Ctrl selection must stay on the authored orange strip.
        let curved_strip = [(0, 0), (1, 0), (2, 0), (2, 1), (2, 2), (3, 2)];
        let mut bytes = Vec::with_capacity(crate::l2j::BLOCK_COUNT * 3 + 126);
        bytes.push(1);
        for local_x in 0..8 {
            for local_y in 0..8 {
                let mask = curved_strip
                    .contains(&(local_x, local_y))
                    .then_some(1_i16)
                    .unwrap_or(15);
                bytes.extend_from_slice(&mask.to_le_bytes());
            }
        }
        for _ in 1..crate::l2j::BLOCK_COUNT {
            bytes.push(0);
            bytes.extend_from_slice(&0_i16.to_le_bytes());
        }
        let document = Document::from_bytes(bytes).expect("synthetic curved L2J is valid");

        let route = flexible_line_selection(
            &document,
            LayerAddress::new(0, 0, 0),
            LayerAddress::new(3, 2, 0),
        )
        .expect("the connected partial strip should be selected");
        let route_cells = route
            .into_iter()
            .map(|address| (address.x, address.y))
            .collect::<Vec<_>>();
        assert_eq!(route_cells, curved_strip);
    }

    #[test]
    fn look_at_keeps_the_camera_origin_finite() {
        let matrix = look_at_rh([0.0, 10.0, 10.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        assert!(matrix.into_iter().flatten().all(f32::is_finite));
    }

    #[test]
    fn textured_vertices_share_the_collision_mesh_space() {
        // A geodata region sits at absolute Lineage II coordinates, so the
        // preview rebases every mesh onto `map_origin`. A textured batch
        // left in absolute space renders tens of thousands of units away
        // from the collision geometry and geodata cells it overlays.
        let bounds = Box3::new(
            Vec3::new(-98_304.0, -3_205.0, 131_072.0),
            Vec3::new(-65_536.0, 1_773.0, 163_840.0),
        );
        let origin = map_origin(bounds);
        let corner = Vec3::new(-98_304.0, -3_205.0, 131_072.0);
        let batch = VisualBatch {
            material: Default::default(),
            vertices: vec![(corner, Vec3::new(0.0, 1.0, 0.0), [0.25, 0.75])],
            indices: vec![0],
        };

        let textured = textured_batch_vertices(&batch, origin);
        let collision = source_collision_mesh(
            &[Triangle {
                a: corner,
                b: corner,
                c: corner,
            }],
            origin,
            [1.0; 4],
        );

        assert_eq!(textured.len(), 1);
        assert_eq!(textured[0].position, collision.vertices[0].position);
        assert_eq!(textured[0].uv, [0.25, 0.75]);
    }

    #[test]
    fn mip_downsampling_averages_in_linear_light() {
        // A black/white checkerboard is half the light, and half the light
        // is sRGB ~188, not the byte midpoint 128. Averaging the encoded
        // bytes is what made distant tiled surfaces read as dark smears.
        let checkerboard = [
            0, 0, 0, 255, 255, 255, 255, 255, // row 0: black, white
            255, 255, 255, 255, 0, 0, 0, 255, // row 1: white, black
        ];

        let (width, height, mip) = downsample_rgba(2, 2, &checkerboard);

        assert_eq!((width, height), (1, 1));
        assert_eq!(mip[3], 255, "opaque texels must stay opaque");
        for channel in 0..3 {
            assert!(
                (180..=190).contains(&mip[channel]),
                "channel {channel} averaged to {} in gamma space, expected ~182 (50% linear)",
                mip[channel]
            );
        }
    }

    #[test]
    fn srgb_round_trip_preserves_every_channel_value() {
        // The mip chain rides on this pair being each other's inverse; a
        // drift here would tint every generated level.
        for value in 0..=255_u8 {
            let round_tripped = linear_to_srgb(SRGB_TO_LINEAR[value as usize]);
            assert_eq!(round_tripped, value, "sRGB round trip drifted at {value}");
        }
    }

    #[test]
    fn forward_movement_follows_camera_pitch() {
        let mut input = CameraInput::default();
        input.pressed.insert(KeyCode::KeyW);
        let mut camera = Camera {
            position: [0.0, 0.0, 0.0],
            yaw: 0.0,
            pitch: std::f32::consts::FRAC_PI_4,
            speed: 100.0,
        };

        input.update_camera(&mut camera, 0.5);

        assert!(camera.position[0] > 0.0);
        assert!(camera.position[1] > 0.0);
        assert_eq!(camera.position[2], 0.0);
    }

    #[test]
    fn shift_restores_the_original_keyboard_speed() {
        let mut slow_input = CameraInput::default();
        slow_input.pressed.insert(KeyCode::KeyW);
        let mut slow_camera = Camera {
            position: [0.0, 0.0, 0.0],
            yaw: 0.0,
            pitch: 0.0,
            speed: 100.0,
        };
        slow_input.update_camera(&mut slow_camera, 1.0);

        let mut fast_input = CameraInput::default();
        fast_input.pressed.insert(KeyCode::KeyW);
        fast_input.pressed.insert(KeyCode::Shift);
        let mut fast_camera = Camera {
            position: [0.0, 0.0, 0.0],
            yaw: 0.0,
            pitch: 0.0,
            speed: 100.0,
        };
        fast_input.update_camera(&mut fast_camera, 1.0);

        assert_eq!(slow_camera.position[0], 8.0);
        assert_eq!(fast_camera.position[0], 100.0);
    }

    #[test]
    fn camera_location_reverses_the_preview_transform() {
        let bounds = Box3::new(
            Vec3::new(100.0, -30.0, 200.0),
            Vec3::new(300.0, 70.0, 500.0),
        );

        assert_eq!(camera_location(bounds, [5.0, 6.0, 7.0]), [205, 357, 26]);
    }

    #[test]
    fn raw_mouse_delta_rotates_at_the_current_sensitivity() {
        let mut camera = Camera {
            position: [0.0, 0.0, 0.0],
            yaw: 0.0,
            pitch: 0.0,
            speed: 1.0,
        };

        rotate_camera(&mut camera, 100.0, -50.0);

        assert!((camera.yaw - 0.2).abs() < f32::EPSILON);
        assert!((camera.pitch - 0.1).abs() < f32::EPSILON);
    }
    #[test]
    fn dual_mouse_drag_moves_vertically_without_rotating() {
        let input = CameraInput {
            left_pressed: true,
            right_pressed: true,
            ..Default::default()
        };
        let mut camera = Camera {
            position: [0.0, 25.0, 0.0],
            yaw: 0.4,
            pitch: -0.3,
            speed: 100.0,
        };

        input.apply_mouse_motion(&mut camera, 80.0, -50.0);

        assert_eq!(camera.position[1], 31.0);
        assert_eq!(camera.yaw, 0.4);
        assert_eq!(camera.pitch, -0.3);
    }

    #[test]
    fn right_mouse_drag_turns_toward_the_horizontal_mouse_motion() {
        let input = CameraInput {
            right_pressed: true,
            ..Default::default()
        };
        // Looking down -Z, screen right is +X.
        let start = Camera {
            position: [0.0, 25.0, 0.0],
            yaw: -std::f32::consts::FRAC_PI_2,
            pitch: -0.3,
            speed: 100.0,
        };

        for dx in [100.0, -100.0] {
            let mut camera = start;
            input.apply_mouse_motion(&mut camera, dx, 0.0);

            assert_eq!(camera.forward()[0].signum(), dx.signum() as f32);
            assert_eq!(camera.position, start.position);
            assert_eq!(camera.pitch, start.pitch);
        }
    }
}
