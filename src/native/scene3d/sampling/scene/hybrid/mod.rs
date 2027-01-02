//! Hybrid lighting for the same PBR meshes and emitters as Path.
use super::{Light, LightKind, Result, invalid};
use crate::scene3d::pbr;
pub(in crate::native::scene3d) mod program;
pub(super) mod software;
mod tree;
pub(in crate::native::scene3d) use software::Source;
mod filters;
mod quality;
mod settings;
pub use crate::native::runtime::reconstruction::nrd_sdk::tuning::*;
pub use filters::*;
pub use quality::*;
pub use settings::*;

use super::{
    GpuEnvironment, GpuLights, GpuVisibility, MeshLight, PaletteChange, PrimaryCamera, QueryCache,
    SamplingDevice, raster::Raster,
};
use crate::scene3d::{
    Mat4, SceneFrame, SceneStats, View, aa, passes::display as output, record_passes,
};
use crate::{NativeContext, NativeTexture, ShaderTextureFormat};
use std::rc::{Rc, Weak};
pub(in crate::native::scene3d) mod emitters;
mod frame;
pub(in crate::native::scene3d) mod nrc;
pub(in crate::native::scene3d) mod orca_sharc;
pub(in crate::native::scene3d) mod restir_gi;

/// What actually ran. A surface that cannot be rasterized with exact primitive
/// ownership can use a camera query while retaining hybrid lighting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    pub intersection: Intersection,
    pub rasterized: bool,
    /// Internal shading and output dimensions, in pixels.
    pub shading_size: [u32; 2],
    pub output_size: [u32; 2],
    /// Whether this device and runtime can build opacity micromaps.
    pub opacity_micromaps_supported: bool,
    /// Triangles with an attached micromap. Counts each shared BLAS once,
    /// not the number of visible placements or rays that skipped an alpha test.
    pub opacity_mapped_triangles: u64,
    pub history_valid: bool,
    pub frame: u32,
    pub shadows: Denoiser,
    pub specular: Denoiser,
    /// Active filter for reservoir-sampled diffuse lighting.
    pub diffuse: Denoiser,
    /// The selected diffuse GI signal was generated with the RTXDI GI SDK.
    pub restir_gi: bool,
    /// Which adaptive work types were available in this frame's graph.
    pub adaptive_work: AdaptiveWork,
    /// The selected diffuse GI signal uses the combined ORCA and `SHaRC` cache.
    pub orca_sharc: bool,
    /// The NVIDIA neural cache was available and recorded for this frame.
    pub nrc: bool,
    /// Alternating diffuse NRC samples are active for this frame.
    pub nrc_checkerboard: bool,
    pub anti_aliasing: AntiAliasing,
    /// Active upscaler provider (major, minor, patch). Absent for other
    /// modes and when the provider does not identify its version.
    pub fsr_version: Option<[u32; 3]>,
}

/// One renderer per independent camera.
///
/// It does not allocate a Path film, ray
/// reconstruction guides or a second device. Dropping the renderer retires
/// only its own caches. Existing frame tickets own their outstanding leases.
pub struct Renderer {
    device: SamplingDevice,
    environment: Option<GpuEnvironment>,
    state: Option<Viewport>,
    report: Option<Report>,
    resolution: crate::scene3d::resolution::Resolution,
}

#[derive(Clone, Copy)]
pub(super) enum World<'a> {
    Device(&'a super::QueryView),
    Compute(&'a software::Scene),
}
impl<'a> World<'a> {
    pub(super) fn bound(self) -> &'a dyn super::TraceScene {
        match self {
            Self::Device(v) => v,
            Self::Compute(v) => v,
        }
    }
    const fn parent(self) -> Option<&'a Weak<()>> {
        match self {
            Self::Device(v) => v.geometry_parent.as_ref(),
            Self::Compute(v) => v.parent.as_ref(),
        }
    }
    pub(super) fn triangles(self) -> u64 {
        match self {
            Self::Device(v) => v.triangle_count(),
            Self::Compute(v) => v.triangles,
        }
    }
}

struct Viewport {
    software: Option<software::Scene>,
    key: Option<Light>,
    size: [u32; 2],
    shading_size: [u32; 2],
    settings: Settings,
    index: u32,
    previous: Option<Previous>,
    queries: QueryCache,
    raster: Option<Raster>,
    hits: GpuVisibility,
    lights: GpuLights,
    emitters: Vec<MeshLight>,
    display: output::Display,
    render: frame::Lighting,
}

struct Previous {
    matrix: Mat4,
    jitter: [f32; 2],
    scene: Weak<()>,
}

impl Renderer {
    #[must_use]
    pub fn new(ctx: &NativeContext) -> Self {
        Self {
            device: SamplingDevice::new(ctx),
            environment: None,
            state: None,
            report: None,
            resolution: crate::scene3d::resolution::Resolution::default(),
        }
    }
    /// Set a scene-linear world on the renderer device. None restores the
    /// constant environment in the frame settings.
    /// # Errors
    /// A texture cannot cross devices.
    pub fn set_environment(&mut self, environment: Option<GpuEnvironment>) -> Result<()> {
        if environment
            .as_ref()
            .is_some_and(|e| !e.on_device(&self.device.context))
        {
            return Err(invalid("foreign hybrid environment"));
        }
        if let Some(state) = &mut self.state {
            state
                .lights
                .set_viewport_environment(environment.clone(), state.settings.environment)?;
        }
        self.environment = environment;
        self.reset();
        Ok(())
    }
    /// Invalidate temporal state without freeing meshes or compiled shaders.
    pub fn reset(&mut self) {
        if let Some(state) = &mut self.state {
            state.previous = None;
            state.index = 0;
            state.display.reset_exposure();
        }
        self.report = None;
    }

    #[must_use]
    pub const fn report(&self) -> Option<Report> {
        self.report
    }

    /// Scene-linear result before exposure and the display transform.
    #[must_use]
    pub fn linear(&self) -> Option<&NativeTexture> {
        self.report?;
        self.state.as_ref().map(|v| v.render.output())
    }

    /// Record the frame on the target's queue. No shared frame history
    /// survives a failed submission, including partially recorded frames.
    /// # Errors
    /// Invalid settings, incompatible devices, unsupported geometry, or GPU errors.
    pub fn render(
        &mut self,
        scene: &pbr::Scene<'_>,
        target: &NativeTexture,
        view: View,
        settings: impl std::borrow::Borrow<Settings>,
        lamps: &[Light],
    ) -> Result<SceneFrame> {
        let result = self.draw(scene, target, view, settings.borrow(), lamps);
        if result.is_err() {
            self.reset();
        }
        result
    }
    fn draw(
        &mut self,
        scene: &pbr::Scene<'_>,
        target: &NativeTexture,
        view: View,
        settings: &Settings,
        lamps: &[Light],
    ) -> Result<SceneFrame> {
        settings.validate()?;
        let size = target.size;
        if target.array
            || target.format != ShaderTextureFormat::Rgba8Unorm
            || !self.device.context.shares_device(&target.context)
            || size.contains(&0)
        {
            return Err(invalid("invalid hybrid destination"));
        }
        let requested = settings
            .intersection
            .resolve(self.device.supports_ray_queries())?;
        // Empty acceleration structures are not portable. The empty
        // software tree only executes the sky path.
        let backend = if scene.instances.is_empty() {
            Intersection::Software
        } else {
            requested
        };
        let (key, rest) = settings.direct.key.split(lamps)?;
        let vp = view.matrices(size)?;
        // Keep the user's choice in the history key. Different presets can
        // resolve to the same native TSR frame when an SDK is unavailable.
        let mut effective = *settings;
        if settings.restir_gi.is_some()
            && (backend != Intersection::Hardware
                || !crate::native::runtime::program_shader::dxc::rtxdi_gi_available())
        {
            effective.restir_gi = None;
        }
        let shading_size = match settings.anti_aliasing {
            AntiAliasing::SuperResolution(request) if settings.temporal() => {
                self.resolution.select(request);
                let plan = self.resolution.plan(&self.device.context, size, true);
                if !plan.active() {
                    // Never inherit a custom TSR percentage when a vendor
                    // feature is missing. Keep the native image in that case.
                    effective.anti_aliasing = AntiAliasing::Tsr;
                    effective.tsr_scale = 1.;
                }
                plan.input
            }
            _ => settings.input_size(size),
        };
        if self
            .state
            .as_ref()
            .is_none_or(|state| state.size != size || state.shading_size != shading_size)
        {
            self.state = Some(Viewport::new(
                &self.device,
                size,
                shading_size,
                settings,
                self.environment.clone(),
            )?);
        }
        let state = self
            .state
            .as_mut()
            .ok_or_else(|| invalid("missing hybrid viewport"))?;
        let ctx = &self.device.context;
        if settings.environment != state.settings.environment && self.environment.is_none() {
            state
                .lights
                .set_viewport_environment(None, settings.environment)?;
        }
        let palette = state.hits.sync_palette(scene, false)?;
        let world = if backend == Intersection::Software {
            World::Compute(software::Scene::prepare(&mut state.software, ctx, scene)?)
        } else {
            state.software = None;
            // Structural edits can preserve motion for unchanged rigid
            // instances. QueryCache remaps them by motion ID and mesh.
            state.queries.stream_rigid = effective.temporal();
            World::Device(scene.transport_queries(&mut state.queries)?)
        };
        let query = world.bound();
        if !state.render.prepare_nrc(
            &self.device,
            world,
            shading_size,
            effective.nrc.is_some(),
            settings.generation,
            settings.nrc_streaming_bounds,
        )? {
            effective.nrc = None;
        }
        let material = state.hits.hybrid_palette()?;
        // Slot and material numbers in compact G-buffers are always lossless.
        // An authored point program can change a lobe even with the same atlas.
        let storage = program::SurfaceLayout::select(
            query.instances().len(),
            scene.materials.len(),
            material.standard && material.point_dielectric && material.program.is_none(),
        );
        let transmitting = material.has_glass
            && settings
                .reflections
                .is_some_and(|r| r.transmission_layers > 0);
        let replace_primary = settings.view == ViewMode::Beauty
            && settings.reflections.is_some()
            && effective.pixel_gi()
            && transmitting
            && settings.diffuse.requests_nrd()
            && settings.specular.requests_nrd()
            && crate::native::runtime::reconstruction::nrd_sdk::available(
                crate::native::runtime::reconstruction::nrd_sdk::Signal::Diffuse,
                &settings.filters.nrd,
            )
            && crate::native::runtime::reconstruction::nrd_sdk::available(
                crate::native::runtime::reconstruction::nrd_sdk::Signal::Specular,
                &settings.filters.nrd,
            );
        state
            .hits
            .set_pose_retention(replace_primary && matches!(world, World::Device(_)));
        let layout_changed =
            state
                .render
                .configure_surfaces(&self.device, shading_size, storage)?;
        let changed = state.lights.update(&rest)?;
        state
            .lights
            .sync_material_lights(scene, &mut state.emitters)?;
        state
            .display
            .update(ctx, size, settings.display, settings.metering)?;
        // The directional key is evaluated again at every receiver and is
        // never part of the reservoir's emitter ID space. Animating the sun
        // must not keep restarting all temporal filters on their first frame.
        if layout_changed
            || changed
            || state.key.is_some() != key.is_some()
            || palette != PaletteChange::Unchanged
            || !settings.shares_history(&state.settings)
        {
            state.previous = None;
            state.index = 0;
        }
        state.settings = *settings;
        state.key = key;
        let projection = vp * view.camera.inverse();
        let (vp, jitter) = if settings.temporal() {
            aa::film_jitter(
                vp,
                shading_size,
                state.index,
                aa::NATIVE_PHASES * if shading_size == size { 1 } else { 4 },
            )
        } else {
            (vp, [0.; 2])
        };
        let camera = PrimaryCamera {
            view_projection: vp,
            mask: super::CAMERA_MASK,
            generation: settings.generation,
            ..Default::default()
        };
        let mut rasterized = false;
        let previous = state.previous.as_ref().filter(|prev| {
            prev.scene.ptr_eq(&Rc::downgrade(query.identity()))
                || world
                    .parent()
                    .is_some_and(|parent| prev.scene.ptr_eq(parent))
        });
        let input = frame::Input {
            world,
            basic_vertices: matches!(world, World::Device(q) if q.stream_slots == 0 && q.vertex_fetch != super::VertexFetch::General),
            properties: (storage == program::SurfaceLayout::Constant).then_some(scene.materials),
            view,
            projection,
            primary: camera,
            jitter,
            previous,
            key,
            output_size: size,
            settings: &effective,
            index: state.index,
            lights: &state.lights,
        };
        let submissions = record_passes(|jobs| {
            rasterized = state.hits.hybrid_primary(
                world,
                camera,
                previous.map(|p| p.matrix),
                &mut state.raster,
                jobs,
            )?;
            state.render.run(&input, &state.hits, jobs)?;
            output::submit(
                &state.display,
                ctx,
                state.render.output(),
                settings.exposure,
                target,
                jobs,
                true,
            )
        })?;
        let stats = SceneStats {
            triangles: world.triangles(),
            gpu_visibility: rasterized,
            surface_bytes: state.render.bytes()
                + match world {
                    World::Compute(s) => s.bytes(),
                    World::Device(_) => 0,
                }
                + u64::from(shading_size[0])
                    * u64::from(shading_size[1])
                    * (64 + if rasterized { 12 } else { 0 }),
            ..Default::default()
        };
        self.report = Some(Report {
            intersection: backend,
            rasterized,
            shading_size,
            output_size: size,
            history_valid: previous.is_some(),
            frame: state.index,
            opacity_micromaps_supported: self.device.supports_opacity_micromaps(),
            opacity_mapped_triangles: match world {
                World::Device(q) => q.opacity_mapped_triangles(),
                World::Compute(_) => 0,
            },
            shadows: state.render.active[0],
            specular: state.render.active[1],
            diffuse: state.render.active[2],
            restir_gi: effective.restir_gi.is_some(),
            adaptive_work: state.render.adaptive_work(&effective),
            orca_sharc: settings.orca_sharc.is_some(),
            nrc: effective.nrc.is_some(),
            nrc_checkerboard: state.render.nrc_checkerboard(),
            anti_aliasing: state.render.anti_aliasing(),
            fsr_version: state.render.fsr_version(),
        });
        state.previous = Some(Previous {
            matrix: vp,
            jitter: input.jitter,
            scene: Rc::downgrade(query.identity()),
        });
        state.index = state.index.wrapping_add(1);
        Ok(SceneFrame { submissions, stats })
    }
}
impl Viewport {
    fn new(
        device: &SamplingDevice,
        size: [u32; 2],
        shading_size: [u32; 2],
        settings: &Settings,
        environment: Option<GpuEnvironment>,
    ) -> Result<Self> {
        let mut hits = GpuVisibility::for_hybrid(device, shading_size)?;
        let queries = QueryCache::new(device);
        #[cfg(feature = "dx12")]
        let queries = {
            let mut queries = queries;
            queries.moving = Some(rustc_hash::FxHashSet::default());
            queries
        };
        hits.enable_motion();
        let mut lights = GpuLights::new(device, &[])?;
        lights.set_viewport_environment(environment, settings.environment)?;
        Ok(Self {
            size,
            shading_size,
            settings: *settings,
            index: 0,
            previous: None,
            software: None,
            key: None,
            queries,
            raster: None,
            hits,
            lights,
            emitters: Vec::new(),
            display: output::Display::new(
                &device.context,
                size,
                settings.display,
                settings.metering,
            )?,
            render: frame::Lighting::new(device, shading_size)?,
        })
    }
}
