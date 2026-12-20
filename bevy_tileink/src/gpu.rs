mod profile;
mod residency;
use profile::Pending;
pub use profile::{FrameProfile, PassProfile};
use residency::Residency;
mod update;
use crate::{
    RenderFrame,
    asset::{Model, Primitive},
    camera::Orbit,
    settings::{Filter, Settings},
};
use glam::Vec3;
use std::rc::Rc;
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
use tileink::{NativeContext, NativeError, NativeSubmission, NativeTexture, scene3d::*};
pub use update::UploadPlan;
type Result<T> = std::result::Result<T, NativeError>;

mod adaptive;
mod lod;
mod skin;
struct Geometry {
    // The indexed default keeps its regular representation. Inspect a real
    // streamed cut lazily without changing other viewports' draw paths.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    diagnostic: std::cell::OnceCell<Mesh>,
    // Prepared only on the first clustered ray draw. Reuse the resident
    // vertex stream, including color-set overrides and deformed poses.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    clustered: std::cell::OnceCell<Mesh>,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    continuous: std::cell::OnceCell<Mesh>,
    deformer: Option<tileink::scene3d::deform::Deformer>,
    full: Mesh,
    simplified: Vec<(Mesh, f32)>,
    error_axis: LodErrorAxis,
}
impl Geometry {
    fn attributes(p: &Primitive, set: usize) -> std::borrow::Cow<'_, [pbr::Attributes]> {
        if let Some(colors) = set.checked_sub(1).and_then(|i| p.colors.get(i)) {
            let mut overrides = p.attributes.clone();
            for (a, &c) in overrides.iter_mut().zip(colors) {
                a.color = c;
            }
            std::borrow::Cow::Owned(overrides)
        } else {
            std::borrow::Cow::Borrowed(&p.attributes)
        }
    }
    fn new(ctx: &NativeContext, p: &Primitive, set: usize) -> Result<Self> {
        let attributes = &Self::attributes(p, set);
        // Large rigid meshes use the native cluster hierarchy when the
        // viewport opts into a positive screen-space error. Deformed meshes
        // retain joint-space bounds and exact topology.
        let authored = p.bind.is_none() && !p.lods.is_empty() && set == 0;
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let paged = !authored && p.bind.is_none() && p.indices.len() >= 3 * 8192;
        #[cfg(not(any(feature = "dx12", feature = "vulkan")))]
        let paged = false;
        let full = if paged {
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            {
                if cfg!(feature = "streamed-geometry") {
                    Mesh::streamed(ctx, &p.vertices, &p.indices, attributes, 160 << 20)?
                } else {
                    Mesh::virtualized(ctx, &p.vertices, &p.indices, attributes)?
                }
            }
            #[cfg(not(any(feature = "dx12", feature = "vulkan")))]
            {
                unreachable!()
            }
        } else {
            Mesh::with_attributes(ctx, &p.vertices, &p.indices, attributes)?
        };
        let mut simplified = Vec::new();
        if authored {
            for level in &p.lods {
                simplified.push((
                    Mesh::with_attributes(ctx, &level.vertices, &level.indices, &level.attributes)?,
                    level.error,
                ));
            }
        } else if !paged && p.bind.is_none() {
            lod::simplify(&p.vertices, attributes, &p.indices, |v, a, i, error| {
                simplified.push((Mesh::with_attributes(ctx, v, i, a)?, error));
                Ok(())
            })?;
        }
        Ok(Self {
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            diagnostic: Default::default(),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            clustered: Default::default(),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            continuous: Default::default(),
            full,
            simplified,
            error_axis: if authored {
                p.lods[0].axis
            } else {
                LodErrorAxis::Any
            },
            deformer: skin::upload(ctx, p, attributes)?,
        })
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    fn inspect_geometry(&self, ctx: &NativeContext, p: &Primitive) -> Result<LodChain<'_>> {
        if p.bind.is_some() || (cfg!(feature = "streamed-geometry") && p.indices.len() >= 3 * 8192)
        {
            return self.chain();
        }
        if self.diagnostic.get().is_none() {
            let mesh = Mesh::streamed(ctx, &p.vertices, &p.indices, &p.attributes, 160 << 20)?;
            let _ = self.diagnostic.set(mesh);
        }
        Ok(LodChain::new(
            self.diagnostic.get().expect("stream prepared"),
        ))
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    fn continuous_chain(&self, p: &Primitive, set: usize) -> Result<LodChain<'_>> {
        if self.continuous.get().is_none() {
            let mesh = self.full.continuous_lod_variant(
                &p.vertices,
                &p.indices,
                Some(&Self::attributes(p, set)),
            )?;
            let _ = self.continuous.set(mesh);
        }
        Ok(LodChain::new(
            self.continuous.get().expect("continuous geometry prepared"),
        ))
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    fn ray_chain(&self, primitive: &Primitive) -> Result<LodChain<'_>> {
        if primitive.indices.len() <= 3 * 64 {
            return self.chain();
        }
        if self.clustered.get().is_none() {
            let mesh = self
                .full
                .spatial_ray_variant(&primitive.vertices, &primitive.indices)?;
            let _ = self.clustered.set(mesh);
        }
        self.chain_for(self.clustered.get().expect("spatial ray mesh prepared"))
    }
    fn chain(&self) -> Result<LodChain<'_>> {
        self.chain_for(&self.full)
    }
    fn chain_for<'a>(&'a self, full: &'a Mesh) -> Result<LodChain<'a>> {
        let mut chain = LodChain::new(full).with_error_axis(self.error_axis);
        for (mesh, error) in &self.simplified {
            chain.push(mesh, *error)?;
        }
        Ok(chain)
    }
}

/// Inputs borrowed for one draw. Both embedded and standalone hosts submit
/// the same extracted world, material table and camera.
pub struct View<'a> {
    pub model: &'a Model,
    pub frame: &'a RenderFrame,
    pub camera: Orbit,
    pub settings: Settings,
    pub bounds: (Vec3, f32),
    pub variant: Option<usize>,
    pub color_set: usize,
}

pub struct Gpu {
    pub stats: String,
    local_bounds: Rc<Vec<Option<update::Extent>>>,
    pub ctx: NativeContext,
    renderer: Renderer3D,
    meshes: Vec<Rc<Geometry>>,
    previous: std::collections::HashMap<u64, Rc<tileink::scene3d::deform::Stream>>,
    streams: Rc<std::cell::RefCell<skin::Streams>>,
    color_set: usize,
    atlas: Rc<pbr::Atlas>,
    residency: Rc<Residency>,
    target: Option<NativeTexture>,
    pending: VecDeque<Pending>,
    completed: profile::Completed,
    last: Option<Instant>,
    gpu_ms: Option<f64>,
    adaptive: adaptive::Adaptive,
    attachment_bytes: u64,
}
impl Drop for Gpu {
    fn drop(&mut self) {
        // A closed window or replaced model may never schedule another frame.
        // Retire every outstanding lease while its queue owner is still alive.
        for receipt in self.pending.drain(..).flat_map(|job| job.receipts) {
            if let Err(error) = receipt.wait() {
                eprintln!("Retiring viewport submission failed: {error}");
            }
        }
    }
}
impl Gpu {
    pub(crate) fn water_readings(&self) -> Option<tileink::scene3d::pbr::WaterReadings> {
        self.renderer.water_readings()
    }
    /// Bound animated geometry with cached morph extrema and the convex hull
    /// of joint-transformed boxes. No per-frame vertex walk or GPU readback.
    pub fn bounds(&self, frame: &RenderFrame) -> Option<(Vec3, f32)> {
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = -min;
        for o in &frame.instances {
            let Some(Some(extent)) = self
                .residency
                .bounds(o.segment, &self.local_bounds)
                .get(o.source)
            else {
                continue;
            };
            let (center, half) = extent.posed(frame.poses.get(&o.motion_key), o.world);
            min = min.min(center - half);
            max = max.max(center + half);
        }
        let radius = (max - min).length() * 0.5;
        (radius.is_finite() && radius > 0.).then_some(((min + max) * 0.5, radius))
    }
    pub fn prewarm_graph(&self, settings: Settings, transparent: bool) -> Result<bool> {
        let coverage = settings
            .filter
            .on_device(crate::ReconstructionSupport::query(&self.ctx), |m| {
                self.ctx.supports_msaa(m)
            })
            .coverage();
        self.atlas.prepare_graph(
            &self.ctx,
            coverage,
            transparent || settings.sky || settings.ocean.enabled || settings.effects.enabled(),
            false,
        )
    }
    pub fn progressive_materials(&mut self, enable: bool) {
        self.renderer.set_progressive_materials(enable);
    }
    pub fn material_pending(&self) -> bool {
        self.renderer.material_pending()
    }
    pub fn reset_history(&mut self) {
        self.previous.clear();
        self.renderer.reset_history();
    }
    pub fn new(ctx: &NativeContext, model: &Model) -> Result<Self> {
        let mut ctx = ctx.clone();
        ctx.set_gpu_timing(ctx.capabilities().gpu_timestamps)?;
        let meshes = model
            .primitives
            .iter()
            .map(|p| Geometry::new(&ctx, p, 0).map(Rc::new))
            .collect::<Result<_>>()?;
        let (atlas, receipt) = crate::asset::texture::upload(&ctx, model)?;
        Ok(Self {
            stats: String::new(),
            local_bounds: Rc::new(update::bounds(model)),
            renderer: Renderer3D::new(&ctx),
            meshes,
            previous: Default::default(),
            streams: Default::default(),
            color_set: 0,
            atlas: Rc::new(atlas),
            residency: Rc::default(),
            target: None,
            pending: VecDeque::from([Pending::upload(vec![receipt])]),
            completed: Default::default(),
            last: None,
            gpu_ms: None,
            adaptive: Default::default(),
            attachment_bytes: 0,
            ctx,
        })
    }

    /// Only immutable assets cross a view boundary. Queue receipts, surfaces
    /// and temporal histories remain owned by the viewport which produced them.
    pub fn fork_view(&self) -> Self {
        Self {
            stats: String::new(),
            local_bounds: self.local_bounds.clone(),
            ctx: self.ctx.clone(),
            renderer: Renderer3D::new(&self.ctx),
            meshes: self.meshes.clone(),
            previous: Default::default(),
            streams: Default::default(),
            color_set: self.color_set,
            atlas: self.atlas.clone(),
            residency: self.residency.clone(),
            target: None,
            pending: VecDeque::new(),
            completed: Default::default(),
            last: None,
            gpu_ms: None,
            adaptive: Default::default(),
            attachment_bytes: 0,
        }
    }
    /// Rebind a companion view after a transactional upload. The existing
    /// pipeline cache and render targets continue to serve the same viewport.
    pub fn sync_view(&mut self, source: &Gpu) {
        if !self.ctx.shares_device(&source.ctx) {
            *self = source.fork_view();
            return;
        }
        if !Rc::ptr_eq(&self.local_bounds, &source.local_bounds)
            || self.color_set != source.color_set
        {
            self.local_bounds = source.local_bounds.clone();
            self.meshes.clone_from(&source.meshes);
            self.color_set = source.color_set;
            self.atlas = source.atlas.clone();
            self.reset_history();
        }
    }
    /// Only companion cameras observing the same simulation can share live streams.
    pub(crate) fn sync_observer(&mut self, source: &Gpu) {
        self.sync_view(source);
        self.streams = source.streams.clone();
        self.residency = source.residency.clone();
    }
    pub fn finish_frame(&mut self) -> Result<(Option<f64>, u64)> {
        self.retire(true)?;
        Ok((self.gpu_ms, self.attachment_bytes))
    }
    fn retire(&mut self, wait: bool) -> Result<()> {
        while let Some(work) = self.pending.front() {
            if !wait
                && self.pending.len() < 3
                && let Some(last) = work.receipts.last()
                && !last.is_complete()?
            {
                break;
            }
            if let Some(done) = self.pending.pop_front()
                && let Some(frame) = done.complete()?
            {
                self.gpu_ms = frame.gpu().map(|t| t.as_secs_f64() * 1000.);
                self.completed.push(frame);
            }
        }
        Ok(())
    }

    pub fn draw(&mut self, s: View<'_>, size: [u32; 2]) -> Result<NativeTexture> {
        self.draw_camera(s, size, None)
    }
    pub fn draw_camera(
        &mut self,
        s: View<'_>,
        size: [u32; 2],
        camera: Option<tileink::scene3d::View>,
    ) -> Result<NativeTexture> {
        let start = Instant::now();
        self.retire(false)?;
        if self.color_set != s.color_set {
            let changes = s
                .model
                .primitives
                .iter()
                .enumerate()
                .filter(|(_, p)| !p.colors.is_empty())
                .map(|(id, p)| Ok((id, Geometry::new(&self.ctx, p, s.color_set)?)))
                .collect::<Result<Vec<_>>>()?;
            for (id, mesh) in changes {
                self.meshes[id] = Rc::new(mesh);
            }
            self.color_set = s.color_set;
            self.reset_history();
        }
        let [w, h] = size;
        let (mut cfg, clouds) = s.settings.weather_at(s.frame.elapsed)?;
        self.renderer.set_clouds(clouds)?;
        self.renderer.set_async_sky(cfg.async_sky);
        // A debug frame is always a native sample, never a blend of
        // unrelated meshlet colors from multiple frames or MSAA samples.
        if cfg.debug.geometry() || cfg.debug == DebugView::MaterialCost {
            cfg.filter = Filter::Off;
            cfg.upscale = SuperResolution::Off;
            if cfg.debug.geometry() && cfg.lod == 0. {
                cfg.lod = 1.;
            }
        }
        // Debug views use geometry colors. Ray frames own their samples and
        // temporal filter and never inherit a raster upscaler or MSAA.
        let rays = cfg
            .sampling
            .rays
            .settings()
            .filter(|_| cfg.debug == DebugView::Color);
        if rays.is_some() {
            let options = cfg.sampling.rays;
            cfg.lod = if options.continuous_lod {
                options.lod_error_pixels
            } else {
                0.
            };
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            self.renderer
                .set_lod_cache_budget(u64::from(options.lod_cache_mib) << 20);
            cfg.filter = Filter::Off;
            cfg.upscale = SuperResolution::Off;
        }
        if cfg.filter == Filter::Auto {
            cfg.filter = self.adaptive.select(
                camera.unwrap_or_else(|| s.camera.view()).camera,
                s.frame.elapsed,
                size,
                cfg.sampling.target_fps,
                self.gpu_ms,
            );
        } else {
            self.adaptive = Default::default();
        }
        let limit = self.ctx.capabilities().max_texture_dimension;
        let support = crate::ReconstructionSupport::query(&self.ctx);
        if !support.supports(cfg.upscale) {
            cfg.upscale = SuperResolution::Off;
        }
        cfg.filter = if cfg.upscale != SuperResolution::Off {
            Filter::Off
        } else {
            adaptive::resolve(cfg.filter, size, limit, |m| self.ctx.supports_msaa(m))
                .on_device(support, |m| self.ctx.supports_msaa(m))
        };
        let supersampling = cfg.filter.supersampling();
        self.renderer.set_supersampling(supersampling);
        if self.target.as_ref().is_none_or(|t| t.size() != (w, h)) {
            self.target = Some(self.ctx.create_texture(w, h)?);
        }
        let target = self.target.as_ref().expect("allocated view");
        let mut streams = self.streams.borrow_mut();
        // Retire and time all compute and graphics submissions as one frame.
        // Keep even partially submitted work alive if a later pass fails.
        self.pending.push_back(Pending::default());
        let work = self.pending.back_mut().unwrap();
        // A geometry error tolerance never changes animation sampling for rays.
        let sampling = (rays.is_none() && s.settings.lod > 0.).then(|| skin::Sampling {
            view: camera.unwrap_or_else(|| s.camera.view()),
            height: h.saturating_mul(supersampling as u32),
            bounds: &self.local_bounds,
        });
        streams.prepare(
            s.frame,
            s.model,
            &self.meshes,
            &self.residency,
            &mut work.receipts,
            sampling,
        )?;
        let mut current = std::collections::HashMap::new();
        let mut draws = vec![];
        let mut last = 0;
        for object in &s.frame.instances {
            if object.id <= last {
                return Err(NativeError::Recording(
                    "expected unique nonzero object IDs".into(),
                ));
            }
            last = object.id;
            if !object.visible {
                continue;
            }
            let source = self
                .residency
                .source(object.segment, s.model, &self.meshes)?;
            let n = source.model.nodes.get(object.source).ok_or_else(|| {
                NativeError::Recording("object references a missing model node".into())
            })?;
            for j in n.primitives.clone() {
                let id = (u64::from(object.motion_key) << 32) | j as u64;
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                let mut chain = if cfg.debug.geometry() {
                    source.meshes[j].inspect_geometry(&self.ctx, &source.model.primitives[j])?
                } else if rays.is_some()
                    && cfg.lod > 0.
                    && source.model.primitives[j].indices.len() > 3 * 128
                    && source.model.primitives[j].bind.is_none()
                {
                    source.meshes[j].continuous_chain(&source.model.primitives[j], s.color_set)?
                } else if rays.is_some_and(|r| r.geometry == pbr::RayGeometry::RtxMegaGeometry) {
                    source.meshes[j].ray_chain(&source.model.primitives[j])?
                } else {
                    source.meshes[j].chain()?
                };
                #[cfg(not(any(feature = "dx12", feature = "vulkan")))]
                let mut chain = source.meshes[j].chain()?;
                if let Some(stream) = streams.get(id) {
                    let old = self.previous.get(&id).filter(|p| !Rc::ptr_eq(p, stream));
                    if rays.is_some()
                        || cfg.filter.temporal()
                        || cfg.upscale != SuperResolution::Off
                        || cfg.effects.shutter > 0.
                    {
                        current.insert(id, stream.clone());
                    }
                    chain = chain.with_stream(stream, old.map(|p| &**p))?;
                }
                let local = source.material(object, j, s.variant)?;
                draws.push((chain, id, object.world, source.offset + local));
            }
        }
        let instances: Vec<_> = draws
            .iter()
            .map(|(geometry, id, world, material)| pbr::Instance {
                geometry,
                motion_id: *id,
                model: *world,
                material: *material,
            })
            .collect();
        self.renderer.set_debug_view(cfg.debug);
        self.renderer
            .set_super_resolution(if cfg.upscale == SuperResolution::Off {
                cfg.filter.native()
            } else {
                cfg.upscale
            });
        self.renderer.set_effects(cfg.effects)?;
        self.renderer.set_emitters(&s.frame.particles)?;
        self.renderer
            .set_curves(&s.frame.curves, cfg.sampling.curve_width)?;
        let materials = if self.residency.pages_active() {
            &self.residency.materials
        } else {
            &s.model.materials
        };
        let scene = pbr::Scene {
            atlas: self.residency.atlas.as_ref().unwrap_or(&self.atlas),
            materials,
            instances: &instances,
            msaa: cfg.filter.coverage(),
            max_error_pixels: cfg.lod,
            max_transparent_layers: 8,
        };
        let frame = if let Some(options) = rays
            && !instances.is_empty()
        {
            let mut lights = std::borrow::Cow::Borrowed(&s.frame.lights[..]);
            if cfg.sampling.rays.key > 0. {
                lights
                    .to_mut()
                    .push(tileink::scene3d::sampling::scene::Light::lux(
                        (-cfg.sky_direction()).to_array(),
                        [cfg.sampling.rays.key; 3],
                    ));
            }
            scene.render_rays(
                &mut self.renderer,
                target,
                size,
                camera.unwrap_or_else(|| s.camera.view()),
                options,
                &lights,
            )?
        } else {
            scene.render(
                &mut self.renderer,
                target,
                size,
                camera.unwrap_or_else(|| s.camera.view()),
                pbr::Scenery {
                    sky_direction: cfg.sky_direction(),
                    sky_color: Vec3::splat(cfg.sky_brightness),
                    atmosphere: cfg.sky.then_some(cfg.atmosphere),
                    ocean: pbr::Ocean {
                        time: cfg.ocean.time + s.frame.elapsed,
                        ..cfg.ocean
                    },
                },
            )?
        };
        let instance_count = instances.len();
        self.previous = current;
        self.attachment_bytes = frame.stats.surface_bytes + 4 * u64::from(w) * u64::from(h);
        work.receipts.extend(frame.submissions);
        work.frame = Some(FrameProfile {
            start,
            cpu: start.elapsed(),
            size,
            scene: frame.stats,
            attachment_bytes: self.attachment_bytes,
            meshes: self.meshes.len() + self.residency.meshes,
            images: s.model.images.len() + self.residency.images,
            materials: materials.len(),
            instances: instance_count,
            poses: s.frame.poses.len(),
            passes: Vec::with_capacity(work.receipts.len()),
        });
        let interval = self
            .last
            .replace(start)
            .map(|last| start.duration_since(last).as_secs_f64())
            .unwrap_or(0.);
        let fps = if (0.001..0.3).contains(&interval) {
            format!("{:.0} fps", 1. / interval)
        } else {
            "Idle".into()
        };
        let gpu = self
            .gpu_ms
            .map_or_else(|| "—".into(), |v| format!("{v:.2} ms"));
        let cpu = start.elapsed().as_secs_f64() * 1000.;
        self.stats = format!(
            "{fps}     CPU {cpu:.2} ms     GPU {gpu}     {} tris     {:.1} MiB     {w} × {h}",
            frame.stats.triangles,
            self.attachment_bytes as f64 / 1048576.
        );
        if let Some(options) = rays
            && instance_count > 0
        {
            self.stats
                .push_str(&format!("    {:?} · {} spp", options.mode, options.samples));
        } else if cfg.filter != s.settings.filter {
            self.stats.push_str(&format!(
                "    {} → {}",
                s.settings.filter.label(),
                cfg.filter.label()
            ));
        }
        Ok(target.clone())
    }
}
