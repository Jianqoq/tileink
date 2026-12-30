//! Host boundary. Submit visibility before requesting lighting resources.
//! Publish history only after display and lighting have both recorded.
use super::{
    super::{
        GpuLights, GpuVisibility, MeshLight, PaletteChange, PrimaryCamera, QueryCache,
        raster::Raster,
    },
    AntiAliasing, GpuEnvironment, Intersection, Light, Mat4, Report, Result, SamplingDevice,
    SceneFrame, Settings, View, World, frame, invalid, pbr, software,
};
use crate::scene3d::{SceneStats, aa, pbr::rays::output, record_passes, resolution::Resolution};
use crate::{NativeContext, NativeTexture, ShaderTextureFormat};
use std::rc::{Rc, Weak};

/// Persistent resources for a single camera. Sharing a scene does not share light samples.
pub struct Renderer {
    device: SamplingDevice,
    sky: Option<GpuEnvironment>,
    resolution: Resolution,
    screen: Option<Screen>,
    last: Option<Report>,
}

pub(super) struct History {
    pub vp: Mat4,
    unjittered: Mat4,
    pub jitter: [f32; 2],
    world: Weak<()>,
    settings: Settings,
    key: Option<frame::Key>,
    next: u32,
}
struct Screen {
    size: [u32; 2],
    geometry: QueryCache,
    portable: Option<software::Scene>,
    raster: Option<Raster>,
    visibility: GpuVisibility,
    sources: GpuLights,
    emissive: Vec<MeshLight>,
    fallback: [f32; 3],
    display: output::Display,
    passes: frame::Pipeline,
    history: Option<History>,
}

impl Renderer {
    #[must_use]
    pub fn new(context: &NativeContext) -> Self {
        Self {
            device: SamplingDevice::new(context),
            sky: None,
            resolution: Resolution::default(),
            screen: None,
            last: None,
        }
    }
    /// Replace the environment. Passing None restores the per-frame constant.
    /// # Errors
    /// Textures must be resident on this device.
    pub fn set_environment(&mut self, sky: Option<GpuEnvironment>) -> Result<()> {
        if sky
            .as_ref()
            .is_some_and(|e| !e.on_device(&self.device.context))
        {
            return Err(invalid("foreign hybrid environment"));
        }
        if let Some(view) = &mut self.screen {
            view.sources
                .set_viewport_environment(sky.clone(), view.fallback)?;
        }
        self.sky = sky;
        self.reset();
        Ok(())
    }

    /// Invalidate previous camera data and all temporal consumers together.
    pub fn reset(&mut self) {
        self.last = None;
        if let Some(s) = &mut self.screen {
            s.history = None;
            s.passes.invalidate_probes();
            s.display.reset_exposure();
        }
    }

    #[must_use]
    pub const fn report(&self) -> Option<Report> {
        self.last
    }

    /// Last completed recording, before display transfer and exposure.
    #[must_use]
    pub fn linear(&self) -> Option<&NativeTexture> {
        self.last?;
        Some(self.screen.as_ref()?.passes.output())
    }

    /// # Errors
    /// Invalid settings, foreign resources, allocation or recording errors.
    pub fn render(
        &mut self,
        scene: &pbr::Scene<'_>,
        target: &NativeTexture,
        view: View,
        settings: impl std::borrow::Borrow<Settings>,
        lamps: &[Light],
    ) -> Result<SceneFrame> {
        match self.record(scene, target, view, settings.borrow(), lamps) {
            Ok((ticket, report)) => {
                self.last = Some(report);
                Ok(ticket)
            }
            Err(error) => {
                self.reset();
                Err(error)
            }
        }
    }

    fn record(
        &mut self,
        scene: &pbr::Scene<'_>,
        target: &NativeTexture,
        view: View,
        requested: &Settings,
        lamps: &[Light],
    ) -> Result<(SceneFrame, Report)> {
        requested.validate()?;
        let device = &self.device;
        let context = &device.context;
        if target.array
            || target.size.contains(&0)
            || target.format != ShaderTextureFormat::Rgba8Unorm
            || !context.shares_device(&target.context)
        {
            return Err(invalid("invalid hybrid destination"));
        }
        let output_size = target.size;
        let matrix = view.matrices(output_size)?;
        let mut settings = *requested;
        let size = if let AntiAliasing::SuperResolution(preset) = settings.anti_aliasing
            && settings.temporal()
        {
            self.resolution.select(preset);
            let plan = self.resolution.plan(context, output_size, true);
            if !plan.active() {
                settings.anti_aliasing = AntiAliasing::Tsr;
                settings.tsr_scale = 1.;
            }
            plan.input
        } else {
            settings.input_size(output_size)
        };
        let backend = settings
            .intersection
            .resolve(device.supports_ray_queries())?;
        let (analytic_key, other) = settings.direct.key.split(lamps)?;
        if self
            .screen
            .as_ref()
            .is_none_or(|s| s.size != output_size || s.visibility.extent().1 != size)
        {
            let mut visibility = GpuVisibility::for_hybrid(device, size)?;
            visibility.enable_motion();
            let mut sources = GpuLights::new(device, &[])?;
            sources.set_viewport_environment(self.sky.clone(), settings.environment)?;
            self.screen = Some(Screen {
                size: output_size,
                geometry: QueryCache::new(device),
                portable: None,
                raster: None,
                visibility,
                sources,
                emissive: Vec::new(),
                fallback: settings.environment,
                display: output::Display::new(
                    context,
                    output_size,
                    settings.display,
                    settings.metering,
                )?,
                passes: frame::Pipeline::new(device, size)?,
                history: None,
            });
        }
        let s = self
            .screen
            .as_mut()
            .ok_or_else(|| invalid("hybrid viewport was not allocated"))?;
        if s.fallback != settings.environment {
            if self.sky.is_none() {
                s.sources
                    .set_viewport_environment(None, settings.environment)?;
            }
            s.fallback = settings.environment;
        }
        s.display
            .update(context, output_size, settings.display, settings.metering)?;
        let update = s.visibility.sync_palette(scene, false)?;
        let key = if let Some(lamp) = analytic_key {
            frame::Key::analytic(lamp, settings.direct.angular_radius)
        } else if settings.direct.key == super::KeyLight::FirstDirectional
            && s.visibility.hybrid_palette()?.program.is_none()
        {
            self.sky
                .as_ref()
                .and_then(GpuEnvironment::daylight_sun)
                .map(|sun| frame::Key {
                    toward: sun.toward,
                    irradiance: sun.irradiance,
                    radius: sun.radius,
                    source: frame::KeySource::Daylight,
                })
        } else {
            None
        };
        let lights_changed = s.sources.update(&other)?;
        s.sources.sync_material_lights(scene, &mut s.emissive)?;
        // Empty hardware structures are not portable. The empty compute tree answers misses.
        let world = if backend == Intersection::Software || scene.instances.is_empty() {
            World::Compute(software::Scene::prepare(&mut s.portable, context, scene)?)
        } else {
            s.portable = None;
            World::Device(scene.transport_queries(&mut s.geometry)?)
        };
        let handle = Rc::downgrade(world.bound().identity());
        let previous = s.history.as_ref().filter(|h| {
            !lights_changed
                && update == PaletteChange::Unchanged
                && h.key.map(|key| key.source) == key.map(|key| key.source)
                && requested.shares_history(&h.settings)
                && (h.world.ptr_eq(&handle)
                    || world.parent().is_some_and(|parent| h.world.ptr_eq(parent)))
        });
        let index = previous.map_or(0, |h| h.next);
        let (vp, jitter) = if settings.temporal() {
            let phases = aa::NATIVE_PHASES * if size == output_size { 1 } else { 4 };
            aa::film_jitter(matrix, size, index, phases)
        } else {
            (matrix, [0.; 2])
        };
        let primary = PrimaryCamera {
            view_projection: vp,
            mask: super::super::CAMERA_MASK,
            generation: settings.generation,
            ..Default::default()
        };
        let input = frame::Input {
            settings: &settings,
            world,
            lights: &s.sources,
            index,
            key,
            view,
            projection: matrix * view.camera.inverse(),
            vp,
            jitter,
            previous,
            stable_probes: previous.is_some_and(|h| {
                h.world.ptr_eq(&handle)
                    && h.key == key
                    && h.settings.environment == requested.environment
            }),
            stationary_eye: previous.is_some_and(|h| h.unjittered == matrix),
            output_size,
        };
        s.visibility.set_pose_retention(
            matches!(world, World::Device(_)) && settings.reflections.is_some(),
        );
        let mut rasterized = false;
        let submissions = record_passes(|jobs| {
            rasterized = s.visibility.hybrid_primary(
                world,
                primary,
                previous.map(|h| h.vp),
                &mut s.raster,
                jobs,
            )?;
            s.passes.render(&input, &s.visibility, jobs)?;
            output::submit(
                &s.display,
                context,
                s.passes.output(),
                settings.exposure,
                target,
                jobs,
                true,
            )
        })
        .inspect_err(|_| s.passes.invalidate_probes())?;
        let (intersection, opacity_mapped_triangles, traversal) = match world {
            World::Compute(scene) => (Intersection::Software, 0, scene.bytes()),
            World::Device(scene) => (Intersection::Hardware, scene.opacity_mapped_triangles(), 0),
        };
        let [shadows, specular, diffuse] = s.passes.active;
        let report = Report {
            intersection,
            rasterized,
            shading_size: size,
            output_size,
            frame: index,
            opacity_micromaps_supported: device.supports_opacity_micromaps(),
            opacity_mapped_triangles,
            history_valid: previous.is_some(),
            shadows,
            specular,
            diffuse,
            diffuse_filter: (diffuse == super::Denoiser::Nrd).then_some(settings.diffuse_filter),
            anti_aliasing: s.passes.aa.active(),
            fsr_version: s.passes.aa.fsr_version(),
        };
        let pixels = u64::from(size[0]) * u64::from(size[1]);
        let stats = SceneStats {
            triangles: world.triangles(),
            gpu_visibility: rasterized,
            surface_bytes: s.passes.bytes() + traversal + pixels * if rasterized { 76 } else { 64 },
            ..SceneStats::default()
        };
        s.history = Some(History {
            vp,
            unjittered: matrix,
            jitter,
            world: handle,
            settings: *requested,
            key,
            next: index.wrapping_add(1),
        });
        Ok((SceneFrame { submissions, stats }, report))
    }
}
