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

mod output;
use super::plugins::{Chain, RayMotion, RayPlan, RayPlugin};
type Result<T> = std::result::Result<T, NativeError>;

/// Ownership of first-surface lighting. Secondary hits always use ray transport.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DirectLighting {
    #[default]
    Integrated,
    /// Fuse raster-receiver lighting with scattering and trace shadow rays.
    Deferred,
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Roulette, caustics, guiding and joint MIS are independent controls."
)]
pub struct RaySettings {
    pub mode: TransportMode,
    /// Native ray acceleration structures. Both modes keep the scene’s selected triangle detail.
    pub geometry: RayGeometry,
    /// Independent of the bottom-level geometry. Partitioned requires native PTLAS support.
    pub tlas: TlasPolicy,
    /// Opt into G-buffer lighting with ray-traced shadows for Hybrid.
    /// Incompatible features retain the integrated estimator.
    pub direct_lighting: DirectLighting,
    /// Independent edge-aware strengths for diffuse GI, reflection and
    /// transmission, from 0 to 1. All use the complete camera sample budget.
    pub indirect_denoise: [f32; 3],
    /// Opt into compensated Russian roulette for Path or Deferred Hybrid.
    /// Starts after the first indirect hit, preserves camera SPP and the
    /// bounce limit, and can increase noise. Each glass transmission is
    /// protected only for its own segment. Disabled by default.
    /// ORCA seeds always trace independently to the configured limit.
    pub path_roulette: bool,
    /// Path throughput at which continuation becomes certain when
    /// `path_roulette` is enabled. Lower thresholds keep more indirect
    /// samples. Must be positive, normal and at most one.
    pub roulette_threshold: f32,
    /// Paths per pixel. See `RayPlan::subpixel_visibility` for the film pattern.
    pub samples: u32,
    /// Restart temporal history for an independent image. Hybrid film
    /// coverage is identical for stills and continuous frames.
    pub single_frame: bool,
    pub bounces: u32,
    pub schedule: PathSchedule,
    pub sampling: PathSampling,
    /// Predicted standard error in log2(1 + luminance). Zero disables early stopping.
    pub adaptive_target_error: f32,
    pub cache: RadianceCache,
    /// `ReSTIR` PT Enhanced for a single stratified Path sample. Disabled by default.
    pub restir_pt: Option<RestirPtEnhanced>,
    pub filter: Option<RayFilter>,
    pub caustics: bool,
    pub caustic_branches: u32,
    pub path_guiding: bool,
    /// None selects virtual motion for RR, primary motion for NRD.
    pub secondary_motion: Option<bool>,
    pub joint_mis: bool,
    /// Constant linear RGB fallback when no ray environment is assigned.
    pub environment: [f32; 3],
    /// Display-only exposure in stops.
    pub exposure: f32,
}
impl Default for RaySettings {
    fn default() -> Self {
        Self {
            mode: TransportMode::Path,
            geometry: RayGeometry::Tileink,
            tlas: TlasPolicy::default(),
            direct_lighting: DirectLighting::Integrated,
            indirect_denoise: [0.; 3],
            path_roulette: false,
            roulette_threshold: Self::DEFAULT_ROULETTE_THRESHOLD,
            samples: 1,
            single_frame: false,
            bounces: 4,
            schedule: PathSchedule::default(),
            sampling: PathSampling::Stratified,
            adaptive_target_error: GpuTransport::DEFAULT_ADAPTIVE_TARGET_ERROR,
            cache: RadianceCache::Native,
            restir_pt: None,
            filter: None,
            caustics: false,
            caustic_branches: 2,
            path_guiding: false,
            secondary_motion: None,
            joint_mis: true,
            environment: [0.1; 3],
            exposure: 0.,
        }
    }
}
impl RaySettings {
    /// Preserves the original survival probability of four times throughput.
    pub const DEFAULT_ROULETTE_THRESHOLD: f32 = 0.25;

    /// Whether an active frame-local cache can share diffuse suffixes.
    /// Full coverage bypasses the cache before checking these conditions.
    #[must_use]
    pub fn supports_orca(self) -> bool {
        self.mode == TransportMode::Path
            && self.schedule == PathSchedule::Local
            && self.samples == 1
            && self.bounces >= 2
            && self.sampling == PathSampling::Stratified
            && !self.caustics
            && !self.path_guiding
    }

    /// Whether this view can reuse direct and indirect camera paths.
    /// The full-coverage cache bypass is normalized before validation.
    #[must_use]
    pub fn supports_restir_pt(self) -> bool {
        self.mode == TransportMode::Path
            && matches!(
                self.schedule,
                PathSchedule::Local | PathSchedule::Megakernel
            )
            && self.samples == 1
            && self.sampling == PathSampling::Stratified
            && self.joint_mis
            && !self.caustics
            && !self.path_guiding
            && self.cache == RadianceCache::Native
    }

    fn extend_film_cycle(self, filter: Option<RayFilter>) -> bool {
        self.mode == TransportMode::Path
            && self.samples == 1
            && !self.single_frame
            && self.cache == RadianceCache::Native
            && self.restir_pt.is_none()
            && !self.path_guiding
            && !self.caustics
            && self.sampling == PathSampling::Stratified
            && filter == Some(RayFilter::RayReconstruction(RayModel::F))
    }

    /// Whether compensated termination is enabled for the active lighting
    /// mode. Use the `direct` field from [`Renderer3D::ray_plan`] to account
    /// for a Hybrid view falling back to integrated lighting.
    #[must_use]
    pub fn uses_path_roulette(self, direct: DirectLighting) -> bool {
        self.path_roulette
            && self.bounces >= 2
            && (self.mode == TransportMode::Path
                || (self.mode == TransportMode::Hybrid && direct == DirectLighting::Deferred))
    }

    /// Whether this configuration can shade a raster receiver separately.
    /// The actual scene must also support raster visibility.
    #[must_use]
    pub fn supports_deferred_direct(self) -> bool {
        self.supports_deferred_filter(self.filter.is_some())
    }

    pub(super) fn supports_deferred_filter(self, filtered: bool) -> bool {
        self.mode == TransportMode::Hybrid
            // Local reconstruction runs bounded one-sample dispatches.
            && ((1..=4).contains(&self.samples)
                || (filtered && self.schedule == PathSchedule::Local && self.samples > 4))
            && matches!(self.schedule, PathSchedule::Megakernel | PathSchedule::Local)
            && (!filtered || self.indirect_denoise == [0.; 3])
            && !self.path_guiding
            && !self.caustics
            && !(self.sampling == PathSampling::Adaptive
                && self.samples >= 3
                && self.adaptive_target_error > 0.)
    }

    // Only a single owner can replace the public hit atlas. Clustered
    // lighting and custom plugins may read neighbouring receivers.
    fn primary_source(
        self,
        plan: RayPlan,
        lights: usize,
        filter: Option<RayFilter>,
    ) -> PrimarySource {
        let filter_owner = plan.passes == 1
            && matches!(
                (filter, plan.motion),
                (Some(RayFilter::RayReconstruction(_)), RayMotion::Secondary)
                    | (
                        Some(RayFilter::Reblur | RayFilter::Relax),
                        RayMotion::Primary
                    )
            );
        let raw = filter.is_none() && plan.passes == 0 && plan.motion == RayMotion::None;
        if self.mode != TransportMode::Hybrid {
            // Only the private viewport can let a single Local invocation own
            // the camera sample. External passes can read neighbouring
            // pixels, so they retain their ordinary visibility.
            return if self.mode == TransportMode::Path
                && (raw || filter_owner)
                && self.schedule == PathSchedule::Local
                && self.samples == 1
                && self.bounces >= 2
                && self.sampling == PathSampling::Stratified
                && !self.path_guiding
                && !self.caustics
            {
                PrimarySource::InlinePath
            } else {
                PrimarySource::Rays
            };
        }
        if plan.direct != DirectLighting::Deferred
            || self.samples != 1
            || self.schedule != PathSchedule::Local
            || self.bounces < 2
            || self.indirect_denoise != [0.; 3]
            || lights > 8
        {
            return PrimarySource::Raster;
        }
        if raw {
            PrimarySource::Inline
        } else if filter_owner && !self.path_roulette {
            PrimarySource::Filter
        } else {
            PrimarySource::Raster
        }
    }

    fn validate(self) -> Result<()> {
        if !(1..=65536).contains(&self.samples)
            || !self
                .indirect_denoise
                .iter()
                .all(|x| (0.0..=1.0).contains(x))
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
        if let Some(pt) = self.restir_pt {
            pt.validate()?;
            if !self.supports_restir_pt() {
                return Err(invalid(
                    "ReSTIR PT requires one stratified, uncached Path sample with joint MIS",
                ));
            }
        }
        if matches!(self.cache, RadianceCache::Orca { .. }) && !self.supports_orca() {
            return Err(invalid(
                "frame cache requires independent Local Path, 1 stratified sample and at least two bounces",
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
    size: [u32; 2],
    queries: QueryCache,
    receivers: ViewBuffer,
    mesh_lights: Vec<MeshLight>,
    hits: GpuVisibility,
    lights: GpuLights,
    transport: GpuTransport,
    plugins: Chain,
    plan: RayPlan,
    active_direct: DirectLighting,
    screen_materials: bool,
    display: crate::ShaderPipeline,
    index: u32,
    generation: u64,
    ready: bool,
    resident: bool,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    selection: Option<super::virtual_geometry::shared::Selection>,
}
impl Viewport {
    fn new(
        ctx: &NativeContext,
        size: [u32; 2],
        settings: RaySettings,
        environment: Option<GpuEnvironment>,
        plugins: &[Box<dyn RayPlugin>],
    ) -> Result<Self> {
        let device = SamplingDevice::new(ctx);
        let mut queries = QueryCache::new(&device);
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
        // Keep the public four-plane contract for plugins and temporal
        // consumers. Only the private RAW viewport may omit motion.
        let layout = match (settings.mode, plan.motion) {
            (TransportMode::Path, RayMotion::None) => PrimaryLayout::Camera,
            (TransportMode::Hybrid, RayMotion::None)
                if plan.passes == 0 && settings.indirect_denoise == [0.; 3] =>
            {
                PrimaryLayout::Surface
            }
            _ => PrimaryLayout::Full,
        };
        let mut hits = GpuVisibility::for_view(&device, size, layout)?;
        match plan.motion {
            RayMotion::Secondary => hits.enable_secondary_motion(),
            RayMotion::Primary => hits.enable_motion(),
            RayMotion::None => {}
        }
        let mut transport = GpuTransport::new(&hits)?;
        transport.secondary_motion = settings
            .secondary_motion
            .unwrap_or(plan.motion == RayMotion::Secondary);
        transport.joint_mis = settings.joint_mis;
        transport.caustic_branches = settings.caustic_branches;
        transport.path_guiding = settings.path_guiding;
        transport.schedule = settings.schedule;
        transport.capture_chunks(true);
        transport.sampling = settings.sampling;
        transport.adaptive_target_error = settings.adaptive_target_error;
        transport.caustic_splitting = settings.caustics;
        transport.split_signals = plan.split_signals;
        let chain = Chain::new(ctx, size, settings.filter, plugins)?;
        // Do not change the public atlas for a chain with other consumers.
        if plan.passes == 1 && plan.split_signals {
            let filter = settings
                .filter
                .as_ref()
                .map(|f| f as &dyn RayPlugin)
                .or_else(|| plugins.first().map(AsRef::as_ref));
            if let Some(filter) = filter.filter(|f| !f.needs_split_radiance()) {
                transport
                    .set_distance_guides(chain.surface_targets()?, filter.separates_sunlight());
            }
        }
        transport.set_cache(plan.cache);
        let mut lights = GpuLights::new(&device, &[])?;
        lights.set_viewport_environment(environment, settings.environment)?;
        Ok(Self {
            queries,
            receivers: ViewBuffer::default(),
            mesh_lights: Vec::new(),
            lights,
            plugins: chain,
            plan,
            active_direct: DirectLighting::Integrated,
            // Only an explicit plugin request needs the full screen atlas.
            screen_materials: plan.split_signals
                && plugins.iter().any(|p| p.needs_screen_materials()),
            display: output::pipeline(size)?,
            size,
            settings,
            transport,
            hits,
            index: 0,
            generation: 0,
            ready: false,
            resident: false,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            selection: None,
        })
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
        let mesh = &mut self.mesh_lights;
        mesh.clear();
        for item in scene.instances {
            let m = scene
                .materials
                .get(item.material)
                .ok_or_else(|| invalid("missing ray material"))?;
            // Textured emission is evaluated at the hit. A constant triangle
            // proposal must never replace its spatially varying radiance.
            if m.emissive_strength > 0.
                && m.emissive != [0.; 3]
                && m.maps[super::Slot::Emissive as usize].is_none()
            {
                mesh.push(MeshLight {
                    instance: item.motion_id,
                    emission: m.emissive.map(|c| c * m.emissive_strength),
                    two_sided: m.double_sided,
                });
            }
        }
        self.lights.set_mesh_lights(mesh)?;
        if changed || relit {
            self.reset();
        }
        Ok(())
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
            self.reset();
        }
        let vp = view.matrices(self.size)?;
        let config = self.settings;
        // The first sample owns the G-buffer, motion and any history.
        // Small raw budgets start on the rotated grid used by lighting.
        let film = self.plan.subpixel_visibility;
        let extend_cycle = self.plan.jitter
            && config.extend_film_cycle(self.plugins.reconstruction().map(|f| f.method));
        let (matrix, jitter) = if extend_cycle {
            aa::progressive_film(vp, self.size, self.index)
        } else if self.plan.jitter {
            aa::jittered(vp, self.size, self.size, self.index)
        } else if film && !self.plan.split_signals && matches!(config.samples, 2 | 4) {
            let shift = if config.samples == 2 {
                [0.25, 0.25]
            } else {
                [0.125, 0.375]
            };
            (aa::shifted(vp, self.size, shift), shift)
        } else {
            (vp, [0.; 2])
        };
        self.transport.set_hybrid_film(film.then_some(jitter));
        let camera = FilterCamera {
            view: view.camera,
            projection: vp * view.camera.inverse(),
            jitter: jitter.map(|x| -x),
            generation: self.generation,
        };
        let start = Instant::now();
        let screen_planes = if self.screen_materials { 13 } else { 0 };
        let query = match input {
            SceneInput::Full(scene) => {
                scene.queries(&mut self.queries, |_| QueryFlags::default())?
            }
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
        let mut receiver_bytes = 0;
        let submissions = record_passes(|jobs| {
            let primary = PrimaryCamera {
                view_projection: matrix,
                generation: self.generation,
                ..Default::default()
            };
            let filter = self
                .plugins
                .reconstruction()
                .filter(|_| !self.screen_materials && self.plan.split_signals);
            let source = config.primary_source(self.plan, sources.len(), filter.map(|f| f.method));
            // ORCA partitions the camera pixels between two dispatches.
            // Each pixel still has a single owner for its history and RR inputs.
            let surface_rr = source == PrimarySource::InlinePath
                && !query.has_coverage()
                && matches!(
                    filter.map(|f| f.method),
                    Some(RayFilter::RayReconstruction(_))
                );
            let source = match source {
                PrimarySource::Filter | PrimarySource::InlinePath
                    if !self
                        .hits
                        .inline_lighting_allowed(query, &self.lights, surface_rr)? =>
                {
                    if source == PrimarySource::Filter {
                        PrimarySource::Raster
                    } else {
                        PrimarySource::Rays
                    }
                }
                PrimarySource::InlinePath if surface_rr => PrimarySource::SurfacePath,
                _ => source,
            };
            receiver_bytes =
                self.receivers
                    .submit(&mut self.hits, query, primary, source, jobs, start)?;
            let start = Instant::now();
            let deferred =
                self.plan.direct == DirectLighting::Deferred && self.receivers.rasterized();
            self.active_direct = if deferred {
                DirectLighting::Deferred
            } else {
                DirectLighting::Integrated
            };
            self.transport.set_lighting_options(
                deferred,
                config.indirect_denoise,
                config
                    .uses_path_roulette(self.active_direct)
                    .then(|| config.roulette_threshold.recip()),
            );
            let job = self.transport.render_with_filter(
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
                filter.map(|f| f.inputs(&self.hits, camera)),
            );
            let lighting = if deferred {
                "Hybrid lighting"
            } else {
                "Ray transport"
            };
            for j in self.transport.drain_chunks() {
                jobs.push(j.measured(lighting, start, 0));
            }
            jobs.push(job?.measured(lighting, start, 0));
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            query.probe_poses(&target.context)?;
            let color = self
                .plugins
                .submit(&self.hits, &self.transport, camera, jobs)?;
            output::submit(
                &self.display,
                &target.context,
                color,
                config.exposure,
                target,
                jobs,
            )
        })?;
        self.index = self.index.wrapping_add(1);
        self.ready = true;
        let pixels = u64::from(self.size[0]) * u64::from(self.size[1]);
        let stats = SceneStats {
            triangles: query.triangle_count(),
            ray_clusters: query.ray_clusters(),
            surface_bytes: self.transport.accumulation_bytes()
                + pixels * (16 * screen_planes + self.plugins.bytes_per_pixel() + receiver_bytes),
            ..Default::default()
        };
        Ok(SceneFrame { submissions, stats })
    }
}

impl Renderer3D {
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
    /// a change of deformation bounds. For a moving camera, check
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
                frame.stats.simplified = s.simplified;
            }
            frame
        });
        if frame.is_err() {
            viewport.resident = false;
            viewport.reset();
        }
        frame
    }

    /// Frame index of the current `ReSTIR` PT history, independent of denoising.
    /// Individual reprojections can still be rejected on the GPU.
    #[must_use]
    pub fn restir_history_index(&self) -> Option<u32> {
        self.rays
            .as_ref()
            .filter(|v| v.ready)?
            .transport
            .restir_history_index()
    }

    /// Choose the preferred entry for fused Local paths, including resident
    /// pose updates. The default is [`PathEntry::Compute`].
    pub fn set_path_entry(&mut self, entry: PathEntry) {
        self.path_entry = entry;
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

    /// Actual schedule of the current ray output, including depth fallback.
    #[must_use]
    pub fn ray_schedule(&self) -> Option<PathSchedule> {
        self.rays
            .as_ref()
            .filter(|v| v.ready)?
            .transport
            .active_schedule()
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
        Some(RayPlan {
            direct: v.active_direct,
            ..v.plan
        })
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
                            frame.stats.simplified,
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
        settings.cache = settings.cache.for_view(size)?;
        if !settings.uses_path_roulette(settings.direct_lighting) {
            // Inactive controls must not invalidate a view's temporal history.
            settings.path_roulette = false;
            settings.roulette_threshold = RaySettings::DEFAULT_ROULETTE_THRESHOLD;
        }
        settings.validate()?;
        if renderer.rays.as_ref().is_none_or(|v| {
            v.size != size
                || v.settings
                    != RaySettings {
                        // These options do not change the geometry, the
                        // attachments or the plugin chain. Transport selects
                        // the active shader permutation for each dispatch.
                        exposure: v.settings.exposure,
                        restir_pt: v.settings.restir_pt,
                        path_roulette: v.settings.path_roulette,
                        roulette_threshold: v.settings.roulette_threshold,
                        ..settings
                    }
        }) {
            // Drop obsolete view-sized attachments before allocating the
            // replacement. In-flight submissions retain their own resources.
            renderer.rays = None;
            renderer.pbr = None;
            renderer.rays = Some(Box::new(Viewport::new(
                &renderer.context,
                size,
                settings,
                renderer.ray_environment.clone(),
                &renderer.ray_plugins,
            )?));
        }
        let viewport = renderer
            .rays
            .as_mut()
            .ok_or_else(|| invalid("missing ray viewport"))?;
        let sampling_changed = viewport.settings.path_roulette != settings.path_roulette
            || viewport.settings.roulette_threshold != settings.roulette_threshold
            || viewport.settings.restir_pt != settings.restir_pt;
        viewport.transport.set_path_entry(renderer.path_entry);
        viewport.transport.restir_pt = settings.restir_pt;
        if viewport.plan.motion != RayMotion::Secondary {
            let temporal = settings.restir_pt.is_some_and(|pt| pt.max_history > 0);
            if temporal
                || viewport
                    .settings
                    .restir_pt
                    .is_some_and(|pt| pt.max_history > 0)
            {
                viewport.hits.set_pose_retention(temporal);
            }
        }
        viewport.settings = settings;
        if settings.single_frame || sampling_changed {
            viewport.reset();
        }
        viewport.render(SceneInput::Full(self), target, view, lights)
    }
}

#[test]
fn rr_film_requires_independent_single_sample_paths() {
    let rr = Some(RayFilter::RayReconstruction(RayModel::F));
    let base = RaySettings::default();
    assert!(base.extend_film_cycle(rr));
    for filter in [
        None,
        Some(RayFilter::Reblur),
        Some(RayFilter::RayReconstruction(RayModel::Default)),
    ] {
        assert!(!base.extend_film_cycle(filter));
    }
    for settings in [
        RaySettings { samples: 4, ..base },
        RaySettings {
            single_frame: true,
            ..base
        },
        RaySettings {
            mode: TransportMode::Hybrid,
            ..base
        },
        RaySettings {
            mode: TransportMode::Reference,
            ..base
        },
        RaySettings {
            restir_pt: Some(RestirPtEnhanced::default()),
            ..base
        },
        RaySettings {
            cache: RadianceCache::Orca {
                seed_percent: 2.,
                voxel_size: 1.,
            },
            ..base
        },
        RaySettings {
            path_guiding: true,
            ..base
        },
        RaySettings {
            caustics: true,
            ..base
        },
        RaySettings {
            sampling: PathSampling::Adaptive,
            ..base
        },
    ] {
        assert!(!settings.extend_film_cycle(rr));
    }
}

#[test]
fn restir_pt_requires_a_well_defined_source_distribution() {
    let base = RaySettings {
        restir_pt: Some(RestirPtEnhanced::default()),
        path_roulette: true,
        ..Default::default()
    };
    for schedule in [PathSchedule::Megakernel, PathSchedule::Local] {
        RaySettings { schedule, ..base }.validate().unwrap();
    }
    for bad in [
        RaySettings {
            mode: TransportMode::Hybrid,
            ..base
        },
        RaySettings {
            schedule: PathSchedule::Wavefront,
            ..base
        },
        RaySettings {
            sampling: PathSampling::Adaptive,
            ..base
        },
        RaySettings { samples: 2, ..base },
        RaySettings {
            joint_mis: false,
            ..base
        },
        RaySettings {
            caustics: true,
            ..base
        },
        RaySettings {
            path_guiding: true,
            ..base
        },
        RaySettings {
            cache: RadianceCache::Orca {
                seed_percent: 2.,
                voxel_size: 1.,
            },
            ..base
        },
    ] {
        assert!(!bad.supports_restir_pt());
        assert!(bad.validate().is_err());
    }
    for (max_history, spatial_reuse) in [(0, false), (256, true)] {
        let restir_pt = Some(RestirPtEnhanced {
            max_history,
            spatial_reuse,
        });
        assert!(RaySettings { restir_pt, ..base }.validate().is_err());
    }
}

#[test]
fn path_roulette_requires_an_eligible_suffix() {
    let mut s = RaySettings::default();
    assert!(!s.uses_path_roulette(DirectLighting::Integrated));
    s.path_roulette = true;
    s.bounces = 1;
    assert!(!s.uses_path_roulette(DirectLighting::Integrated));
    s.bounces = 2;
    assert!(s.uses_path_roulette(DirectLighting::Integrated));
    assert_eq!(s.roulette_threshold, 0.25);
    for threshold in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::from_bits(1), 1.01] {
        s.roulette_threshold = threshold;
        assert!(s.validate().is_err());
    }
    for threshold in [f32::MIN_POSITIVE, 0.03125, 0.25, 1.] {
        s.roulette_threshold = threshold;
        assert!(s.validate().is_ok());
    }
    s.mode = TransportMode::Hybrid;
    assert!(!s.uses_path_roulette(DirectLighting::Integrated));
    assert!(s.uses_path_roulette(DirectLighting::Deferred));
    s.mode = TransportMode::Reference;
    assert!(!s.uses_path_roulette(DirectLighting::Deferred));
}

#[test]
fn path_camera_needs_one_independent_sample_and_one_matching_guide_owner() {
    let base = RaySettings {
        mode: TransportMode::Path,
        schedule: PathSchedule::Local,
        ..RaySettings::default()
    };
    let choose = |s: RaySettings| {
        let plan = RayPlan::resolve(s, &[]).unwrap();
        assert_eq!(plan.direct, DirectLighting::Integrated);
        s.primary_source(plan, 1, s.filter)
    };
    let rr = RaySettings {
        filter: Some(RayFilter::RayReconstruction(RayModel::F)),
        ..base
    };
    assert_eq!(choose(base), PrimarySource::InlinePath);
    assert_eq!(choose(rr), PrimarySource::InlinePath);
    assert!(!base.path_roulette);
    // Termination is decided after the first indirect hit. It has no
    // bearing on camera visibility or ownership of reconstruction guides.
    for s in [base, rr] {
        let enabled = RaySettings {
            path_roulette: true,
            ..s
        };
        assert_eq!(choose(enabled), PrimarySource::InlinePath);
        let cached = RaySettings {
            cache: RadianceCache::Orca {
                seed_percent: 6.25,
                voxel_size: 0.0625,
            },
            ..enabled
        };
        cached.validate().unwrap();
        assert_eq!(choose(cached), PrimarySource::InlinePath);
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
    for filter in [RayFilter::Reblur, RayFilter::Relax] {
        assert_eq!(
            choose(RaySettings {
                filter: Some(filter),
                ..base
            }),
            PrimarySource::InlinePath
        );
    }
    for other in [
        RaySettings {
            schedule: PathSchedule::Megakernel,
            ..base
        },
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
        RaySettings {
            secondary_motion: Some(false),
            ..rr
        },
        RaySettings {
            filter: Some(RayFilter::Reblur),
            secondary_motion: Some(true),
            ..base
        },
    ] {
        assert_eq!(choose(other), PrimarySource::Rays);
    }
    let mut plan = RayPlan::resolve(rr, &[]).unwrap();
    assert_eq!(rr.primary_source(plan, 1, None), PrimarySource::Rays);
    plan.passes += 1;
    assert_eq!(rr.primary_source(plan, 1, rr.filter), PrimarySource::Rays);
}
