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
type Result<T> = std::result::Result<T, NativeError>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RaySettings {
    pub mode: TransportMode,
    pub samples: u32,
    pub bounces: u32,
    pub schedule: PathSchedule,
    pub sampling: PathSampling,
    pub reuse: TransportReuse,
    pub cache: RadianceCache,
    pub cache_interval: u32,
    pub filter: Option<RayFilter>,
    pub caustics: bool,
    pub caustic_branches: u32,
    pub path_guiding: bool,
    /// None selects virtual motion for RR, primary motion for NRD.
    pub secondary_motion: Option<bool>,
    pub joint_mis: bool,
    /// Constant background radiance in linear RGB.
    pub environment: [f32; 3],
    /// Display-only exposure in stops.
    pub exposure: f32,
}
impl Default for RaySettings {
    fn default() -> Self {
        Self {
            mode: TransportMode::Path,
            samples: 1,
            bounces: 4,
            schedule: PathSchedule::default(),
            sampling: PathSampling::Stratified,
            reuse: TransportReuse::Off,
            cache: RadianceCache::Native,
            cache_interval: 1,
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
    fn validate(self) -> Result<()> {
        if !(1..=65536).contains(&self.samples)
            || self.bounces > 32
            || !(1..=8).contains(&self.cache_interval)
            || !matches!(self.caustic_branches, 2 | 4)
            || !(-20.0..=20.0).contains(&self.exposure)
            || self.environment.iter().any(|v| !v.is_finite() || *v < 0.)
            || self.mode == TransportMode::Reference
        {
            return Err(invalid("invalid live ray settings"));
        }
        if self.path_guiding && self.reuse != TransportReuse::Off {
            return Err(invalid("path guiding cannot be replayed by reservoirs"));
        }
        if self.cache != RadianceCache::Native && self.reuse != TransportReuse::Off {
            return Err(invalid("cache and reservoir cannot own the same path"));
        }

        Ok(())
    }
}
pub(in crate::native::scene3d) struct Viewport {
    settings: RaySettings,
    size: [u32; 2],
    queries: QueryCache,
    hits: GpuVisibility,
    lights: GpuLights,
    transport: GpuTransport,
    filter: Option<GpuRayFilter>,
    display: crate::ShaderPipeline,
    index: u32,
    generation: u64,
    ready: bool,
}
impl Viewport {
    fn new(ctx: &NativeContext, size: [u32; 2], settings: RaySettings) -> Result<Self> {
        let device = SamplingDevice::new(ctx);
        let mut hits = GpuVisibility::new(&device, size)?;
        let optical = settings.secondary_motion.unwrap_or(matches!(
            settings.filter,
            Some(RayFilter::RayReconstruction(_))
        ));
        if optical && settings.filter.is_some() {
            hits.enable_secondary_motion();
        } else {
            hits.enable_motion();
        }
        let mut transport = GpuTransport::new(&hits)?;
        transport.secondary_motion = optical;
        transport.joint_mis = settings.joint_mis;
        transport.caustic_branches = settings.caustic_branches;
        transport.path_guiding = settings.path_guiding;
        transport.schedule = settings.schedule;
        transport.capture_chunks(true);
        transport.sampling = settings.sampling;
        transport.caustic_splitting = settings.caustics;
        transport.split_signals = settings.filter.is_some();
        transport.cache_interval = settings.cache_interval;
        transport.set_cache(settings.cache);
        let mut lights = GpuLights::new(&device, &[])?;
        if settings.environment != [0.; 3] {
            lights.set_environment(Some(GpuEnvironment::from_latlong(
                &device,
                [1, 1],
                &[settings.environment],
            )?))?;
        }
        Ok(Self {
            queries: QueryCache::new(&device),
            lights,
            filter: settings
                .filter
                .map(|m| GpuRayFilter::new(&hits, m))
                .transpose()?,
            display: output::pipeline(size)?,
            size,
            settings,
            transport,
            hits,
            index: 0,
            generation: 0,
            ready: false,
        })
    }
    pub(in crate::native::scene3d) fn reset(&mut self) {
        self.index = 0;
        self.generation = self.generation.wrapping_add(1);
        self.ready = false;
        self.transport.set_cache(self.settings.cache);
        if let Some(f) = &mut self.filter {
            f.reset();
        }
    }
    fn sync(&mut self, scene: &Scene<'_>, sources: &[Light]) -> Result<()> {
        let changed = self.hits.sync_palette(scene)?;
        let relit = self.lights.update(sources)?;
        let mut mesh = Vec::new();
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
        self.lights.set_mesh_lights(&mesh)?;
        if changed || relit {
            self.reset();
        }
        Ok(())
    }
    fn render(
        &mut self,
        scene: &Scene<'_>,
        target: &NativeTexture,
        view: View,
        sources: &[Light],
    ) -> Result<SceneFrame> {
        self.sync(scene, sources)?;
        let vp = view.matrices(self.size)?;
        let config = self.settings;
        let (matrix, jitter) = if matches!(config.filter, Some(RayFilter::RayReconstruction(_))) {
            aa::jittered(vp, self.size, self.size, self.index)
        } else {
            (vp, [0.; 2])
        };
        let camera = FilterCamera {
            view: view.camera,
            projection: vp * view.camera.inverse(),
            jitter: jitter.map(|x| -x),
            generation: self.generation,
        };
        let start = Instant::now();
        let query = scene.queries(&mut self.queries, |_| QueryFlags::default())?;
        let submissions = record_passes(|jobs| {
            jobs.push(
                self.hits
                    .run(
                        query,
                        PrimaryCamera {
                            view_projection: matrix,
                            generation: self.generation,
                            ..Default::default()
                        },
                    )?
                    .measured("Primary visibility", start, 0),
            );
            let start = Instant::now();
            let job = self.transport.render(
                query,
                &self.hits,
                &self.lights,
                TransportSettings {
                    mode: config.mode,
                    frame: self.index,
                    reuse: config.reuse,
                    rays: ReferenceSettings {
                        samples: config.samples,
                        max_bounces: config.bounces,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            );
            if let Some(j) = self.transport.take_sampling_submission() {
                jobs.push(j.measured("Light sampling", start, 0));
            }
            for j in self.transport.drain_chunks() {
                jobs.push(j.measured("Ray transport", start, 0));
            }
            if let Some(j) = self.transport.take_transport_submission() {
                jobs.push(j.measured("Ray transport", start, 0));
                jobs.push(job?.measured("Radiance cache", start, 0));
            } else {
                jobs.push(job?.measured("Ray transport", start, 0));
            }
            let color = if let Some(filter) = &mut self.filter {
                let start = Instant::now();
                jobs.push(filter.run(&self.hits, &self.transport, camera)?.measured(
                    "Ray filter",
                    start,
                    0,
                ));
                filter.output()
            } else {
                self.transport.output()
            }
            .ok_or_else(|| invalid("missing ray radiance"))?;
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
            triangles: scene
                .instances
                .iter()
                .map(|i| u64::from(i.geometry.original.count / 3))
                .sum(),
            surface_bytes: pixels
                * (16
                    * (4 + 9
                        + 4
                        + 2
                        + if config.cache != RadianceCache::Native {
                            15
                        } else if self.transport.split_signals {
                            12
                        } else {
                            0
                        })
                    + if self.filter.is_some() { 88 } else { 0 }),
            ..Default::default()
        };
        Ok(SceneFrame { submissions, stats })
    }
}
impl Renderer3D {
    /// Last submitted scene-linear image, before exposure and tone mapping.
    #[must_use]
    pub fn ray_output(&self) -> Option<&NativeTexture> {
        let v = self.rays.as_ref().filter(|v| v.ready)?;
        v.filter
            .as_ref()
            .map_or_else(|| v.transport.output(), GpuRayFilter::output)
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
        if let Some(v) = &mut renderer.rays {
            v.ready = false;
        }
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
        settings.validate()?;
        if renderer.rays.as_ref().is_none_or(|v| {
            v.size != size
                || v.settings
                    != RaySettings {
                        exposure: v.settings.exposure,
                        ..settings
                    }
        }) {
            renderer.rays = Some(Box::new(Viewport::new(&renderer.context, size, settings)?));
            renderer.pbr = None;
        }
        let viewport = renderer
            .rays
            .as_mut()
            .ok_or_else(|| invalid("missing ray viewport"))?;
        viewport.settings.exposure = settings.exposure;
        let result = viewport.render(self, target, view, lights);
        if result.is_err() {
            viewport.reset();
        }
        result
    }
}
