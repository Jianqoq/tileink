//! Forward, layered PBR for assets with independent maps, transparency and
//! transmission.
//!
//! Light depth, opaque radiance and TAA depth are demand-driven.
//! The simple forward and deferred paths retain their compact vertex layout.
use super::{
    AddressMode, AntiAliasing, ComputeBatch, Lighting, LodChain, Mat4, Mesh, NativeContext,
    NativeError, NativeSubmission, NativeTexture, Renderer3D, SceneFrame, SceneStats, Vertex, View,
    graphics, invalid, lighting::shading,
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
mod environment;
pub(super) mod sky;
pub use sky::{Atmosphere, CloudLayer};
mod coverage;
pub(super) mod ocean;
mod planar;
pub use ocean::{Ocean, Wake};
pub(super) mod indirect;
mod probes;
pub mod trace;
pub use probes::{PROBE_TEXELS, ProbeGrid};
mod rig;
mod shadows;
pub use environment::{Environment, EnvironmentMap};
pub use rig::{Illumination, Light};
pub use shadows::ShadowSettings;
mod energy;
mod geometry;
pub mod graph;
mod material;
mod transparency;
pub use atlas::{Atlas, AtlasImage, reduce_rgba8};
pub const MAX_BLOCK_PAGES: usize = graphics::BLOCK_SLOTS;
pub use geometry::Attributes;
pub(super) use geometry::pack_vertices;
pub use material::{Map, Material, Minification, Slot, Workflow};
use material::{Row, WIDTH};

pub struct Instance<'a> {
    /// Unique and stable within this viewport across frames. Used for TAA and motion blur.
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
    /// World-space radius for dynamic screen-space contact occlusion. Zero disables the depth pass.
    pub contact_radius: f32,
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
    guides: Option<Rc<graphics::Surface>>,
    warp: Option<(Rc<graphics::Surface>, NativeTexture)>,
    multisample: Option<(u32, Rc<graphics::Surface>)>,
    shadow: Option<(Rc<graphics::Surface>, NativeTexture)>,
    shadow_key: Option<shadows::Snapshot>,
    shadow_residency: shadows::Residency,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    shadow_hits: shadows::demand::Counts,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    exact: virtual_geometry::streamed::Leases,
    background: Option<NativeTexture>,
    planar: Option<NativeTexture>,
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
                guides: false,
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
            guides: None,
            program,
            single: surface(ctx, size, 1, program)?,
            multisample: None,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            visible: None,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            stream_programs: virtual_geometry::streamed::Programs::default(),
            depth: None,
            background: None,
            planar: None,
            shadow: None,
            shadow_key: None,
            shadow_residency: shadows::Residency::default(),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            shadow_hits: Rc::new(std::cell::Cell::new((0, [0; 256]))),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            exact: virtual_geometry::streamed::Leases::default(),
            transparent: None,
            effects: None,
        })
    }
    fn prepare(
        &mut self,
        ctx: &NativeContext,
        needs: [bool; 4],
        samples: u32,
        edge: u32,
    ) -> Result<(), NativeError> {
        if !needs[0] {
            self.shadow = None;
            self.shadow_key = None;
        } else if self
            .shadow
            .as_ref()
            .is_none_or(|(_, t)| t.size != [edge; 2])
        {
            self.shadow_key = None;
            self.shadow = Some((
                surface(ctx, [edge; 2], 1, self.program)?,
                ctx.create_texture(edge, edge)?,
            ));
        }
        for (slot, needed) in [&mut self.background, &mut self.depth, &mut self.planar]
            .into_iter()
            .zip(needs[1..].iter().copied())
        {
            if !needed {
                *slot = None;
            } else if slot.is_none() {
                *slot = Some(ctx.create_texture(self.size[0], self.size[1])?);
            }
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
    stream: Option<&'a NativeTexture>,
    pose_bounds: Option<super::visibility::Bounds>,
    previous: Option<&'a NativeTexture>,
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
    Shadow,
    Depth,
    Normals,
    Object,
    Warp,
    Background,
    Opaque,
    Layer(u8),
    LayerDepth(u8),
}
impl Stage {
    const fn mode(self) -> f32 {
        match self {
            Self::Color => 0.,
            Self::Shadow | Self::Depth => 1.,
            Self::Background => 2.,
            Self::Opaque => 3.,
            Self::Layer(_) => 4.,
            Self::LayerDepth(_) => 5.,
            Self::Object => 6.,
            Self::Warp => 7.,
            Self::Normals => 8.,
        }
    }
    // Object and cascade IDs override this channel in the draw encoder.
    fn auxiliary(self, single_sample_depth: bool) -> f32 {
        match self {
            Self::Layer(i) | Self::LayerDepth(i) => f32::from(i),
            Self::Normals | Self::Opaque | Self::Color => f32::from(single_sample_depth),
            _ => 0.,
        }
    }
}
impl Frame<'_> {
    fn geometry(&self, mesh: &Mesh) -> Result<Rc<graphics::Geometry>, NativeError> {
        let geometry = mesh.exact()?;
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if mesh.stream().is_some() {
            self.exact.borrow_mut().retain(mesh, &geometry);
        }
        Ok(geometry)
    }
}
struct Frame<'a> {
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
    wakes: [Wake; 4],
    irradiance: Option<&'a NativeTexture>,
    rays: Option<NativeTexture>,
    camera: Mat4,
    shadow: Mat4,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    lod_jitter: [f32; 2],
    shadow_tile: u32,
    cascades: Option<rig::ShadowAtlas>,
    targets: &'a Targets,
}
impl Scene<'_> {
    /// Submit a view. Reuse the renderer and atlas until resize or asset change.
    /// # Errors
    /// Rejects incompatible meshes, invalid parameters and texture feedback.
    pub fn render<'a>(
        &self,
        renderer: &mut Renderer3D,
        target: &NativeTexture,
        size: [u32; 2],
        view: View,
        lighting: impl Into<Illumination<'a>>,
    ) -> Result<SceneFrame, NativeError> {
        let rig = lighting.into();
        let resolution = renderer.resolution.plan(
            &renderer.context,
            size,
            renderer.debug == super::DebugView::Lit,
        );
        if !resolution.scaled() && renderer.spatial.active() && !size.contains(&0) {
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
        rig: Illumination<'_>,
    ) -> Result<SceneFrame, NativeError> {
        let output = resolution.output;
        let scaled = resolution.scaled();
        // External reconstruction runs inside effects. Local TSR owns the
        // post-AA output, so effects, particles and depth stay at input size.
        let resolution = if scaled {
            resolution
        } else {
            super::resolution::Plan::native(renderer.tsr_input(output))
        };
        let size = resolution.input;
        let display = resolution.output;
        let mut stats = SceneStats::default();
        if size.contains(&0) {
            let submissions = Vec::new();
            return Ok(SceneFrame { submissions, stats });
        }
        let ctx = &renderer.context;
        let mut lighting = rig.primary;
        let sky = rig.environment.map_or(lighting.environment, |map| &map.0);
        if target.size != output
            || !ctx.shares_device(&sky.context)
            || sky.array
            || (rig.environment.is_none() && sky.format != ShaderTextureFormat::Rgba8Unorm)
            || [target, &self.atlas.image].iter().any(|t| {
                !ctx.shares_device(&t.context)
                    || t.array
                    || t.format != ShaderTextureFormat::Rgba8Unorm
            })
            || target.aliases(sky)
            || !self.contact_radius.is_finite()
            || self.contact_radius < 0.
            || self.max_transparent_layers == 0
            || self.materials.len() > MAX_MATERIALS
            || !self.max_error_pixels.is_finite()
            || self.max_error_pixels < 0.
        {
            return Err(invalid(
                "incompatible surface resources, count or LOD tolerance",
            ));
        }
        let (projection, light) = view.matrices(output)?;
        if !rig.ocean.valid() {
            return Err(invalid("invalid ocean settings"));
        }
        let sea_visible = rig.ocean.enabled && renderer.debug == super::DebugView::Lit;
        let atmosphere = rig
            .atmosphere
            .or_else(|| (sea_visible && rig.environment.is_none()).then(Atmosphere::default));
        let sky_key = atmosphere.map(|atmosphere| sky::Key {
            clouds: renderer.clouds,
            atmosphere,
            toward: light,
            intensity: lighting.irradiance,
        });
        if let Some(key) = sky_key {
            if !key.atmosphere.valid()
                || rig.environment.is_some()
                || key
                    .intensity
                    .to_array()
                    .iter()
                    .any(|v| !(0.0..=65504.).contains(v))
            {
                return Err(invalid("invalid atmosphere or conflicting HDR environment"));
            }
            lighting.irradiance = key.atmosphere.sunlight(light.y, key.intensity);
        }
        let sky_visible = (rig.background || sea_visible)
            && renderer.debug == super::DebugView::Lit
            && (sky_key.is_some() || rig.environment.is_some());
        let window = sky_key
            .filter(|k| sky_visible && k.clouds.coverage > 0. && k.clouds.extinction > 0.)
            .map(|_| sky::Window::new(view, size));
        let external = if let Some(trace) = &mut renderer.rays
            && renderer.debug == super::DebugView::Lit
        {
            trace.configure(ctx, resolution)?
        } else {
            None
        };
        let rr = external.is_some();
        let temporal = rr || scaled;
        let index = external.unwrap_or(renderer.resolution.index);
        let camera = if temporal {
            renderer.post.external(projection, size, index)
        } else {
            renderer.post.begin(ctx, size, projection)?
        };
        let layout = rig.layout(view, ctx.capabilities().max_texture_dimension)?;
        let uniforms = shading::uniforms(camera, view, light, lighting, [layout.tile; 2])?;
        let shadow = Mat4::from_cols_array_2d(&uniforms.shadow);
        let mut header = [[0.; 4]; WIDTH];
        header[..4].copy_from_slice(&uniforms.inverse);
        header[4..8].copy_from_slice(&uniforms.shadow);
        header[8..12].copy_from_slice(&camera.to_cols_array_2d());
        planar::camera_rays(&mut header, camera);
        // Every short-range depth comparison needs the reciprocal-depth
        // residual, even when shadow maps and ray tracing are disabled.
        if renderer.rays.is_some()
            || rig.quality.contact_length > 0.
            || self.contact_radius > 0.
            || renderer.effects.gtao > 0.
        {
            header[101] = [
                view.near.recip() - view.far.recip(),
                view.far.recip(),
                0.,
                0.,
            ];
        }
        header[12] = uniforms.eye_exposure;
        header[13] = uniforms.direction_bias;
        header[14] = uniforms.intensity;
        header[15] = [
            size[0] as f32,
            size[1] as f32,
            lighting.samples as f32,
            renderer.debug as u32 as f32,
        ];
        header[16] = [self.contact_radius, 0., 0., 0.];
        header[83][1] = renderer.effects.gtao;
        header[97][0] = f32::from(renderer.specular_filter);
        header[94] = [
            f32::from(sky_visible),
            if window.is_some() {
                2.
            } else {
                f32::from(sky_key.is_some())
            },
            lighting.environment_scale,
            rig.quality.angular_radius,
        ];
        header[16][1] = f32::from(sky_key.is_some() || rig.environment.is_some());
        header[95] = [
            rig.ocean.level,
            rig.ocean.time,
            rig.ocean.wind_speed,
            f32::from(sea_visible),
        ];
        header[96] = glam::Vec3::from(rig.ocean.absorption)
            .extend(rig.ocean.direction)
            .to_array();
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let hits = renderer
            .pbr
            .as_ref()
            .filter(|t| t.size == size)
            .map_or([0; 256], |t| t.shadow_hits.get().1);
        #[cfg(feature = "metal")]
        let hits = [0; 256];
        let mut residency = renderer
            .pbr
            .as_ref()
            .filter(|t| t.size == size)
            .map(|t| t.shadow_residency)
            .unwrap_or_default();
        let mut cascades = rig.encode(
            &mut header,
            view,
            size,
            shadow,
            layout,
            (&hits, &mut residency),
        )?;
        let mirror =
            (sea_visible && renderer.planar_reflections && header[12][1] > rig.ocean.level)
                .then(|| planar::camera(camera, rig.ocean.level));
        let mut table = Vec::with_capacity(1 + self.materials.len());
        table.push(header);
        for (index, m) in self.materials.iter().enumerate() {
            table.push(m.encode(self.atlas.at(self.atlas.slot(index)))?);
        }
        let mut irradiance = None;
        if let Some(field) = &renderer.irradiance {
            if table.len() + field.image.size[1] as usize > MAX_MATERIALS + 1 {
                return Err(invalid(
                    "dynamic probe field exceeds material table capacity",
                ));
            }
            table[0][88] = field.bounds[0].extend(table.len() as f32).to_array();
            table[0][89] = field.bounds[1].extend(field.side as f32).to_array();
            table[0][90] = [field.gains[0], field.gains[1], 1., 0.];
            irradiance = Some(&field.image);
        } else if let Some(probes) = rig.probes {
            probes.append(&mut table)?;
        }
        let limits = ctx.adapter.limits();
        // One input table feeds every projection. A large atlas can require
        // more output windows than this device can address in one buffer.
        let projections = cascades.as_ref().map_or(1, |map| map.clip.len());
        let capacity = indirect::capacity(
            self,
            limits.storage_buffer_bytes,
            limits.dispatch_dimension,
            renderer.indirect_threshold,
            projections,
        );
        let mut background = false;
        let mut alpha_triangles = 0u64;
        let mut all_unlit = true;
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
                || !(shadow * i.model).is_finite()
            {
                return Err(invalid("invalid surface mesh or transform"));
            }
            let Some(mesh) = (if capacity.is_some() {
                Some(i.geometry.original)
            } else {
                let sun = lighting.shadow.is_some() && !m.blend && m.transmission <= 0.;
                let projections = match &cascades {
                    _ if !sun => &[][..],
                    Some(map) => map.clip.as_slice(),
                    None => std::slice::from_ref(&shadow),
                };
                i.geometry.select_views(
                    i.model,
                    std::iter::once((camera, size))
                        .chain(mirror.map(|m| (m, size)))
                        .chain(projections.iter().map(|&m| (m, [layout.tile; 2]))),
                    self.max_error_pixels,
                )
            }) else {
                stats.culled += 1;
                continue;
            };
            background |= m.transmission > 0.;
            stats.triangles += u64::from(mesh.count / 3);
            stats.simplified += usize::from(!std::ptr::eq(mesh, i.geometry.original));
            if m.blend {
                alpha_triangles += u64::from(mesh.count / 3);
            }
            all_unlit &= m.workflow == Workflow::Unlit;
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
                stream: i.geometry.stream.map(|s| &s.image),
                pose_bounds: i
                    .geometry
                    .stream
                    .and_then(|s| s.bounds.get())
                    .and_then(super::visibility::Bounds::posed),
                previous: i.geometry.previous.map(|s| &s.image),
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
        let transparent = layers != 0 && renderer.debug == super::DebugView::Lit;
        // A dynamically indexed register array reserves per-thread scratch
        // even when the shader branch is never taken. Specialize per table.
        let graph = self.materials.iter().any(|m| m.shader.is_some());
        let lit = renderer.debug == super::DebugView::Lit;
        let warp =
            (scaled || renderer.post.mode().temporal() || (lit && renderer.effects.shutter > 0.))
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
                temporal || transparent || sky_visible || (lit && renderer.effects.enabled()),
                warp,
                visibility,
            )?;
        if renderer.material_pending && !pending {
            renderer.post.reset_history();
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
            let mut next = Targets::new(ctx, size, program)?;
            if let Some(old) = &mut renderer.pbr
                && old.program == program
            {
                next.shadow = old.shadow.take();
            }
            renderer.pbr = Some(next);
        }
        let targets = renderer
            .pbr
            .as_mut()
            .ok_or_else(|| invalid("missing surface targets"))?;
        // Ray queries need normals before shaded HDR. Emit both RR guides in
        // that prepass so no material atlas or graph is evaluated a second
        // time for either guide. Ordinary views keep a single attachment.
        if rr && targets.guides.is_none() {
            targets.guides = Some(Rc::new(
                ctx.adapter
                    .graphics_surface(
                        graphics::SurfaceKey {
                            size,
                            samples: 1,
                            program,
                            blend: false,
                            hdr: false,
                            guides: true,
                        },
                        &ctx.pipelines,
                    )
                    .map_err(NativeError::Recording)?,
            ));
        } else if !rr {
            targets.guides = None;
        }
        let aa = if temporal {
            AntiAliasing::Off
        } else {
            renderer.post.mode()
        };
        let fx = if renderer.debug == super::DebugView::Lit {
            renderer.effects
        } else {
            Effects::default()
        };

        let mut ids = renderer
            .post
            .prepare_motion(draws.iter().map(|d| (d.motion_id, d.model)))?;
        // Unlit and debug fragments exit before consulting any light maps.
        // Camera depth is still needed for reprojection and alpha peeling.
        let shading = (!all_unlit || sea_visible) && renderer.debug == super::DebugView::Lit;
        let mut rays = renderer.rays.as_mut().filter(|_| shading || rr);
        stats.shadows = shading && lighting.shadow.is_some();
        let particle_bytes = renderer.particles.prepare(ctx, display, lit)?;
        let curve_bytes = renderer.curves.prepare(ctx, output, lit)?;
        let needs = [
            stats.shadows,
            shading && background,
            scaled
                || sky_visible
                || rays.is_some()
                || fx.enabled()
                || particle_bytes > 0
                || curve_bytes > 0
                || aa.temporal()
                || (stats.shadows && (rig.quality.contact_length > 0. || header[102][0] > 0.))
                || (shading && (self.contact_radius > 0. || fx.gtao > 0.))
                || transparent,
            mirror.is_some(),
        ];
        let samples = self.msaa.samples();
        let animated = warp;
        if animated && targets.warp.is_none() {
            let surface = ctx
                .adapter
                .graphics_surface(
                    graphics::SurfaceKey {
                        guides: false,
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
        renderer.post.set_warp(warp.clone())?;
        let coverage = if temporal || transparent || sky_visible || fx.enabled() {
            1
        } else {
            samples
        };
        if fx.enabled() || sky_visible || temporal {
            let key = effects::Key::new(
                fx,
                samples,
                aa.temporal(),
                animated,
                transparent,
                // Fog can scatter an environment even for transparent exports.
                // Background coverage stays independent in header[94].x.
                sky_visible || (fx.fog > 0. && (sky_key.is_some() || rig.environment.is_some())),
                (rr, resolution),
            );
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
        targets.prepare(ctx, needs, coverage, layout.edge)?;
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
                + needs[1..].iter().copied().map(u64::from).sum::<u64>() * 4
                + targets.effects.as_ref().map_or(0, effects::Filters::bytes))
            + renderer
                .post
                .attachment_bytes(aa, u64::from(size[0]) * u64::from(size[1]))
                .ok_or_else(|| invalid("view attachment byte count overflow"))?
            + u64::from(stats.shadows) * u64::from(layout.edge).pow(2) * 4
            + aa.lookup_bytes()
            + targets
                .effects
                .as_ref()
                .map_or(0, effects::Filters::display_bytes)
            + particle_bytes
            + curve_bytes;
        if stats.meshlets > 0 {
            stats.hierarchical_z = needs[2] && samples == 1;
        }
        let plan = if let Some(n) = capacity.filter(|_| draws.iter().any(|d| !d.virtualized())) {
            stats.gpu_visibility = true;
            stats.hierarchical_z = needs[2] && samples == 1;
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
        if let Some(field) = irradiance {
            stats.surface_bytes += u64::from(field.size[1] / 4) * (2 * 400 + 384) * 16;
        }
        if sea_visible {
            if renderer.ocean.is_none() {
                renderer.ocean = Some(ocean::Field::new(ctx)?);
            }
            sea = renderer.ocean.as_ref().map(|o| o.surface.clone());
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
        // Only commit a new key once every recording succeeded. A partial
        // submission may already have modified the previous atlas.
        let key = if targets.shadow.is_some() && stats.lod_candidates == 0 {
            shadows::Snapshot::capture(
                self,
                &draws,
                &table,
                cascades.as_ref(),
                shadow,
                plan.is_some(),
            )
        } else {
            None
        };
        let old = targets.shadow_key.take();
        if stats.shadows {
            stats.shadow_redrawn = projections;
            if let (Some(current), Some(previous)) = (&key, &old) {
                if current.reusable(previous) {
                    stats.shadow_redrawn = 0;
                } else if let Some(map) = &mut cascades {
                    if cfg!(any(feature = "dx12", feature = "vulkan")) {
                        current.invalidate(previous, map);
                    }
                    stats.shadow_redrawn = map.redraw.iter().filter(|b| **b).count();
                }
            }
            stats.shadow_cached = projections - stats.shadow_redrawn;
            stats.shadow_reused = stats.shadow_redrawn == 0;
        }
        let mut frame = Frame {
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            exact: std::cell::RefCell::default(),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            visibility: std::cell::Cell::new(None),
            ctx,
            plan,
            table,
            draws,
            // A depth-only shadow pass binds the original environment as
            // a placeholder. It must not transition any generated sky image.
            sky,
            cloud_view: cloud_view.as_ref(),
            sea: sea.as_ref(),
            wakes: rig.ocean.wakes,
            irradiance,
            rays: None,
            camera,
            shadow,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            lod_jitter: if temporal || aa.temporal() {
                let [x, y, ..] = renderer.post.jitter();
                [x, y]
            } else {
                [0.; 2]
            },
            shadow_tile: layout.tile,
            cascades,
            targets,
        };
        let mut coverage = None;
        let submissions = super::record_passes(|submissions| {
            if !stats.shadow_reused
                && let Some((_, texture)) = &targets.shadow
            {
                submissions.push(self.pass(&frame, Stage::Shadow, texture)?);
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
            if let Some(o) = &mut renderer.ocean
                && let Some(work) = o.update(ctx, rig.ocean)?
            {
                submissions.push(work);
            }
            if let (Some(camera), Some(out)) = (mirror, &targets.planar) {
                submissions.push(self.reflection(&mut frame, camera, out)?);
            }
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
                (Stage::Background, &targets.background),
            ] {
                if let Some(output) = output {
                    submissions.push(self.pass(&frame, stage, output)?);
                }
            }
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            if stats.shadows
                && frame.table[0][102][0] > 0.
                && targets.depth.is_some()
                && (!stats.shadow_reused || targets.shadow_hits.get().0 == 0)
            {
                submissions.push(shadows::demand::record(&frame, generation)?);
            }
            let scene_target = renderer.curves.input().unwrap_or(target);
            let resolved = renderer.post.destination(scene_target);
            let output = renderer.particles.input().unwrap_or(resolved);
            let chain = targets.effects.as_ref();
            let color = chain.map_or(output, |t| &t.hdr);
            let normals = chain.and_then(|e| e.normals.as_ref());
            if let Some(trace) = rays.as_deref_mut() {
                let own = trace.prepare(ctx, normals.is_none())?;
                let map = normals
                    .or(own.as_ref())
                    .ok_or_else(|| invalid("missing ray normals"))?;
                submissions.push(self.pass_outputs(
                    &frame,
                    Stage::Normals,
                    map,
                    trace.albedos(),
                )?);
                let depth = targets
                    .depth
                    .as_ref()
                    .ok_or_else(|| invalid("missing ray depth"))?;
                let jitter = renderer.post.jitter();
                let guides = crate::native::runtime::reconstruction::Camera {
                    view: view.camera.to_cols_array(),
                    projection: glam::camera::rh::proj::directx::perspective(
                        view.vertical_fov,
                        display[0] as f32 / display[1] as f32,
                        view.near,
                        view.far,
                    )
                    .to_cols_array(),
                    jitter: if temporal || aa.temporal() {
                        [-jitter[0], -jitter[1]]
                    } else {
                        [0.; 2]
                    },
                };
                let (image, work) = trace.trace(
                    ctx,
                    &mut frame.table[0],
                    (depth, map, frame.sea),
                    guides,
                    if stats.meshlets > 0 || stats.simplified > 0 {
                        self.max_error_pixels
                    } else {
                        0.
                    },
                )?;
                stats.surface_bytes += trace.bytes();
                frame.rays = Some(image);
                submissions.push(work);
            } else if let Some(map) = normals {
                submissions.push(self.pass(&frame, Stage::Normals, map)?);
            }
            if let Some(buffers) = &targets.transparent {
                let params = transparency::Resolve {
                    layers,
                    exposure: lighting.exposure,
                    all_unlit,
                };
                buffers.render(self, &frame, color, params, submissions)?;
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
                        all_unlit,
                        ids: ids.as_ref(),
                        post: &renderer.post,
                        rays: rays.as_deref(),
                        index,
                    },
                    output,
                )?;
                submissions.push(batch.submit()?.measured("Post effects", start, 0));
            }
            let display_depth = chain
                .and_then(effects::Filters::display_depth)
                .or(targets.depth.as_ref());
            if particle_bytes > 0 {
                let depth = display_depth.ok_or_else(|| invalid("missing particle depth"))?;
                submissions.push(renderer.particles.draw(
                    ctx,
                    if scaled { projection } else { camera },
                    depth,
                    resolved,
                )?);
            }
            if aa != AntiAliasing::Off {
                let start = std::time::Instant::now();
                let mut batch = NativeShaderBatch::new(ctx);
                let input = batch.import_texture(resolved)?;
                let depth = batch.import_texture(targets.depth.as_ref().unwrap_or(color))?;
                if frame.sea.is_some() && frame.table[0][12][1] > rig.ocean.level {
                    renderer.post.water(camera, rig.ocean.level);
                }
                let stable = if renderer.post.thin_geometry
                    && frame.rays.is_none()
                    && aa.temporal()
                    && particle_bytes == 0
                    && !animated
                {
                    frame.coverage(self.atlas, projection, rig.ocean)
                } else {
                    None
                };
                renderer.post.record(
                    &mut batch,
                    input,
                    super::aa::Depth::Private(depth),
                    scene_target,
                    stable,
                )?;
                submissions.push(batch.submit()?.measured("Anti-aliasing", start, 0));
                coverage = stable;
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
        if aa.temporal() {
            renderer.post.commit_private_depth(
                targets
                    .depth
                    .as_mut()
                    .ok_or_else(|| invalid("missing temporal depth"))?,
                coverage,
            );
        }
        targets.shadow_key = key;
        targets.shadow_residency = residency;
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
        self.pass_outputs(f, stage, out, None)
    }

    fn pass_outputs(
        &self,
        f: &Frame<'_>,
        stage: Stage,
        out: &NativeTexture,
        guides: Option<&[NativeTexture; 2]>,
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
        let guides = if let Some([a, b]) = guides {
            Some([
                batch
                    .import_texture_inner(a, false)
                    .map_err(NativeError::Recording)?,
                batch
                    .import_texture_inner(b, false)
                    .map_err(NativeError::Recording)?,
            ])
        } else {
            None
        };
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
        let shading = matches!(
            stage,
            Stage::Color | Stage::Opaque | Stage::Background | Stage::Layer(_)
        );
        let shadow = if shading {
            import(f.targets.shadow.as_ref().map_or(f.sky, |(_, t)| t))?
        } else {
            sky
        };
        let background = if shading && stage != Stage::Background {
            import(f.targets.background.as_ref().unwrap_or(f.sky))?
        } else {
            sky
        };
        let z = if shading || matches!(stage, Stage::LayerDepth(_) | Stage::Normals) {
            import(f.targets.depth.as_ref().unwrap_or(f.sky))?
        } else {
            sky
        };
        let layer = match stage {
            Stage::Layer(i) | Stage::LayerDepth(i) => i,
            _ => 0,
        };
        // Peeling and opaque lighting never run in the same draw. Slot 6
        // holds the preceding depth layer or the filtered secondary rays.
        let prior = if matches!(stage, Stage::Opaque | Stage::Color)
            && let Some(map) = &f.rays
        {
            import(map)?
        } else if layer == 0 {
            sky
        } else {
            let peel = f
                .targets
                .transparent
                .as_ref()
                .ok_or_else(|| invalid("missing layer depth"))?;
            import(&peel.z[usize::from((layer - 1) % 2)])?
        };
        // Only radiance passes sample the baked field.
        let rows = if shading {
            f.table.as_slice()
        } else {
            &f.table[..=self.materials.len()]
        };
        let dynamic = f.irradiance.filter(|_| shading);
        let height = rows.len() as u32 + dynamic.map_or(0, |map| map.size[1]);
        let mut data = bytemuck::cast_slice(rows).to_vec();
        data.resize(size_of::<Row>() * height as usize, 0);
        let table = batch
            .float_table([WIDTH as u32, height], data)
            .map_err(NativeError::Recording)?;
        // Preserve the material binding layout. Copy the resident irradiance
        // atlas directly after the last material, in the same command stream.
        if let Some(field) = dynamic {
            let source = batch
                .import_texture(field)
                .map_err(NativeError::Recording)?;
            batch
                .copy_texture(crate::native::runtime::compute::TextureCopy {
                    source,
                    destination: table,
                    source_origin: [0; 3],
                    destination_origin: [0, rows.len() as u32, 0],
                    extent: [field.size[0], field.size[1], 1],
                })
                .map_err(NativeError::Recording)?;
        }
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
                    Stage::Shadow | Stage::Background => m.blend || m.transmission > 0.,
                    Stage::Depth | Stage::Normals | Stage::Opaque => m.blend,
                    Stage::Layer(_) | Stage::LayerDepth(_) => !m.blend,
                    Stage::Color | Stage::Object | Stage::Warp => false,
                };
                if skip {
                    continue;
                }
                let stream = d
                    .stream
                    .map(|s| batch.import_texture(s).map_err(NativeError::Recording))
                    .transpose()?;
                let prior = d
                    .previous
                    .filter(|_| stage == Stage::Warp)
                    .map(|p| batch.import_texture(p).map_err(NativeError::Recording))
                    .transpose()?;
                let projections: &[Mat4] = if stage == Stage::Shadow {
                    f.cascades
                        .as_ref()
                        .map_or_else(|| std::slice::from_ref(&f.shadow), |m| m.atlas.as_slice())
                } else {
                    std::slice::from_ref(&f.camera)
                };
                for (split, projection) in projections.iter().enumerate() {
                    if stage == Stage::Shadow
                        && f.cascades.as_ref().is_some_and(|m| !m.redraw[split])
                    {
                        continue;
                    }
                    let clip = *projection * d.model;
                    if !clip.is_finite() {
                        return Err(invalid("cascade projection overflow"));
                    }
                    // The atlas transform moves a split into one quadrant. Cull
                    // against its original projection before that remapping.
                    if d.stream.is_none() {
                        let cull = match (stage, &f.cascades) {
                            (Stage::Shadow, Some(cascades)) => cascades.clip[split] * d.model,
                            _ => clip,
                        };
                        if d.mesh.bounds.outside(cull) {
                            continue;
                        }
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
                            if stage == Stage::Shadow && f.cascades.is_some() {
                                (split + 1) as f32
                            } else if stage == Stage::Object {
                                (slot + 1) as f32
                            } else {
                                stage.auxiliary(
                                    f.targets.depth.is_some() && self.msaa.samples() == 1,
                                )
                            },
                        ],
                    ];
                    // One camera-space winner image feeds depth, IDs, guides,
                    // rigid motion and color. Mirrors and lights use different projections.
                    #[cfg(any(feature = "dx12", feature = "vulkan"))]
                    if let Some((base, _)) = d.stream_base
                        && let Some(s) = d.mesh.stream()
                        && let Some(target) = &f.targets.visible
                        && !matches!(stage, Stage::Shadow | Stage::Background)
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
                            Stage::Depth
                                | Stage::Object
                                | Stage::Warp
                                | Stage::Normals
                                | Stage::Color
                                | Stage::Opaque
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
            // Depth-only caster ties write identical depth. Keep the authored
            // order for colour, transparency, picking and motion IDs.
            if stage == Stage::Shadow {
                draws.sort_unstable_by_key(|d| Rc::as_ptr(&d.geometry));
            }
        }
        let surface = match stage {
            Stage::Normals if guides.is_some() => f
                .targets
                .guides
                .as_ref()
                .ok_or_else(|| invalid("missing reconstruction attachments"))?,
            Stage::Shadow => {
                &f.targets
                    .shadow
                    .as_ref()
                    .ok_or_else(|| invalid("missing shadow atlas"))?
                    .0
            }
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
            guides,
            indirect: None,
            meshlet_args: None,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            regions: if stage == Stage::Shadow {
                f.cascades.as_ref().map_or_else(Vec::new, |m| {
                    m.regions(f.table[0][83][0] as u32, f.table[0][92][0] as u32)
                })
            } else {
                Vec::new()
            },
            surface: Rc::clone(surface),
            lighting: Some(graphics::Lighting {
                inputs: [table, sky, shadow, background, z, prior],
                pages: blocks.then_some(bindings),
            }),
            draws,
            target,
        };
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let feedback = {
            let hiz = matches!(stage, Stage::Normals | Stage::Color | Stage::Opaque)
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
            Stage::Shadow => "Shadow atlas",
            Stage::Depth => "Depth",
            Stage::Object => "Motion IDs",
            Stage::Warp => "Deformation motion",
            Stage::Background if f.table[0][97][1] > 0. => "Planar reflection",
            Stage::Background => "Refraction source",
            Stage::Color => "Lighting",
            Stage::Opaque => "Opaque HDR",
            Stage::Layer(_) => "Transparent layer",
            Stage::LayerDepth(_) => "Peel depth",
            Stage::Normals if guides.is_some() => "Reconstruction guides",
            Stage::Normals => "Normals",
        };
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let label = if merged {
            match stage {
                Stage::Depth => "Visibility + depth",
                Stage::Object => "Visibility + motion IDs",
                Stage::Warp => "Visibility + deformation motion",
                Stage::Normals if guides.is_some() => "Visibility + reconstruction guides",
                Stage::Normals => "Visibility + normals",
                Stage::Background => "Visibility + refraction source",
                Stage::Color => "Visibility + lighting",
                Stage::Opaque => "Visibility + opaque HDR",
                _ => unreachable!("shadows precede camera visibility and layers follow opaque"),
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
