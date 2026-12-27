//! Unlit base color, material graphs, visibility, transparency and independent scenery.
use super::{
    AddressMode, ComputeBatch, LodChain, Mat4, Mesh, NativeContext, NativeError, NativeSubmission,
    NativeTexture, Renderer3D, SceneFrame, SceneStats, Vertex, View, graphics, invalid,
};
use crate::{NativeShaderBatch, ShaderTextureFormat};
use std::rc::Rc;
/// The first material-table row is reserved for scene uniforms.
pub const MAX_MATERIALS: usize = 16_383;

#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(in crate::native) mod virtual_geometry;
mod warmup;
pub use warmup::MaterialPipeline;
mod atlas;
mod effects;
pub use effects::{Effects, FogQuality};
mod blocks;
mod page;
pub use blocks::BlockFormat;
pub(super) mod sky;
pub use sky::{Atmosphere, CloudLayer};

pub(in crate::native) mod ocean;
pub use ocean::{Bank, Coast, Ocean, Wake, WaterContact, WaterReadings, WaterSample};
pub(super) mod indirect;
/// Background and simulation only. Neither changes mesh colors.
#[derive(Clone, Copy)]
pub struct Scenery {
    pub atmosphere: Option<Atmosphere>,
    pub sky_direction: glam::Vec3,
    pub sky_color: glam::Vec3,
    pub ocean: Ocean,
}
impl Default for Scenery {
    fn default() -> Self {
        Self {
            atmosphere: None,
            sky_direction: glam::Vec3::Y,
            sky_color: glam::Vec3::splat(5.),
            ocean: Ocean::default(),
        }
    }
}
pub(super) fn camera_rays(header: &mut Row, camera: glam::Mat4) {
    let inverse = glam::Mat3::from_cols(
        camera.row(0).truncate(),
        camera.row(1).truncate(),
        camera.row(3).truncate(),
    )
    .transpose()
    .inverse();
    for (row, axis) in
        header[98..101]
            .iter_mut()
            .zip([inverse.x_axis, inverse.y_axis, inverse.z_axis])
    {
        *row = axis.extend(0.).to_array();
    }
}
mod geometry;
pub mod graph;
mod material;
pub mod plugins;
pub(super) mod rays;
pub use super::sampling::scene::{PathEntry, RayGeometry, TlasMode, TlasPolicy};
pub use rays::{
    EyeAdaptation, ProgressiveReference, RayDisplay, RayLightingRate, RayMetering, RaySettings,
    RayToneMap, RayView, ReconstructionPixel, ReferenceEvent, ReferencePixel, ReferencePreview,
    ReferenceReplay,
};
mod transparency;
pub use atlas::{Atlas, AtlasImage, PointPathProgram, PointPathShader, reduce_rgba8};
pub const MAX_BLOCK_PAGES: usize = graphics::BLOCK_SLOTS;
pub use geometry::Attributes;
pub(super) use geometry::pack_vertices;
pub use material::{
    DominantBounce, Map, Material, Minification, MotionBlock, RayVisibility, RtxptGuides, Slot,
    Workflow,
};
use material::{Row, WIDTH};
pub(super) const MATERIAL_HEADER: usize = material::GRAPH_OFFSET;
pub(super) const EMISSION_ROW: usize = 2;

pub struct Instance<'a> {
    /// Unique and stable within this viewport across frames. Used for reconstruction and motion blur.
    pub motion_id: u64,
    pub geometry: &'a LodChain<'a>,
    pub model: Mat4,
    pub material: usize,
}
pub struct Scene<'a> {
    pub atlas: &'a Atlas,
    pub materials: &'a [Material],
    pub instances: &'a [Instance<'a>],
    pub msaa: super::Msaa,
    pub max_error_pixels: f32,
    /// Nearest alpha layers retained per pixel. Opaque depth is independent.
    pub max_transparent_layers: u8,
}
pub(super) struct Targets {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    visible: Option<NativeTexture>,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    stream_programs: virtual_geometry::streamed::Programs,
    program: graphics::Program,
    size: [u32; 2],
    single: Rc<graphics::Surface>,
    warp: Option<(Rc<graphics::Surface>, NativeTexture)>,
    multisample: Option<(u32, Rc<graphics::Surface>)>,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    exact: virtual_geometry::streamed::Leases,
    depth: Option<NativeTexture>,
    transparent: Option<transparency::Layers>,
    effects: Option<effects::Filters>,
}
fn surface(
    ctx: &NativeContext,
    size: [u32; 2],
    samples: u32,
    program: graphics::Program,
) -> Result<Rc<graphics::Surface>, NativeError> {
    ctx.adapter
        .graphics_surface(
            graphics::SurfaceKey {
                size,
                blend: false,
                hdr: false,
                samples,
                program,
            },
            &ctx.pipelines,
        )
        .map(Rc::new)
        .map_err(NativeError::Recording)
}
impl Targets {
    pub(super) fn reset_motion(&mut self) {
        if let Some(e) = &mut self.effects {
            e.reset_motion();
        }
    }
    fn new(
        ctx: &NativeContext,
        size: [u32; 2],
        program: graphics::Program,
    ) -> Result<Self, NativeError> {
        Ok(Self {
            size,
            warp: None,
            program,
            single: surface(ctx, size, 1, program)?,
            multisample: None,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            visible: None,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            stream_programs: virtual_geometry::streamed::Programs::default(),
            depth: None,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            exact: virtual_geometry::streamed::Leases::default(),
            transparent: None,
            effects: None,
        })
    }
    fn prepare(
        &mut self,
        ctx: &NativeContext,
        needed: bool,
        samples: u32,
    ) -> Result<(), NativeError> {
        let slot = &mut self.depth;
        if !needed {
            *slot = None;
        } else if slot.is_none() {
            *slot = Some(ctx.create_texture(self.size[0], self.size[1])?);
        }
        if samples == 1 {
            self.multisample = None;
        } else if self.multisample.as_ref().is_none_or(|(n, _)| *n != samples) {
            self.multisample = Some((samples, surface(ctx, self.size, samples, self.program)?));
        }
        Ok(())
    }
}
struct Draw<'a> {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pages: Option<Vec<virtual_geometry::Page<'a>>>,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    stream_base: Option<(u32, bool)>,
    atlas: usize,
    motion_id: u64,
    mesh: &'a Mesh,
    stream: Option<&'a super::deform::Stream>,

    previous: Option<&'a super::deform::Stream>,
    model: Mat4,
    basis: [[f32; 4]; 3],
    sign: f32,
    index: usize,
}
impl Draw<'_> {
    const fn virtualized(&self) -> bool {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        {
            self.pages.is_some() || self.stream_base.is_some()
        }
        #[cfg(feature = "metal")]
        {
            false
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Color,
    Depth,
    Object,
    Warp,
    Opaque,
    Layer(u8),
    LayerDepth(u8),
}
impl Stage {
    const fn mode(self) -> f32 {
        match self {
            Self::Color => 0.,
            Self::Depth => 1.,
            Self::Opaque => 3.,
            Self::Layer(_) => 4.,
            Self::LayerDepth(_) => 5.,
            Self::Object => 6.,
            Self::Warp => 7.,
        }
    }
    // Object IDs override this channel in the draw encoder.
    fn auxiliary(self, single_sample_depth: bool) -> f32 {
        match self {
            Self::Layer(i) | Self::LayerDepth(i) => f32::from(i),
            Self::Opaque | Self::Color => f32::from(single_sample_depth),
            _ => 0.,
        }
    }
}
impl Frame<'_> {
    fn geometry(&self, mesh: &Mesh) -> Result<Rc<graphics::Geometry>, NativeError> {
        let geometry = mesh.exact()?;
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if mesh.stream().is_some() || mesh.lod_source().is_some() {
            self.exact.borrow_mut().retain(mesh, &geometry);
        }
        Ok(geometry)
    }
}
struct Frame<'a> {
    view: View,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    exact: std::cell::RefCell<virtual_geometry::streamed::Leases>,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    visibility: std::cell::Cell<Option<virtual_geometry::streamed::Visibility>>,
    ctx: &'a NativeContext,
    plan: Option<indirect::Plan<'a>>,
    table: Vec<Row>,
    draws: Vec<Draw<'a>>,
    sky: &'a NativeTexture,
    cloud_view: Option<&'a NativeTexture>,
    sea: Option<&'a NativeTexture>,
    wave_motion: bool,
    camera: Mat4,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    lod_jitter: [f32; 2],
    targets: &'a Targets,
}
impl Scene<'_> {
    /// Submit a view. Reuse the renderer and atlas until resize or asset change.
    /// # Errors
    /// Rejects incompatible meshes, invalid parameters and texture feedback.
    pub fn render(
        &self,
        renderer: &mut Renderer3D,
        target: &NativeTexture,
        size: [u32; 2],
        view: View,
        rig: Scenery,
    ) -> Result<SceneFrame, NativeError> {
        renderer.rays = None;
        let resolution = renderer.plan(size);
        if !resolution.active() && renderer.spatial.active() && !size.contains(&0) {
            return self.supersample(renderer, target, size, view, rig);
        }
        self.render_at(renderer, target, resolution, view, rig)
    }

    pub(super) fn render_at(
        &self,
        renderer: &mut Renderer3D,
        target: &NativeTexture,
        resolution: super::resolution::Plan,
        view: View,
        rig: Scenery,
    ) -> Result<SceneFrame, NativeError> {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        {
            virtual_geometry::shared::render(
                self,
                renderer,
                view,
                resolution.input,
                None,
                |scene, renderer| scene.render_selected(renderer, target, resolution, view, rig),
            )
        }
        #[cfg(feature = "metal")]
        self.render_selected(renderer, target, resolution, view, rig)
    }

    fn render_selected(
        &self,
        renderer: &mut Renderer3D,
        target: &NativeTexture,
        resolution: super::resolution::Plan,
        view: View,
        rig: Scenery,
    ) -> Result<SceneFrame, NativeError> {
        let output = resolution.output;
        let scaled = resolution.active();
        let size = resolution.input;
        let display = resolution.output;
        let mut stats = SceneStats::default();
        if size.contains(&0) {
            let submissions = Vec::new();
            return Ok(SceneFrame { submissions, stats });
        }
        let ctx = &renderer.context;
        let sky = &self.atlas.image;
        if target.size != output
            || [target, &self.atlas.image].iter().any(|t| {
                !ctx.shares_device(&t.context)
                    || t.array
                    || t.format != ShaderTextureFormat::Rgba8Unorm
            })
            || self.max_transparent_layers == 0
            || self.materials.len() > MAX_MATERIALS
            || !self.max_error_pixels.is_finite()
            || self.max_error_pixels < 0.
        {
            return Err(invalid(
                "incompatible surface resources, count or LOD tolerance",
            ));
        }
        let projection = view.matrices(output)?;
        if !rig.ocean.valid() {
            return Err(invalid("invalid ocean settings"));
        }
        let sea_visible = rig.ocean.enabled && renderer.debug == super::DebugView::Color;
        // Water needs a horizon lookup even when the sky background is transparent.
        let atmosphere = if renderer.debug == super::DebugView::Color {
            rig.atmosphere
                .or_else(|| sea_visible.then(Atmosphere::default))
        } else {
            None
        };
        let sky_key = atmosphere.map(|atmosphere| sky::Key {
            clouds: renderer.clouds,
            atmosphere,
            toward: rig.sky_direction.normalize_or_zero(),
            intensity: rig.sky_color,
        });
        if let Some(key) = sky_key
            && (!key.atmosphere.valid()
                || !key.toward.is_normalized()
                || key
                    .intensity
                    .to_array()
                    .iter()
                    .any(|v| !(0.0..=65504.).contains(v)))
        {
            return Err(invalid("invalid sky parameters"));
        }
        let use_panorama = sky_key.is_some();
        let show_sky = use_panorama && rig.atmosphere.is_some();
        let window = sky_key
            .filter(|k| show_sky && k.clouds.coverage > 0. && k.clouds.extinction > 0.)
            .map(|_| sky::Window::new(view, size));
        let temporal = scaled;
        let index = renderer.resolution.index;
        let (camera, jitter) = if temporal {
            super::aa::jittered(projection, size, output, index)
        } else {
            (projection, [0.; 2])
        };
        let mut header = [[0.; 4]; WIDTH];
        header[..4].copy_from_slice(&camera.inverse().to_cols_array_2d());
        header[8..12].copy_from_slice(&camera.to_cols_array_2d());
        camera_rays(&mut header, camera);
        header[12] = view.camera.inverse().w_axis.to_array();
        header[15] = [
            size[0] as f32,
            size[1] as f32,
            0.,
            renderer.debug as u32 as f32,
        ];
        header[94] = [
            f32::from(show_sky),
            if window.is_some() {
                2.
            } else {
                f32::from(sky_key.is_some())
            },
            1.,
            0.,
        ];
        header[95] = [
            rig.ocean.level,
            rig.ocean.time,
            rig.ocean.wind_speed,
            f32::from(sea_visible),
        ];
        header[96] = glam::Vec3::from(rig.ocean.absorption)
            .extend(rig.ocean.direction)
            .to_array();
        let mut table = Vec::with_capacity(1 + self.materials.len());
        table.push(header);
        for (index, m) in self.materials.iter().enumerate() {
            table.push(m.encode(self.atlas.at(self.atlas.slot(index)))?);
        }
        let limits = ctx.adapter.limits();
        let capacity = indirect::capacity(
            self,
            limits.storage_buffer_bytes,
            limits.dispatch_dimension,
            renderer.indirect_threshold,
            1,
        );
        let mut alpha_triangles = 0u64;
        let mut draws = Vec::with_capacity(self.instances.len());
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let mut stream_end = 0_u32;
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let generation = {
            use std::sync::atomic::{AtomicU64, Ordering};
            static FRAME: AtomicU64 = AtomicU64::new(1);
            FRAME.fetch_add(1, Ordering::Relaxed)
        };
        for i in self.instances {
            let Some(m) = self.materials.get(i.material) else {
                return Err(invalid("surface material index out of range"));
            };
            let normal = i.model.inverse().transpose();
            if !i.geometry.original.extended
                || !ctx.shares_device(&i.geometry.original.context)
                || !normal.is_finite()
                || !(camera * i.model).is_finite()
            {
                return Err(invalid("invalid surface mesh or transform"));
            }
            let Some(mesh) = (if capacity.is_some() {
                Some(i.geometry.original)
            } else {
                i.geometry
                    .select(i.model, camera, size, self.max_error_pixels)
            }) else {
                stats.culled += 1;
                continue;
            };
            stats.triangles += u64::from(mesh.count / 3);
            stats.simplified += usize::from(!std::ptr::eq(mesh, i.geometry.original));
            if m.blend {
                alpha_triangles += u64::from(mesh.count / 3);
            }
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            let pages = if self.max_error_pixels > 0.
                && !m.blend
                && m.transmission == 0.
                && i.geometry.stream.is_none()
                && let Some(tree) = &i.geometry.original.pages
            {
                let selected = tree.request(
                    ctx,
                    camera * i.model,
                    size,
                    self.max_error_pixels,
                    generation,
                    &mut stats,
                )?;
                stats.gpu_visibility = true;
                Some(selected)
            } else {
                None
            };
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            let stream_base = if self.max_error_pixels > 0.
                && self.msaa.samples() == 1
                && !m.blend
                && m.cutoff.is_none()
                && m.transmission == 0.
                && i.geometry.stream.is_none()
                && let Some(stream) = mesh.stream()
                && !stream.prefer_indexed(mesh.bounds, camera * i.model, size)
                && let Some(end) = stream_end.checked_add(stream.texels())
            {
                let base = stream_end;
                stream_end = end;
                stats.streamed_instances += 1;
                stats.gpu_visibility = true;
                Some((base, m.double_sided))
            } else {
                None
            };
            draws.push(Draw {
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                stream_base,
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                pages,
                atlas: self.atlas.slot(i.material),
                motion_id: i.motion_id,
                mesh,
                stream: i.geometry.stream,
                previous: i.geometry.previous,
                model: i.model,
                sign: i.model.determinant().signum(),
                basis: std::array::from_fn(|k| {
                    normal
                        .col(k)
                        .truncate()
                        .extend(i.model.col(k).truncate().length())
                        .to_array()
                }),
                index: i.material,
            });
        }
        let layers = alpha_triangles.min(u64::from(self.max_transparent_layers)) as u8;
        let transparent = layers != 0 && renderer.debug == super::DebugView::Color;
        // A dynamically indexed register array reserves per-thread scratch
        // even when the shader branch is never taken. Specialize per table.
        let graph = self.materials.iter().any(|m| m.shader.is_some());
        let color_view = renderer.debug == super::DebugView::Color;
        let warp = (scaled || (color_view && renderer.effects.shutter > 0.))
            && draws.iter().any(|d| d.previous.is_some());
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let visibility = stream_end != 0;
        #[cfg(feature = "metal")]
        let visibility = false;
        let pending = renderer.progressive
            && graph
            && !self.atlas.prepare_graph_for(
                ctx,
                self.msaa,
                temporal
                    || transparent
                    || use_panorama
                    || (color_view && renderer.effects.enabled()),
                warp,
                visibility,
            )?;
        if renderer.material_pending && !pending {
            renderer.resolution.index = 0;
        }
        renderer.material_pending = pending;
        let program = MaterialPipeline {
            graph: graph && !pending,
            blocks: self.atlas.has_blocks(),
            ..Default::default()
        }
        .program(visibility);
        if renderer
            .pbr
            .as_ref()
            .is_none_or(|s| s.size != size || s.program != program)
        {
            renderer.pbr = Some(Targets::new(ctx, size, program)?);
        }
        let targets = renderer
            .pbr
            .as_mut()
            .ok_or_else(|| invalid("missing surface targets"))?;
        let fx = if renderer.debug == super::DebugView::Color {
            renderer.effects
        } else {
            Effects::default()
        };

        let mut ids = None;
        renderer.particles.spray.record(
            rig.ocean,
            renderer.ocean.as_ref().and_then(|f| f.feedback.get()),
        );
        let particle_bytes = renderer.particles.prepare(ctx, display, color_view)?;
        let curve_bytes = renderer.curves.prepare(ctx, output, color_view)?;
        // Visibility needs current opaque depth even without post-processing.
        let needs = capacity.is_some()
            || stats.meshlets > 0
            || scaled
            || use_panorama
            || fx.enabled()
            || particle_bytes > 0
            || curve_bytes > 0
            || transparent;
        let samples = self.msaa.samples();
        let animated = warp;
        if animated && targets.warp.is_none() {
            let surface = ctx
                .adapter
                .graphics_surface(
                    graphics::SurfaceKey {
                        size,
                        blend: false,
                        hdr: true,
                        samples: 1,
                        program,
                    },
                    &ctx.pipelines,
                )
                .map_err(NativeError::Recording)?;
            targets.warp = Some((
                Rc::new(surface),
                ctx.create_texture_format(size, 1, false, ShaderTextureFormat::Rgba16Float)?,
            ));
        }
        if !animated {
            targets.warp = None;
        }
        let warp = targets
            .warp
            .as_ref()
            .filter(|_| animated)
            .map(|(_, texture)| texture.clone());
        let coverage = if temporal || transparent || use_panorama || fx.enabled() {
            1
        } else {
            samples
        };
        if fx.enabled() || use_panorama || temporal {
            let key =
                effects::Key::new(fx, samples, animated, transparent, use_panorama, resolution);
            if targets.effects.as_ref().is_none_or(|s| s.key != key) {
                let mut filters = effects::Filters::new(ctx, size, key, program)?;
                // A first valid pose pair or a transparent draw changes the attachments,
                // but the previous frame still defines motion for surviving object IDs.
                if let Some(old) = &mut targets.effects
                    && filters.objects.is_some()
                {
                    filters.motion = std::mem::take(&mut old.motion);
                }
                targets.effects = Some(filters);
            }
            if let Some(e) = &mut targets.effects
                && let Some(objects) = &e.objects
            {
                e.motion
                    .prepare(projection, draws.iter().map(|d| (d.motion_id, d.model)))?;
                ids = Some(objects.clone());
            }
        } else {
            targets.effects = None;
        }
        targets.prepare(ctx, needs, coverage)?;
        if transparent {
            if targets
                .transparent
                .as_ref()
                .is_none_or(|p| p.samples != samples)
            {
                targets.transparent = Some(transparency::Layers::new(ctx, size, samples, program)?);
            }
        } else {
            targets.transparent = None;
        }
        stats.surface_bytes = u64::from(size[0])
            * u64::from(size[1])
            * (8 + u64::from(targets.warp.is_some()) * 8
                + if coverage > 1 {
                    8 * u64::from(coverage)
                } else {
                    0
                }
                + targets
                    .transparent
                    .as_ref()
                    .map_or(0, transparency::Layers::bytes_per_pixel)
                + u64::from(needs) * 4
                + targets.effects.as_ref().map_or(0, effects::Filters::bytes))
            + targets
                .effects
                .as_ref()
                .map_or(0, effects::Filters::display_bytes)
            + particle_bytes
            + curve_bytes;
        if stats.meshlets > 0 {
            stats.hierarchical_z = needs && samples == 1;
        }
        let plan = if let Some(n) = capacity.filter(|_| draws.iter().any(|d| !d.virtualized())) {
            stats.gpu_visibility = true;
            stats.hierarchical_z = needs && samples == 1;
            Some(
                renderer
                    .visibility
                    .prepare(ctx, self, &draws, n, &mut stats)
                    .map_err(NativeError::Recording)?,
            )
        } else {
            renderer.visibility = indirect::Cache::default();
            None
        };
        let mut generated = None;
        let mut cloud_view = None;
        if sky_key.is_some() {
            if renderer.sky.is_none() {
                renderer.sky = Some(sky::Cache::new(ctx)?);
            }
            if let Some(cache) = &mut renderer.sky {
                cloud_view = cache.window(ctx, window.is_some())?;
                if cloud_view.is_some() {
                    stats.surface_bytes += sky::WINDOW_BYTES;
                }
                generated = Some(cache.map.clone());
            }
            stats.surface_bytes += 512 * 768 * 16;
        } else {
            renderer.sky = None;
        }
        let mut sea = None;
        if sea_visible {
            if renderer.ocean.is_none() {
                renderer.ocean = Some(ocean::Field::new(ctx)?);
            }
            sea = renderer.ocean.as_ref().map(|o| o.output(rig.ocean).clone());
            stats.surface_bytes += ocean::BYTES;
        } else {
            renderer.ocean = None;
        }
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if stream_end != 0 {
            if targets.visible.is_none() {
                targets.visible = Some(ctx.create_texture_format(
                    size,
                    1,
                    false,
                    crate::ShaderTextureFormat::Rgba32Float,
                )?);
            }
            let pixel_bytes = if renderer.debug == super::DebugView::Overdraw {
                28
            } else {
                24
            };
            stats.surface_bytes += u64::from(size[0]) * u64::from(size[1]) * pixel_bytes;
        }
        let mut frame = Frame {
            view,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            exact: std::cell::RefCell::default(),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            visibility: std::cell::Cell::new(None),
            ctx,
            plan,
            table,
            draws,
            sky,
            cloud_view: cloud_view.as_ref(),
            sea: sea.as_ref(),
            wave_motion: renderer
                .ocean
                .as_ref()
                .is_some_and(|o| o.advances(rig.ocean)),
            camera,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            lod_jitter: jitter,
            targets,
        };
        let submissions = super::record_passes(|submissions| {
            if let Some(o) = &mut renderer.ocean
                && let Some(work) = o.update(
                    ctx,
                    rig.ocean,
                    [frame.table[0][12][0], frame.table[0][12][2]],
                )?
            {
                submissions.push(work);
            }
            if let (Some(cache), Some(key)) = (&mut renderer.sky, sky_key)
                && let Some(upload) = cache.update(
                    ctx,
                    key,
                    window,
                    renderer.async_sky && !submissions.is_empty(),
                )?
            {
                submissions.push(upload);
            }
            frame.sky = generated.as_ref().unwrap_or(sky);
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            if let Some(target) = &targets.visible {
                frame
                    .visibility
                    .set(Some(virtual_geometry::streamed::prepare(
                        &frame,
                        target,
                        self.max_error_pixels,
                        generation,
                        &mut stats,
                    )?));
            }
            for (stage, output) in [
                (Stage::Depth, &targets.depth),
                (Stage::Object, &ids),
                (Stage::Warp, &warp),
            ] {
                if let Some(output) = output {
                    submissions.push(self.pass(&frame, stage, output)?);
                }
            }
            let scene_target = renderer.curves.input().unwrap_or(target);
            let resolved = scene_target;
            let output = renderer.particles.input().unwrap_or(resolved);
            let chain = targets.effects.as_ref();
            let color = chain.map_or(output, |t| &t.hdr);
            if let Some(buffers) = &targets.transparent {
                buffers.render(self, &frame, color, layers, submissions)?;
            } else {
                let stage = if chain.is_some() {
                    Stage::Opaque
                } else {
                    Stage::Color
                };
                submissions.push(self.pass(&frame, stage, color)?);
            }
            if let Some(filters) = chain {
                let start = std::time::Instant::now();
                let mut batch = NativeShaderBatch::new(ctx);
                filters.record(
                    &mut batch,
                    &frame,
                    submissions,
                    effects::Settings {
                        effects: fx,
                        ids: ids.as_ref(),
                        jitter,
                        index,
                    },
                    output,
                )?;
                submissions.push(batch.submit()?.measured("Post effects", start, 0));
            }
            let display_depth = chain
                .and_then(effects::Filters::display_depth)
                .or(targets.depth.as_ref());
            if renderer.particles.input().is_some() {
                let depth = display_depth.ok_or_else(|| invalid("missing particle depth"))?;
                submissions.push(renderer.particles.draw(
                    ctx,
                    if scaled { projection } else { camera },
                    depth,
                    resolved,
                )?);
            }
            if curve_bytes > 0 {
                let depth = display_depth.ok_or_else(|| invalid("missing curve depth"))?;
                submissions.push(renderer.curves.draw(
                    ctx,
                    projection,
                    depth,
                    target,
                    if scaled { 1 } else { renderer.spatial.scale() },
                )?);
            }
            Ok(())
        })?;
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        {
            targets.exact = frame.exact.into_inner();
        }
        if let Some(fx) = &mut targets.effects
            && fx.objects.is_some()
        {
            fx.motion.commit();
        }
        if scaled {
            renderer.resolution.index = index.wrapping_add(1);
        }
        Ok(SceneFrame { submissions, stats })
    }

    fn pass(
        &self,
        f: &Frame<'_>,
        stage: Stage,
        out: &NativeTexture,
    ) -> Result<NativeSubmission, NativeError> {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let (start, mut batch, visibility, merged) = if let Some(work) = f.visibility.take() {
            (work.start, work.batch, work.feedback, true)
        } else {
            (std::time::Instant::now(), ComputeBatch::new(), None, false)
        };
        #[cfg(feature = "metal")]
        let (start, mut batch) = (std::time::Instant::now(), ComputeBatch::new());
        // The render pass clears the full attachment, including uncovered
        // pixels. Float targets have no implicit RGBA8 initialization pass.
        let target = batch
            .import_texture_inner(out, false)
            .map_err(NativeError::Recording)?;
        let mut import = |t| batch.import_texture(t).map_err(NativeError::Recording);
        let mut textures = Vec::with_capacity(1 + self.atlas.segments.len());
        let mut bindings = std::collections::HashMap::new();
        let blocks = self.atlas.has_blocks();
        for atlas in
            std::iter::once(self.atlas).chain(self.atlas.segments.iter().map(|(_, a)| &**a))
        {
            let texture = import(&atlas.image)?;
            textures.push(texture);
            if blocks {
                let mut pages = [texture; graphics::BLOCK_SLOTS];
                for (slot, page) in pages.iter_mut().zip(&atlas.pages) {
                    *slot = import(page)?;
                }
                bindings.insert(texture, pages);
            }
        }
        let sky = import(f.sky)?;
        let shading = matches!(stage, Stage::Color | Stage::Opaque | Stage::Layer(_));
        let z = if shading || matches!(stage, Stage::LayerDepth(_)) {
            import(f.targets.depth.as_ref().unwrap_or(f.sky))?
        } else {
            sky
        };
        let layer = match stage {
            Stage::Layer(i) | Stage::LayerDepth(i) => i,
            _ => 0,
        };
        let prior = if layer == 0 {
            sky
        } else {
            let peel = f
                .targets
                .transparent
                .as_ref()
                .ok_or_else(|| invalid("missing layer depth"))?;
            import(&peel.z[usize::from((layer - 1) % 2)])?
        };
        let table = batch
            .float_table(
                [WIDTH as u32, f.table.len() as u32],
                bytemuck::cast_slice(f.table.as_slice()).to_vec(),
            )
            .map_err(NativeError::Recording)?;
        let mut draws = Vec::new();
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let mut clusters = virtual_geometry::Commands::default();
        // Virtual draws keep their page arguments and constant windows.
        // Mark their insertion boundaries so compacting ordinary instances
        // never changes coplanar depth ties or object IDs.
        let mut boundaries = Vec::new();
        if f.plan.as_ref().is_none_or(|p| p.mixed) {
            if f.plan.is_none() {
                draws.reserve(f.draws.len());
            }
            for (slot, d) in f.draws.iter().enumerate() {
                if f.plan.is_some() {
                    if !d.virtualized() {
                        continue;
                    }
                    boundaries.push((slot, draws.len()));
                }
                let m = &self.materials[d.index];
                let skip = match stage {
                    Stage::Depth | Stage::Opaque => m.blend,
                    Stage::Layer(_) | Stage::LayerDepth(_) => !m.blend,
                    Stage::Color | Stage::Object | Stage::Warp => false,
                };
                if skip {
                    continue;
                }
                let stream = d.stream.map(|s| s.raster(&mut batch)).transpose()?;
                let prior = d
                    .previous
                    .filter(|_| stage == Stage::Warp)
                    .map(|p| p.raster(&mut batch))
                    .transpose()?;
                let clip = f.camera * d.model;
                if d.stream.is_none() && d.mesh.bounds.outside(clip) {
                    continue;
                }
                let [a, b, c, e] = clip.to_cols_array_2d();
                let mode = stage.mode();
                let constants = [
                    a,
                    b,
                    c,
                    e,
                    d.basis[0],
                    d.basis[1],
                    d.basis[2],
                    [
                        (d.index + 1) as f32,
                        mode,
                        if stream.is_some() {
                            2. * d.sign
                        } else {
                            d.sign
                        },
                        if stage == Stage::Object {
                            (slot + 1) as f32
                        } else {
                            stage.auxiliary(f.targets.depth.is_some() && self.msaa.samples() == 1)
                        },
                    ],
                ];
                // Camera visibility feeds depth, IDs, rigid motion and color.
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                if let Some((base, _)) = d.stream_base
                    && let Some(s) = d.mesh.stream()
                    && let Some(target) = &f.targets.visible
                {
                    let mut constants = constants;
                    constants[7][2] = d.sign * (3. + (base / 1024) as f32);
                    draws.push(graphics::Draw {
                        meshlets: None,
                        candidates: None,
                        geometry: Rc::clone(&s.proxy),
                        count: 3,
                        texture: textures[d.atlas],
                        stream: Some(
                            batch
                                .import_texture(&*s.atlas()?)
                                .map_err(NativeError::Recording)?,
                        ),
                        prior: Some(
                            batch
                                .import_texture(target)
                                .map_err(NativeError::Recording)?,
                        ),
                        constants,
                    });
                    continue;
                }
                // Use the same camera cut for depth, shading and motion.
                // Exact triangles here could hide a moving surface in Warp
                // while Object records it as visible, or vice versa.
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                if let Some(pages) = &d.pages
                    && matches!(
                        stage,
                        Stage::Depth | Stage::Object | Stage::Warp | Stage::Color | Stage::Opaque
                    )
                {
                    clusters.append(pages, clip, textures[d.atlas], constants, &mut draws);
                    continue;
                }
                draws.push(graphics::Draw {
                    meshlets: None,
                    candidates: None,
                    geometry: f.geometry(d.mesh)?,
                    count: d.mesh.count,
                    texture: textures[d.atlas],
                    stream,
                    prior,
                    constants,
                });
            }
        }
        let surface = match stage {
            Stage::Opaque | Stage::Layer(_) => f
                .targets
                .transparent
                .as_ref()
                .map(|t| &t.surface)
                .or_else(|| f.targets.effects.as_ref()?.surface.as_ref())
                .ok_or_else(|| invalid("missing HDR target"))?,
            Stage::Color => f
                .targets
                .multisample
                .as_ref()
                .map_or(&f.targets.single, |(_, s)| s),
            Stage::Warp => {
                &f.targets
                    .warp
                    .as_ref()
                    .ok_or_else(|| invalid("missing warp attachment"))?
                    .0
            }
            _ => &f.targets.single,
        };
        let mut pass = graphics::Pass {
            indirect: None,
            meshlet_args: None,
            surface: Rc::clone(surface),
            surface_inputs: Some(graphics::SurfaceInputs {
                inputs: [table, z, prior],
                pages: blocks.then_some(bindings),
            }),
            draws,
            target,
        };
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let feedback = {
            let hiz = matches!(stage, Stage::Color | Stage::Opaque)
                && f.targets.depth.is_some()
                && self.msaa.samples() == 1;
            clusters
                .record(
                    &mut batch,
                    &mut pass,
                    f.targets.size,
                    self.max_error_pixels,
                    hiz.then_some(z),
                    matches!(stage, Stage::Opaque | Stage::Color),
                )
                .map_err(NativeError::Recording)?
        };
        if let Some(plan) = &f.plan {
            plan.record(&mut batch, &mut pass, f, stage, &textures, z, &boundaries)
                .map_err(NativeError::Recording)?;
        }
        // Use the same window/mesh boundaries as all three command encoders.
        let commands = pass.runs().map(|r| r.meshes().count()).sum();
        batch.graphics = Some(Rc::new(pass));
        let label = match stage {
            Stage::Depth => "Depth",
            Stage::Object => "Motion IDs",
            Stage::Warp => "Deformation motion",
            Stage::Color => "Base color",
            Stage::Opaque => "Opaque HDR",
            Stage::Layer(_) => "Transparent layer",
            Stage::LayerDepth(_) => "Peel depth",
        };
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let label = if merged {
            match stage {
                Stage::Depth => "Visibility + depth",
                Stage::Object => "Visibility + motion IDs",
                Stage::Warp => "Visibility + deformation motion",
                Stage::Color => "Visibility + color",
                Stage::Opaque => "Visibility + opaque HDR",
                _ => unreachable!("layers follow opaque"),
            }
        } else {
            label
        };
        let submission = f
            .ctx
            .submit_compute(&batch)?
            .measured(label, start, commands);
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let submission = submission
            .with_page_feedback(visibility)
            .with_page_feedback(feedback);
        Ok(submission)
    }
}
