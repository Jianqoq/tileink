//! A viewport owns the complete ray frame, including independent history,
//! optional reconstruction and the final display transform. Only mesh data
//! and the native device are shared between views.
use super::super::{
    aa, record_passes,
    sampling::{SamplingDevice, scene::*},
};
use super::{Renderer3D, Scene, SceneFrame, SceneStats, View, invalid};
use crate::{NativeContext, NativeError, NativeSubmission, NativeTexture, ShaderTextureFormat};
use std::time::Instant;

mod frame_graph;
mod layers;
mod meter;
pub use meter::{EyeAdaptation, RayMetering};
pub(in crate::native::scene3d) mod output;
mod progressive;
use super::plugins::{Chain, RayMotion, RayPlan, RayPlugin};
use frame_graph::{Output, PathGraph, Stage};
pub use layers::RayView;
pub use output::{RayDisplay, RayToneMap};
pub use progressive::{
    ProgressiveReference, ReconstructionPixel, ReferenceEvent, ReferencePixel, ReferencePreview,
    ReferenceReplay,
};
type Result<T> = std::result::Result<T, NativeError>;

/// Fraction of pixels receiving a stochastic lighting path per frame.
///
/// Camera visibility, primary emission and RR guides cover the entire tracing
/// input, independent of lighting rate. DLSS may scale that input separately.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RayLightingRate {
    #[default]
    Full,
    ThreeQuarters,
    Half,
    Quarter,
}

impl RayLightingRate {
    #[must_use]
    pub const fn percent(self) -> u32 {
        match self {
            Self::Full => 100,
            Self::ThreeQuarters => 75,
            Self::Half => 50,
            Self::Quarter => 25,
        }
    }

    #[must_use]
    pub const fn from_percent(percent: u32) -> Option<Self> {
        match percent {
            100 => Some(Self::Full),
            75 => Some(Self::ThreeQuarters),
            50 => Some(Self::Half),
            25 => Some(Self::Quarter),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Roulette, caustics, guiding and joint MIS are independent controls."
)]
pub struct RaySettings {
    pub mode: TransportMode,
    /// Native ray acceleration structures. Both modes keep the scene閳ユ獨 selected triangle detail.
    pub geometry: RayGeometry,
    /// Independent of the bottom-level geometry. Partitioned requires native PTLAS support.
    pub tlas: TlasPolicy,
    /// Allow analytic lights to illuminate surfaces through thin glass in Path mode.
    /// Enabled by default. Disabling this selects the ordinary visibility shader.
    pub thin_glass_direct_lighting: bool,
    /// Opt into compensated Russian roulette for Path.
    /// Starts after the first indirect hit, preserves camera SPP and the
    /// bounce limit, and can increase noise. Each glass transmission is
    /// protected only for its own segment. Disabled by default.
    /// Cache update paths always trace independently to the configured limit.
    pub path_roulette: bool,
    /// Path throughput at which continuation becomes certain when
    /// `path_roulette` is enabled. Lower thresholds keep more indirect
    /// samples. Must be positive, normal and at most one.
    pub roulette_threshold: f32,
    /// Paths per pixel. See `RayPlan::subpixel_visibility` for the film pattern.
    pub samples: u32,
    /// Optional sparse lighting for realtime 1 SPP RR. Lower rates can lose
    /// detail in motion. Full coverage is the default in every mode.
    pub lighting_rate: RayLightingRate,
    /// Restart temporal history for an independent image.
    pub single_frame: bool,
    pub bounces: u32,
    pub sampling: PathSampling,
    /// Predicted standard error in log2(1 + luminance). Zero disables early stopping.
    pub adaptive_target_error: f32,
    pub cache: RadianceCache,
    /// Request optional RTXGI NRC for full-coverage stratified 1 SPP Path.
    /// An explicit ORCA or `SHaRC` selection takes precedence.
    pub nrc: bool,
    pub filter: Option<RayFilter>,
    pub caustics: bool,
    pub caustic_branches: u32,
    pub path_guiding: bool,
    pub joint_mis: bool,
    /// Constant linear RGB fallback when no ray environment is assigned.
    pub environment: [f32; 3],
    /// Display-only exposure in stops, or compensation when automatic metering is enabled.
    pub exposure: f32,
}
impl Default for RaySettings {
    fn default() -> Self {
        Self {
            mode: TransportMode::Path,
            geometry: RayGeometry::Tileink,
            tlas: TlasPolicy::default(),
            thin_glass_direct_lighting: true,
            path_roulette: false,
            roulette_threshold: Self::DEFAULT_ROULETTE_THRESHOLD,
            samples: 1,
            lighting_rate: RayLightingRate::Full,
            single_frame: false,
            bounces: 4,
            sampling: PathSampling::Stratified,
            adaptive_target_error: GpuTransport::DEFAULT_ADAPTIVE_TARGET_ERROR,
            cache: RadianceCache::Native,
            nrc: false,
            filter: None,
            caustics: false,
            caustic_branches: 2,
            path_guiding: false,
            joint_mis: true,
            environment: [0.1; 3],
            exposure: 0.,
        }
    }
}
impl RaySettings {
    /// Preserves the original survival probability of four times throughput.
    pub const DEFAULT_ROULETTE_THRESHOLD: f32 = 0.25;

    /// Whether the path can share diffuse suffixes via ORCA or `SHaRC`.
    #[must_use]
    pub fn supports_radiance_cache(self) -> bool {
        self.mode == TransportMode::Path
            && self.samples == 1
            && self.bounces >= 2
            && self.sampling == PathSampling::Stratified
            && !self.caustics
            && !self.path_guiding
            && self.lighting_rate == RayLightingRate::Full
    }

    #[must_use]
    pub fn supports_orca(self) -> bool {
        self.supports_radiance_cache()
    }

    /// Can the current transport produce one feedback record per pixel?
    #[must_use]
    pub fn uses_nee_feedback(self) -> bool {
        self.mode == TransportMode::Path
            && self.sampling == PathSampling::Stratified
            && self.joint_mis
            && !self.caustics
            && !self.path_guiding
    }

    #[must_use]
    pub fn uses_path_roulette(self) -> bool {
        self.path_roulette && self.bounces >= 2 && self.mode == TransportMode::Path
    }

    // The instance histogram already used for frame statistics is a
    // conservative estimate, not a visibility test. Extend the film only
    // when there are more triangles than positions in a native jitter cycle.
    // RR uses one guide position per frame even for multiple lighting paths.
    fn dense_film(self, triangles: u64, pixels: u64) -> bool {
        self.filter == Some(RayFilter::Rtxpt(RayModel::F))
            && self.mode == TransportMode::Path
            && self.lighting_rate == RayLightingRate::Full
            && !self.single_frame
            && self.cache == RadianceCache::Native
            && !self.path_guiding
            && !self.caustics
            && self.sampling == PathSampling::Stratified
            && triangles > pixels.saturating_mul(u64::from(aa::NATIVE_PHASES))
    }

    fn primary_layout(self, plan: RayPlan, plugins: &[Box<dyn RayPlugin>]) -> PrimaryLayout {
        // RTXPT reconstructs motion from the actual path hit and retained
        // poses. The public hit atlas remains necessary for independent
        // screen-space consumers and adaptive or guided sampling.
        if self.mode == TransportMode::Path
            && (plan.motion == RayMotion::None
                || (plan.motion == RayMotion::Secondary
                    && !plan.split_signals
                    && !self.path_guiding
                    && self.sampling != PathSampling::Adaptive
                    && plugins
                        .iter()
                        .all(|p| !p.needs_primary_hits() && !p.needs_screen_materials())))
        {
            PrimaryLayout::Camera
        } else {
            PrimaryLayout::Full
        }
    }
    fn primary_source(self, plan: RayPlan) -> PrimarySource {
        let raw = plan.passes == 0 && plan.motion == RayMotion::None;
        // Only the private viewport can let a single Local invocation own
        // the camera sample. External passes can read neighbouring
        // pixels, so they retain their ordinary visibility.
        if self.mode == TransportMode::Path
            && raw
            && self.samples == 1
            && self.bounces >= 2
            && self.sampling == PathSampling::Stratified
            && !self.path_guiding
            && !self.caustics
        {
            PrimarySource::InlinePath
        } else {
            PrimarySource::Rays
        }
    }

    fn validate(self) -> Result<()> {
        if !(1..=65536).contains(&self.samples)
            || !self.roulette_threshold.is_normal()
            || !(0.0..=1.0).contains(&self.roulette_threshold)
            || !self.adaptive_target_error.is_finite()
            || self.adaptive_target_error < 0.
            || self.bounces > 32
            || !matches!(self.caustic_branches, 2 | 4)
            || !(-20.0..=20.0).contains(&self.exposure)
            || self.environment.iter().any(|v| !v.is_finite() || *v < 0.)
            || self.mode == TransportMode::Reference
        {
            return Err(invalid("invalid live ray settings"));
        }
        if self.lighting_rate != RayLightingRate::Full
            && !(self.samples == 1
                && self.uses_nee_feedback()
                && self.cache == RadianceCache::Native)
        {
            return Err(invalid(
                "sparse lighting requires RR with one stratified, uncached Path sample and joint MIS",
            ));
        }
        if self.cache != RadianceCache::Native && !self.supports_radiance_cache() {
            return Err(invalid(
                "ORCA and SHaRC require full Local Path lighting, 1 stratified sample and at least two bounces",
            ));
        }

        Ok(())
    }
}
#[derive(Clone, Copy)]
enum SceneInput<'a> {
    Full(&'a Scene<'a>),
    Poses,
    // Already validated and prepared against the last full submission.
    Prepared,
}

#[derive(Clone, Copy)]
enum ResidentEdits<'a> {
    Poses,
    Transforms(&'a [(usize, glam::Mat4)]),
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    Meshes(&'a [(usize, &'a super::super::Mesh)]),
}

pub(in crate::native::scene3d) struct Viewport {
    settings: RaySettings,
    // Scene projection, reference sampling and display use output pixels.
    // Visibility, radiance, jitter and RR inputs use film.input.
    size: [u32; 2],
    film: crate::native::scene3d::resolution::Plan,
    queries: QueryCache,
    mesh_lights: Vec<MeshLight>,
    hits: GpuVisibility,
    lights: GpuLights,
    transport: GpuTransport,
    plugins: Chain,
    graph: PathGraph,
    plan: RayPlan,
    screen_materials: bool,
    display: output::Display,
    view: RayView,
    probe: Option<layers::Probe>,
    film_phases: u32,
    index: u32,
    generation: u64,
    ready: bool,
    resident: bool,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    selection: Option<super::virtual_geometry::shared::Selection>,
}
impl Viewport {
    fn new(
        device: &SamplingDevice,
        film: crate::native::scene3d::resolution::Plan,
        settings: RaySettings,
        environment: Option<GpuEnvironment>,
        plugins: &[Box<dyn RayPlugin>],
        display: output::Display,
        view: RayView,
    ) -> Result<Self> {
        let ctx = &device.context;
        let mut queries = QueryCache::new(device);
        queries.set_ray_geometry(settings.geometry)?;
        queries.policy.tlas = settings.tlas;
        queries.group_poses = settings.mode == TransportMode::Path;
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        {
            queries.monitor_poses = ctx.capabilities().gpu_timestamps;
        }
        // Keep the same rebuild age as resident GPU poses. A changed
        // deformation is not a set of CPU instance transform edits.
        queries.policy.pose_top_refits = Some(queries.policy.max_refits);
        let plan = RayPlan::resolve(settings, plugins)?;
        let layout = settings.primary_layout(plan, plugins);
        let size = film.output;
        let mut hits = GpuVisibility::for_view(device, film.input, layout)?;
        match plan.motion {
            RayMotion::Secondary => hits.enable_secondary_motion(),
            RayMotion::Primary => hits.enable_motion(),
            RayMotion::None => {}
        }
        let mut transport = GpuTransport::new(&hits)?;
        transport.joint_mis = settings.joint_mis;
        transport.caustic_branches = settings.caustic_branches;
        transport.path_guiding = settings.path_guiding;
        transport.capture_chunks(true);
        transport.sampling = settings.sampling;
        transport.adaptive_target_error = settings.adaptive_target_error;
        transport.caustic_splitting = settings.caustics;
        transport.split_signals = plan.split_signals;
        let chain = Chain::new(ctx, film, settings.filter, plugins)?;
        let graph = PathGraph::new(Output::for_view(view, film.input != size), plan.passes)?;
        transport.rtxpt_guides = plan.motion == RayMotion::Secondary;
        transport.set_cache(plan.cache);
        transport.set_nrc(settings.nrc);
        transport.set_layers(view.needs_light_layers());
        let mut lights = GpuLights::new(device, &[])?;
        lights.set_viewport_environment(environment, settings.environment)?;
        Ok(Self {
            queries,
            mesh_lights: Vec::new(),
            lights,
            plugins: chain,
            graph,
            plan,
            // Only an explicit plugin request needs the full screen atlas.
            screen_materials: plan.motion != RayMotion::None
                && plugins.iter().any(|p| p.needs_screen_materials()),
            display,
            view,
            probe: None,
            size,
            film,
            settings,
            transport,
            hits,
            film_phases: aa::NATIVE_PHASES,
            index: 0,
            generation: 0,
            ready: false,
            resident: false,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            selection: None,
        })
    }
    pub(in crate::native::scene3d) const fn invalidate_rr_extent(&mut self) {
        if self.settings.filter.is_some() {
            self.resident = false;
        }
    }
    pub(in crate::native::scene3d) fn reset(&mut self) {
        self.index = 0;
        self.generation = self.generation.wrapping_add(1);
        self.ready = false;
        self.plugins.reset();
    }
    fn sync(&mut self, scene: &Scene<'_>, sources: &[Light]) -> Result<()> {
        let changed = self.hits.sync_palette(scene, self.screen_materials)?;
        let relit = self.lights.update(sources)?;
        self.lights
            .sync_material_lights(scene, &mut self.mesh_lights)?;
        if changed == PaletteChange::Emission
            && !relit
            && self.plan.motion == RayMotion::Secondary
            && self.settings.uses_nee_feedback()
        {
            // The new palette revision already invalidates emitter tables
            // and cache entries. The camera and surface guides still match.
            self.plugins.emission_changed();
            self.ready = false;
        } else if changed != PaletteChange::Unchanged {
            self.reset();
        } else if relit {
            self.relight();
        }
        Ok(())
    }
    fn relight(&mut self) {
        if self.settings.uses_nee_feedback() {
            // Invalidate accumulated color but retain camera correspondence
            // for the proposal table. A change of capacity resets that table.
            self.plugins.reset();
            self.ready = false;
        } else {
            self.reset();
        }
    }
    fn render(
        &mut self,
        input: SceneInput<'_>,
        target: &NativeTexture,
        view: View,
        sources: &[Light],
    ) -> Result<SceneFrame> {
        if let SceneInput::Full(scene) = input {
            self.sync(scene, sources)?;
        } else if self.lights.update(sources)? {
            self.relight();
        }
        let vp = view.matrices(self.size)?;
        let config = self.settings;
        self.transport.set_subpixel(self.plan.subpixel_visibility);
        let start = Instant::now();
        let screen_planes = if self.screen_materials { 13 } else { 0 };
        let query = match input {
            SceneInput::Full(scene) => scene.transport_queries(&mut self.queries)?,
            SceneInput::Prepared => self
                .queries
                .current_view()
                .ok_or_else(|| invalid("missing prepared ray scene"))?,
            SceneInput::Poses => {
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                {
                    let changes = match &mut self.selection {
                        Some(selection) => selection
                            .advance(view)
                            .ok_or_else(|| invalid("missing pose level for camera"))?,
                        None => Vec::new(),
                    };
                    self.queries.redirect_poses(&changes)?
                }
                #[cfg(feature = "metal")]
                self.queries.fixed_poses()?
            }
        };
        let pixels = u64::from(self.film.input[0]) * u64::from(self.film.input[1]);
        let triangles = query.triangle_count();
        // Choose once at the start of a sequence. A change of LOD during a
        // camera move must not switch the sample pattern under the filter.
        if self.index == 0 {
            self.film_phases = if config.dense_film(triangles, pixels) {
                aa::DENSE_PHASES
            } else {
                aa::NATIVE_PHASES
            };
        }
        let (matrix, jitter) = if self.plan.jitter && self.film.input != self.size {
            aa::jittered(vp, self.film.input, self.size, self.index)
        } else if self.plan.jitter {
            aa::film_jitter(vp, self.size, self.index, self.film_phases)
        } else {
            (vp, [0.; 2])
        };
        let camera = FilterCamera {
            view: view.camera,
            projection: vp * view.camera.inverse(),
            jitter: jitter.map(|x| -x),
            generation: self.generation,
        };
        let mut receiver_bytes = 0;
        let output = Output::for_view(self.view, self.film.input != self.size);
        let stages = self.graph.stages(output)?;
        let submissions = record_passes(|jobs| {
            for &stage in stages {
                match stage {
                    Stage::Visibility => {
                        let primary = PrimaryCamera {
                            view_projection: matrix,
                            generation: self.generation,
                            ..Default::default()
                        };
                        let mut source = config.primary_source(self.plan);
                        if source == PrimarySource::InlinePath
                            && !self.hits.inline_lighting_allowed(query, &self.lights)?
                        {
                            source = PrimarySource::Rays;
                        }
                        receiver_bytes = self.hits.submit(query, primary, source, jobs, start)?;
                    }
                    Stage::Transport => {
                        let start = Instant::now();
                        self.transport
                            .set_lighting_rate(config.lighting_rate.percent() / 25);
                        self.transport
                            .set_thin_glass_direct_lighting(config.thin_glass_direct_lighting);
                        self.transport.set_roulette(
                            config
                                .uses_path_roulette()
                                .then(|| config.roulette_threshold.recip()),
                        );
                        let job = self.transport.render(
                            query,
                            &self.hits,
                            &self.lights,
                            TransportSettings {
                                mode: config.mode,
                                frame: self.index,
                                rays: ReferenceSettings {
                                    samples: config.samples,
                                    max_bounces: config.bounces,
                                    ..Default::default()
                                },
                            },
                        );
                        let lighting = "Ray transport";
                        for j in self.transport.drain_chunks() {
                            jobs.push(j.measured(lighting, start, 0));
                        }
                        jobs.push(job?.measured(lighting, start, 0));
                        #[cfg(any(feature = "dx12", feature = "vulkan"))]
                        query.probe_poses(&target.context)?;
                    }
                    Stage::Filter(index) => {
                        self.plugins.submit_pass(
                            index,
                            &self.hits,
                            &self.transport,
                            camera,
                            jobs,
                        )?;
                    }
                    Stage::Inspect => {
                        let raw = self
                            .transport
                            .output()
                            .ok_or_else(|| invalid("missing path color"))?;
                        let view = self.view;
                        let input = layers::source(view, &self.transport, &self.plugins)?;
                        if self.probe.as_ref().is_none_or(|p| p.view != view) {
                            self.probe =
                                Some(layers::Probe::new(&target.context, self.size, view)?);
                        }
                        let probe = self
                            .probe
                            .as_ref()
                            .ok_or_else(|| invalid("missing diagnostic target"))?;
                        probe.submit(&target.context, raw, input, target, jobs)?;
                    }
                    Stage::Display => {
                        let color = match output {
                            Output::Beauty => self.plugins.output(&self.transport),
                            Output::Raw => self.transport.output(),
                            Output::DiagnosticColor => {
                                self.probe.as_ref().map(|probe| &probe.image)
                            }
                            Output::DiagnosticData => None,
                        }
                        .ok_or_else(|| invalid("missing path display input"))?;
                        output::submit(
                            &self.display,
                            &target.context,
                            color,
                            config.exposure,
                            target,
                            jobs,
                            true,
                        )?;
                    }
                }
            }
            Ok(())
        })?;
        self.index = self.index.wrapping_add(1);
        self.ready = true;
        let stats = SceneStats {
            triangles,
            ray_clusters: query.ray_clusters(),
            surface_bytes: self.transport.accumulation_bytes()
                + u64::from(self.probe.is_some()) * self.film.output_pixels() * 16
                // A scaled chain owns one RGBA16F RR result and one RGBA32F
                // composed output. All guides are still in input pixels.
                + (self.film.output_pixels() - pixels) * (8 + 16)
                + pixels * (16 * screen_planes + self.plugins.bytes_per_pixel() + receiver_bytes),
            ..Default::default()
        };
        Ok(SceneFrame { submissions, stats })
    }
}

impl Renderer3D {
    /// Prepare static triangle acceleration in batches on the render queue.
    /// The next ray view can reuse matching resident meshes. No camera,
    /// lighting or history is created. Keep meshes alive and retire the
    /// returned submission. The geometry cache remains bounded.
    ///
    /// # Errors
    /// Empty batches, incompatible meshes, allocation or submission failure.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub fn prepare_ray_meshes(
        &mut self,
        meshes: &[&super::super::Mesh],
    ) -> Result<NativeSubmission> {
        let device = match &self.rays {
            Some(viewport) => &viewport.queries.device,
            None => self
                .ray_preparation
                .get_or_insert_with(|| SamplingDevice::new(&self.context)),
        };
        QueryCache::prime_meshes(device, meshes)
    }

    /// Preserve correspondence for surviving rigid instances during streaming.
    /// Enable only when motion IDs identify the same objects across submissions.
    /// New instances have no previous pose. A camera cut or a change to a
    /// different world still needs an explicit history reset. Off by default.
    pub const fn set_ray_streaming(&mut self, enabled: bool) {
        self.ray_streaming = enabled;
    }

    /// Set display processing for full and resident ray frames, including after resize.
    /// The linear output, light transport and reconstruction history remain intact.
    /// # Errors
    /// Rejects invalid stop ranges or a failed display pipeline change.
    pub fn set_ray_display(&mut self, display: RayDisplay) -> Result<()> {
        if display != self.ray_display {
            display.validate()?;
            if let Some(v) = &mut self.rays {
                v.display
                    .update(&self.context, v.size, display, self.ray_metering)?;
            }
            self.ray_display = display;
        }
        Ok(())
    }

    /// Configure histogram metering for this viewport. None preserves the
    /// basic log-average policy. Both are inactive when automatic gain is off.
    /// # Errors
    /// Rejects invalid metering settings or a failed display pipeline change.
    pub fn set_ray_metering(&mut self, metering: Option<RayMetering>) -> Result<()> {
        if self.ray_metering != metering {
            if let Some(p) = metering {
                p.validate()?;
            }
            if let Some(v) = &mut self.rays {
                v.display
                    .update(&self.context, v.size, self.ray_display, metering)?;
            }
            self.ray_metering = metering;
        }
        Ok(())
    }

    /// Snap to the next frame's meter reading on a camera cut or teleport.
    /// Does not invalidate material, sampling or denoiser state.
    pub fn reset_ray_exposure(&self) {
        if let Some(v) = &self.rays {
            v.display.reset_exposure();
        }
    }

    /// Override the ray viewport's constant sky, including after resizing.
    /// Reuse a rotated map to relight without reallocating the viewport.
    /// Passing `None` restores the fallback from `RaySettings`.
    /// # Errors
    /// A foreign device or failed fallback upload leaves the old sky intact.
    pub fn set_ray_environment(&mut self, environment: Option<GpuEnvironment>) -> Result<()> {
        if environment
            .as_ref()
            .is_some_and(|env| !env.on_device(&self.context))
        {
            return Err(invalid("ray environment belongs to another device"));
        }
        match (&self.ray_environment, &environment) {
            (None, None) => return Ok(()),
            (Some(a), Some(b)) if a.matches(b) => return Ok(()),
            _ => {}
        }
        if let Some(v) = &mut self.rays {
            v.lights
                .set_viewport_environment(environment.clone(), v.settings.environment)?;
            v.reset();
        }
        self.ray_environment = environment;
        Ok(())
    }

    /// Whether the previous placement and index selection remains reusable.
    /// Submit the scene again when this returns false. Rigid placement
    /// edits have their own entry, [`Self::render_ray_transforms`].
    #[must_use]
    pub fn can_render_ray_poses(&self, view: View) -> bool {
        self.rays.as_ref().is_some_and(|v| {
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            if v.selection.as_ref().is_some_and(|c| !c.valid(view)) {
                return false;
            }
            #[cfg(feature = "metal")]
            let _ = view;
            v.resident
        })
    }

    /// Render the last fixed-layout scene after updating its vertex streams.
    /// Pose streams and analytic lights may change. The previous
    /// placements, materials, mesh lights and ray settings remain in force.
    /// Call [`Scene::render_rays`] again for edits to those, a resize, or
    /// a change of deformation bounds. Rigid continuous LOD can be reused
    /// at an identical view and projection. For a moving camera, check
    /// [`Self::can_render_ray_poses`] before submission. A missing level
    /// or a different compound BLAS layout needs a scene submission.
    /// A history reset does not discard the scene.
    ///
    /// # Errors
    /// Requires a successful full scene submission with a reusable layout, a
    /// compatible target, valid camera/lights and a supported ray backend.
    pub fn render_ray_poses(
        &mut self,
        target: &NativeTexture,
        view: View,
        lights: &[Light],
    ) -> Result<SceneFrame> {
        self.render_resident(target, view, lights, ResidentEdits::Poses)
    }

    /// Render changed rigid placements without walking the entire scene.
    /// Supply zero-based indices into the last [`Scene::instances`] slice
    /// and absolute object-to-world matrices. Omitted instances retain their
    /// last accepted transform. This does not mutate the caller's scene.
    ///
    /// Submit [`Scene::render_rays`] first with zero pixel error and no
    /// deformation streams. Materials, topology, target size and ray settings
    /// must stay fixed. Camera and analytic lights may change.
    /// # Errors
    /// Rejects unknown or duplicate indices, singular or non-affine matrices,
    /// incompatible layouts and invalid destinations before issuing the frame.
    pub fn render_ray_transforms(
        &mut self,
        target: &NativeTexture,
        view: View,
        lights: &[Light],
        changes: &[(usize, glam::Mat4)],
    ) -> Result<SceneFrame> {
        self.render_resident(target, view, lights, ResidentEdits::Transforms(changes))
    }

    /// Replace individual rigid meshes in the last fixed-layout ray scene.
    /// Each index refers to the original scene's instance slice. The material,
    /// transform and motion ID stay unchanged. Other meshes may animate.
    /// The renderer retains the submitted buffers through GPU completion.
    ///
    /// Use a full scene submission for shared mesh slots, LOD or layout changes,
    /// masked surfaces, motion aliases, mesh emitters or partitioned acceleration.
    /// Reset history separately on a camera cut.
    ///
    /// # Errors
    /// Rejects duplicate or missing placements, incompatible meshes, devices
    /// and destinations, or a scene that cannot support sparse replacement.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub fn render_ray_meshes(
        &mut self,
        target: &NativeTexture,
        view: View,
        lights: &[Light],
        changes: &[(usize, &super::super::Mesh)],
    ) -> Result<SceneFrame> {
        let edits = if changes.is_empty() {
            ResidentEdits::Poses
        } else {
            ResidentEdits::Meshes(changes)
        };
        self.render_resident(target, view, lights, edits)
    }

    fn render_resident(
        &mut self,
        target: &NativeTexture,
        view: View,
        lights: &[Light],
        edits: ResidentEdits<'_>,
    ) -> Result<SceneFrame> {
        if !self.can_render_ray_poses(view) {
            return Err(invalid("submit a fixed-layout ray scene first"));
        }
        let viewport = self
            .rays
            .as_mut()
            .filter(|v| v.resident)
            .ok_or_else(|| invalid("submit a fixed-layout ray scene first"))?;
        if target.size != viewport.size
            || target.array
            || target.format != ShaderTextureFormat::Rgba8Unorm
            || !self.context.shares_device(&target.context)
        {
            return Err(invalid("invalid resident ray destination"));
        }
        let input = match edits {
            ResidentEdits::Poses => SceneInput::Poses,
            ResidentEdits::Transforms(changes) => {
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                if viewport.selection.is_some() {
                    return Err(invalid("rigid placement edits require a fixed LOD"));
                }
                viewport.queries.edit_scene_transforms(changes)?;
                SceneInput::Prepared
            }
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            ResidentEdits::Meshes(changes) => {
                if viewport.selection.is_some() || !viewport.mesh_lights.is_empty() {
                    return Err(invalid(
                        "mesh replacements require fixed LOD and no mesh emitters",
                    ));
                }
                viewport.queries.replace_meshes(changes)?;
                SceneInput::Prepared
            }
        };
        if viewport.settings.single_frame {
            viewport.reset();
        }
        let frame = viewport.render(input, target, view, lights);
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let frame = frame.map(|mut frame| {
            if let Some(s) = &viewport.selection {
                s.report(&mut frame.stats);
            }
            frame
        });
        if frame.is_err() {
            viewport.resident = false;
            viewport.reset();
        }
        frame
    }

    /// Number of consecutive frames with compatible NEE-AT feedback.
    /// A valid view can still reject individual pixels at occlusion boundaries.
    #[must_use]
    pub fn nee_at_history_index(&self) -> Option<u32> {
        self.rays
            .as_ref()
            .filter(|v| v.ready)?
            .transport
            .nee_at_history_index()
    }

    /// Apply live path sampling preferences to the current and future viewports.
    /// An edit starts a fresh sampling sequence without rebuilding scene geometry.
    /// # Errors
    /// Rejects an invalid proposal budget, probability, or cache threshold.
    pub fn set_path_tuning(
        &mut self,
        tuning: crate::scene3d::sampling::scene::PathTuning,
    ) -> Result<()> {
        if self.path_tuning != tuning {
            tuning.validate()?;
            if let Some(v) = self.rays.as_mut() {
                v.transport.set_path_tuning(tuning)?;
                v.reset();
            }
            self.path_tuning = tuning;
        }
        Ok(())
    }

    /// Restore automatic compute / ray generation selection.
    pub fn clear_path_entry(&mut self) {
        if self.path_entry.take().is_some()
            && let Some(v) = self.rays.as_mut()
        {
            v.transport.clear_path_entry();
        }
    }

    /// Override the launch preference for compatible Local paths. Fused RR
    /// paths default to compute. The two lighting passes that reuse RR camera
    /// hits prefer ray generation when supported. Compatible raw DX12
    /// dielectric paths and Vulkan textured paths also use a single ray
    /// dispatch when available.
    pub fn set_path_entry(&mut self, entry: PathEntry) {
        self.path_entry = Some(entry);
        if let Some(viewport) = self.rays.as_mut() {
            viewport.transport.set_path_entry(entry);
        }
    }

    /// Actual entry of the last completed ray output, including fallback.
    #[must_use]
    pub fn ray_entry(&self) -> Option<PathEntry> {
        self.rays
            .as_ref()
            .filter(|v| v.ready)?
            .transport
            .active_entry()
    }

    /// Read-only snapshot shared by the latest primary raster and ray passes.
    #[must_use]
    pub fn ray_scene(&self) -> Option<&QueryView> {
        self.rays
            .as_ref()
            .filter(|v| v.ready)?
            .queries
            .current_view()
    }

    /// Linear radiance from the same camera sample before any ray plugin.
    /// Reading this texture does not retrace paths or advance filter history.
    /// With no plugins it is the same texture as [`Self::ray_output`].
    #[must_use]
    pub fn ray_transport_output(&self) -> Option<&NativeTexture> {
        self.rays.as_ref().filter(|v| v.ready)?.transport.output()
    }

    /// Last submitted scene-linear image, before exposure and tone mapping.
    #[must_use]
    pub fn ray_output(&self) -> Option<&NativeTexture> {
        let v = self.rays.as_ref().filter(|v| v.ready)?;
        v.plugins.output(&v.transport)
    }
    /// Last accepted index from the first ray pass reporting temporal history.
    /// Zero means the filter started a new sequence, including camera cuts.
    #[must_use]
    pub fn ray_history_index(&self) -> Option<u32> {
        self.rays
            .as_ref()
            .filter(|v| v.ready)?
            .plugins
            .history_index()
    }

    /// Negotiated features of the last successfully submitted ray frame.
    #[must_use]
    pub fn ray_plan(&self) -> Option<RayPlan> {
        let v = self.rays.as_ref().filter(|v| v.ready)?;
        Some(v.plan)
    }
    /// Whether the last submitted frame actually used the optional NRC SDK.
    #[must_use]
    pub fn nrc_active(&self) -> bool {
        self.rays
            .as_ref()
            .is_some_and(|v| v.ready && v.transport.nrc_active())
    }
}
impl Scene<'_> {
    /// Render directly into a same-device RGBA8 target. This entry uses only
    /// triangle instances and ray-visible materials, including mesh emitters.
    /// # Errors
    /// Invalid scene, unavailable SDK, incompatible reconstruction or ray budget.
    pub fn render_rays(
        &self,
        renderer: &mut Renderer3D,
        target: &NativeTexture,
        size: [u32; 2],
        view: View,
        settings: RaySettings,
        lights: &[Light],
    ) -> Result<SceneFrame> {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let result = super::virtual_geometry::shared::render(
            self,
            renderer,
            view,
            size,
            Some(settings.geometry),
            |scene, renderer| scene.record_rays(renderer, target, size, view, settings, lights),
        );
        #[cfg(feature = "metal")]
        let result = self.record_rays(renderer, target, size, view, settings, lights);
        if let Some(v) = &mut renderer.rays {
            // Test the source scene. The LOD resolver can hand record_rays
            // a reduced view with its own error budget set to zero.
            v.resident = result.is_ok() && !size.contains(&0) && self.max_error_pixels == 0.;
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            {
                v.selection = match &result {
                    Ok(frame) if !size.contains(&0) && self.max_error_pixels > 0. => {
                        super::virtual_geometry::shared::Selection::new(
                            self,
                            view,
                            &frame.stats,
                            size,
                            v.queries
                                .current_view()
                                .filter(|_| settings.mode == TransportMode::Path),
                        )
                    }
                    _ => None,
                };
                v.resident |= v.selection.is_some();
            }
            if result.is_err() {
                // Covers validation/allocation failures before the first
                // submission and failures in a partially recorded frame.
                v.reset();
            }
        }
        result
    }
    fn record_rays(
        &self,
        renderer: &mut Renderer3D,
        target: &NativeTexture,
        size: [u32; 2],
        view: View,
        settings: RaySettings,
        lights: &[Light],
    ) -> Result<SceneFrame> {
        if size.contains(&0) {
            renderer.reset_history();
            return Ok(SceneFrame {
                submissions: vec![],
                stats: SceneStats::default(),
            });
        }
        if target.size != size
            || target.array
            || target.format != ShaderTextureFormat::Rgba8Unorm
            || !renderer.context.shares_device(&target.context)
        {
            return Err(invalid("invalid ray destination"));
        }
        // Validate the effective mode. At full coverage the frame cache is
        // inactive, so native settings and temporal history still apply.
        let mut settings = settings;
        let film = renderer.resolution.ray_plan(
            &renderer.context,
            size,
            settings.filter.is_some() && renderer.ray_plugins.is_empty(),
        );
        settings.cache = settings.cache.for_view(film.input)?;
        if settings.mode == TransportMode::Reference {
            settings.thin_glass_direct_lighting = true;
        }
        if !settings.uses_path_roulette() {
            // Inactive controls must not invalidate a view's temporal history.
            settings.path_roulette = false;
            settings.roulette_threshold = RaySettings::DEFAULT_ROULETTE_THRESHOLD;
        }
        settings.validate()?;
        if renderer.rays.as_ref().is_none_or(|v| {
            v.film != film
                || v.settings
                    != RaySettings {
                        // These options do not change the geometry, the
                        // attachments or the plugin chain. Transport selects
                        // the active shader permutation for each dispatch.
                        exposure: v.settings.exposure,
                        thin_glass_direct_lighting: v.settings.thin_glass_direct_lighting,
                        path_roulette: v.settings.path_roulette,
                        lighting_rate: v.settings.lighting_rate,
                        roulette_threshold: v.settings.roulette_threshold,
                        ..settings
                    }
        }) {
            // Drop obsolete view-sized attachments before allocating the
            // replacement. In-flight submissions retain their own resources.
            // A sky or transport edit may rebuild the film. The adapting
            // eye still observes the same screen. Preserve its single reading
            // until an explicit cut or an output resize, including across
            // changes of the RR input extent.
            // Streaming can overlap a change of sky or output size. Preserve
            // static acceleration across that change, never the old histories.
            let device = renderer
                .ray_preparation
                .take()
                .or_else(|| {
                    renderer
                        .rays
                        .as_ref()
                        .filter(|_| renderer.ray_streaming)
                        .map(|v| v.queries.device.clone())
                })
                .unwrap_or_else(|| SamplingDevice::new(&renderer.context));
            let display = match renderer.rays.take() {
                Some(v) if v.size == size && v.display.histogram() => v.display,
                _ => output::Display::new(
                    &renderer.context,
                    size,
                    renderer.ray_display,
                    renderer.ray_metering,
                )?,
            };
            renderer.pbr = None;
            renderer.rays = Some(Box::new(Viewport::new(
                &device,
                film,
                settings,
                renderer.ray_environment.clone(),
                &renderer.ray_plugins,
                display,
                renderer.ray_view,
            )?));
        }
        let viewport = renderer
            .rays
            .as_mut()
            .ok_or_else(|| invalid("missing ray viewport"))?;
        let sampling_changed = viewport.settings.path_roulette != settings.path_roulette
            || viewport.settings.lighting_rate != settings.lighting_rate
            || viewport.settings.roulette_threshold != settings.roulette_threshold
            || viewport.settings.thin_glass_direct_lighting != settings.thin_glass_direct_lighting;
        viewport.transport.set_path_tuning(renderer.path_tuning)?;
        if let Some(entry) = renderer.path_entry {
            viewport.transport.set_path_entry(entry);
        }
        if viewport.plan.motion != RayMotion::Secondary {
            let temporal = settings.uses_nee_feedback();
            if temporal || viewport.settings.uses_nee_feedback() {
                viewport.hits.set_pose_retention(temporal);
            }
        }
        viewport.queries.stream_rigid =
            renderer.ray_streaming && viewport.plan.motion == RayMotion::Secondary;
        viewport.queries.stream_slots = if renderer.ray_streaming {
            renderer.context.adapter.streaming_geometry_slots()
        } else {
            0
        };
        viewport.settings = settings;
        if settings.single_frame || sampling_changed {
            viewport.reset();
        }
        viewport.render(SceneInput::Full(self), target, view, lights)
    }
}

#[test]
fn dense_film_is_limited_to_full_rate_native_rr_guides() {
    let settings = RaySettings {
        filter: Some(RayFilter::Rtxpt(RayModel::F)),
        ..Default::default()
    };
    let pixels = 1280 * 720;
    let capacity = pixels * u64::from(aa::NATIVE_PHASES);
    assert!(!settings.dense_film(capacity, pixels));
    assert!(settings.dense_film(capacity + 1, pixels));
    assert!(
        RaySettings {
            samples: 4,
            ..settings
        }
        .dense_film(capacity + 1, pixels)
    );
    assert!(!settings.dense_film(capacity + 1, pixels * 4));
    for other in [
        RaySettings {
            filter: None,
            ..settings
        },
        RaySettings {
            filter: Some(RayFilter::Rtxpt(RayModel::Default)),
            ..settings
        },
        RaySettings {
            lighting_rate: RayLightingRate::Half,
            ..settings
        },
        RaySettings {
            single_frame: true,
            ..settings
        },
        RaySettings {
            path_guiding: true,
            ..settings
        },
        RaySettings {
            caustics: true,
            ..settings
        },
    ] {
        assert!(!other.dense_film(u64::MAX, pixels));
    }
}

#[test]
fn sparse_lighting_keeps_independent_single_sample_contract() {
    let single = RaySettings {
        lighting_rate: RayLightingRate::Half,
        filter: Some(RayFilter::Rtxpt(RayModel::F)),
        ..Default::default()
    };
    single.validate().unwrap();
    for invalid in [
        RaySettings {
            samples: 4,
            ..single
        },
        RaySettings {
            caustics: true,
            ..single
        },
        RaySettings {
            path_guiding: true,
            ..single
        },
        RaySettings {
            joint_mis: false,
            ..single
        },
        RaySettings {
            sampling: PathSampling::Adaptive,
            ..single
        },
    ] {
        assert!(invalid.validate().is_err());
    }
}

#[test]
fn nee_at_falls_back_to_frame_distribution_for_shared_records() {
    let s = RaySettings::default();
    assert!(s.uses_nee_feedback());
    assert!(
        RaySettings {
            cache: RadianceCache::Sharc,
            ..s
        }
        .uses_nee_feedback()
    );
    assert!(
        RaySettings {
            cache: RadianceCache::Sharc.with_orca(true),
            ..s
        }
        .uses_nee_feedback()
    );
    assert!(RaySettings { samples: 4, ..s }.uses_nee_feedback());
    for shared in [
        RaySettings {
            path_guiding: true,
            ..s
        },
        RaySettings {
            joint_mis: false,
            ..s
        },
    ] {
        assert!(!shared.uses_nee_feedback());
        assert!(shared.validate().is_ok());
    }
}

#[test]
fn path_roulette_requires_an_eligible_suffix() {
    let mut s = RaySettings::default();
    assert!(!s.uses_path_roulette());
    s.path_roulette = true;
    s.bounces = 1;
    assert!(!s.uses_path_roulette());
    s.bounces = 2;
    assert!(s.uses_path_roulette());
    assert_eq!(s.roulette_threshold, 0.25);
    for threshold in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::from_bits(1), 1.01] {
        s.roulette_threshold = threshold;
        assert!(s.validate().is_err());
    }
    for threshold in [f32::MIN_POSITIVE, 0.03125, 0.25, 1.] {
        s.roulette_threshold = threshold;
        assert!(s.validate().is_ok());
    }
    s.mode = TransportMode::Reference;
    assert!(!s.uses_path_roulette());
}

#[test]
fn path_camera_reuses_rr_visibility_only_without_atlas_readers() {
    // An external effect can need primary depth without material attributes.
    struct Depth;
    impl RayPlugin for Depth {
        fn name(&self) -> &'static str {
            "depth"
        }
        fn stage(&self) -> super::plugins::RayStage {
            super::plugins::RayStage::LinearEffect
        }
        fn needs_screen_materials(&self) -> bool {
            false
        }
        fn create(
            &self,
            _: &NativeContext,
            _: [u32; 2],
        ) -> Result<Box<dyn super::plugins::RayPass>> {
            unreachable!()
        }
    }
    let base = RaySettings {
        mode: TransportMode::Path,
        ..RaySettings::default()
    };
    let filter = RayFilter::Rtxpt(RayModel::F);
    let rr = RaySettings {
        filter: Some(filter),
        ..base
    };
    let choose = |settings: RaySettings, plugins: &[Box<dyn RayPlugin>]| {
        let plan = RayPlan::resolve(settings, plugins).unwrap();
        settings.primary_layout(plan, plugins)
    };
    for samples in [1, 4] {
        assert!(choose(RaySettings { samples, ..rr }, &[]) == PrimaryLayout::Camera);
        assert!(
            choose(RaySettings { samples, ..base }, &[Box::new(filter)]) == PrimaryLayout::Camera
        );
    }
    assert!(choose(rr, &[Box::new(Depth)]) == PrimaryLayout::Full);
    assert!(
        choose(
            RaySettings {
                path_guiding: true,
                ..rr
            },
            &[]
        ) == PrimaryLayout::Full
    );
    assert!(
        choose(
            RaySettings {
                samples: 4,
                sampling: PathSampling::Adaptive,
                ..rr
            },
            &[]
        ) == PrimaryLayout::Full
    );
}

#[test]
fn path_camera_needs_one_independent_sample_and_one_matching_guide_owner() {
    let base = RaySettings {
        mode: TransportMode::Path,
        ..RaySettings::default()
    };
    let choose = |s: RaySettings| {
        let plan = RayPlan::resolve(s, &[]).unwrap();
        s.primary_source(plan)
    };
    let rr = RaySettings {
        filter: Some(RayFilter::Rtxpt(RayModel::F)),
        ..base
    };
    assert_eq!(choose(base), PrimarySource::InlinePath);
    assert_eq!(choose(rr), PrimarySource::Rays);
    assert!(!base.path_roulette);
    // Termination is decided after the first indirect hit. It has no
    // bearing on camera visibility or ownership of reconstruction guides.
    for s in [base, rr] {
        let enabled = RaySettings {
            path_roulette: true,
            ..s
        };
        assert_eq!(choose(enabled), choose(s));
        let cached = RaySettings {
            cache: RadianceCache::Orca {
                seed_percent: 6.25,
                voxel_size: 0.0625,
            },
            ..enabled
        };
        for cache in [
            cached.cache,
            RadianceCache::Sharc,
            cached.cache.with_sharc(true),
        ] {
            let active = RaySettings { cache, ..cached };
            active.validate().unwrap();
            assert_eq!(choose(active), choose(s));
            assert!(
                RaySettings {
                    samples: 4,
                    ..active
                }
                .validate()
                .is_err()
            );
            assert!(
                RaySettings {
                    bounces: 1,
                    ..active
                }
                .validate()
                .is_err()
            );
            assert!(
                RaySettings {
                    caustics: true,
                    ..active
                }
                .validate()
                .is_err()
            );
            assert!(
                RaySettings {
                    path_guiding: true,
                    ..active
                }
                .validate()
                .is_err()
            );
        }
        assert!(
            !RaySettings {
                path_guiding: true,
                ..cached
            }
            .supports_orca()
        );
        assert!(
            !RaySettings {
                caustics: true,
                ..cached
            }
            .supports_orca()
        );
    }
    for other in [
        RaySettings {
            mode: TransportMode::Reference,
            ..base
        },
        RaySettings { samples: 2, ..rr },
        RaySettings { bounces: 1, ..base },
        RaySettings {
            path_guiding: true,
            ..base
        },
        RaySettings {
            caustics: true,
            ..rr
        },
    ] {
        assert_eq!(choose(other), PrimarySource::Rays);
    }
    let mut plan = RayPlan::resolve(rr, &[]).unwrap();
    plan.passes += 1;
    assert_eq!(rr.primary_source(plan), PrimarySource::Rays);
}
