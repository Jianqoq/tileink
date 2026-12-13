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

fn studio_sky() -> Vec<u8> {
    let mut sky = Vec::new();
    for y in 0..64 {
        for x in 0..128 {
            let light = match (x, y) {
                (8..=26, 8..=35) | (68..=86, 3..=19) | (108..=112, 12..=41) => [255, 251, 240],
                (_, 0..=32) => [148, 164, 190],
                (_, 33..=36) => [72, 80, 92],
                _ => [46, 49, 54],
            };
            sky.extend(light);
            sky.push(255);
        }
    }
    sky
}
mod skin;
struct Geometry {
    deformer: Option<tileink::scene3d::deform::Deformer>,
    full: Mesh,
    simplified: Option<(Mesh, f32)>,
}
impl Geometry {
    fn new(ctx: &NativeContext, p: &Primitive, set: usize) -> Result<Self> {
        let mut overrides;
        let attributes = if let Some(colors) = set.checked_sub(1).and_then(|i| p.colors.get(i)) {
            overrides = p.attributes.clone();
            for (a, &c) in overrides.iter_mut().zip(colors) {
                a.color = c;
            }
            &overrides
        } else {
            &p.attributes
        };
        let full = Mesh::with_attributes(ctx, &p.vertices, &p.indices, attributes)?;
        let mut simplified = None;
        if p.indices.len() >= 300 {
            let view = meshopt::VertexDataAdapter::new(
                bytemuck::cast_slice(&p.vertices),
                size_of::<Vertex>(),
                0,
            )
            .map_err(|e| NativeError::Recording(e.to_string().into()))?;
            let mut error = 0.;
            let indices = meshopt::simplify(
                &p.indices,
                &view,
                p.indices.len() / 6 * 3,
                0.03,
                meshopt::SimplifyOptions::LockBorder,
                Some(&mut error),
            );
            if !indices.is_empty() && indices.len() < p.indices.len() {
                // Keep the original index space so secondary UVs, tangents and colors
                // cannot be remapped independently of positions.
                let bound = error.max(f32::EPSILON) * meshopt::simplify_scale(&view);
                if bound > 0. && bound.is_finite() {
                    simplified = Some((
                        Mesh::with_attributes(ctx, &p.vertices, &indices, attributes)?,
                        bound,
                    ));
                }
            }
        }
        Ok(Self {
            full,
            simplified,
            deformer: skin::upload(ctx, p, attributes)?,
        })
    }
    fn chain(&self) -> Result<LodChain<'_>> {
        let mut chain = LodChain::new(&self.full);
        if let Some((mesh, error)) = &self.simplified {
            chain.push(mesh, *error)?;
        }
        Ok(chain)
    }
}

/// Inputs borrowed for one draw. Both embedded and standalone hosts submit
/// the same extracted world, material table, camera and light rig.
pub struct View<'a> {
    pub model: &'a Model,
    pub frame: &'a RenderFrame,
    pub camera: Orbit,
    pub settings: Settings,
    pub bounds: (Vec3, f32),
    pub variant: Option<usize>,
    pub color_set: usize,
    pub environment_map: Option<&'a std::rc::Rc<pbr::EnvironmentMap>>,
    pub lights: &'a [pbr::Light],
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
    sky: NativeTexture,
    environment: Option<(std::rc::Rc<pbr::EnvironmentMap>, Rc<pbr::Environment>)>,
    target: Option<NativeTexture>,
    pending: VecDeque<Vec<NativeSubmission>>,
    last: Option<Instant>,
    gpu_ms: Option<f64>,
    attachment_bytes: u64,
}
impl Drop for Gpu {
    fn drop(&mut self) {
        // A closed window or replaced model may never schedule another frame.
        // Retire every outstanding lease while its queue owner is still alive.
        for receipt in self.pending.drain(..).flatten() {
            if let Err(error) = receipt.wait() {
                eprintln!("Retiring viewport submission failed: {error}");
            }
        }
    }
}
impl Gpu {
    /// Bound animated geometry with cached morph extrema and the convex hull
    /// of joint-transformed boxes. No per-frame vertex walk or GPU readback.
    pub fn bounds(&self, frame: &RenderFrame) -> Option<(Vec3, f32)> {
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = -min;
        for o in &frame.instances {
            let Some(Some(extent)) = self.local_bounds.get(o.source) else {
                continue;
            };
            let (mut center, mut half) = (extent.center, extent.half);
            let pose = frame.poses.get(&o.motion_key);
            if let Some(p) = pose {
                for (&w, &(lo, hi)) in p.weights.iter().zip(&extent.morph) {
                    center += (lo + hi) * (0.5 * w);
                    half += (hi - lo) * (0.5 * w.abs());
                }
            }
            let joints = pose.map_or(&[][..], |p| p.joints.as_slice());
            for &joint in joints.iter().chain(std::iter::once(&glam::Mat4::IDENTITY)) {
                let m = o.world * joint;
                let c = m.transform_point3(center);
                let h = glam::Mat3::from_mat4(m).abs() * half;
                min = min.min(c - h);
                max = max.max(c + h);
            }
        }
        let radius = (max - min).length() * 0.5;
        (radius.is_finite() && radius > 0.).then_some(((min + max) * 0.5, radius))
    }
    pub fn reset_history(&mut self) {
        self.previous.clear();
        self.renderer.reset_history();
    }
    pub fn new(ctx: &NativeContext, model: &Model) -> Result<Self> {
        let mut ctx = ctx.clone();
        ctx.set_gpu_timing(ctx.capabilities().gpu_timestamps)?;
        let sky = ctx.create_texture(128, 64)?;
        let meshes = model
            .primitives
            .iter()
            .map(|p| Geometry::new(&ctx, p, 0).map(Rc::new))
            .collect::<Result<_>>()?;
        let (atlas, receipt) = pbr::Atlas::upload(
            &ctx,
            model
                .images
                .iter()
                .map(|im| ([im.width(), im.height()], im.as_raw().as_slice())),
        )?;
        let upload = match sky.upload_rgba8(studio_sky()) {
            Ok(upload) => upload,
            Err(error) => {
                receipt.wait()?;
                return Err(error);
            }
        };
        Ok(Self {
            stats: String::new(),
            local_bounds: Rc::new(update::bounds(model)),
            renderer: Renderer3D::new(&ctx),
            meshes,
            previous: Default::default(),
            streams: Default::default(),
            color_set: 0,
            atlas: Rc::new(atlas),
            sky,
            environment: None,
            target: None,
            pending: VecDeque::from([vec![receipt, upload]]),
            last: None,
            gpu_ms: None,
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
            sky: self.sky.clone(),
            environment: self.environment.clone(),
            target: None,
            pending: VecDeque::new(),
            last: None,
            gpu_ms: None,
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
        self.streams = source.streams.clone();
        if !Rc::ptr_eq(&self.local_bounds, &source.local_bounds)
            || self.color_set != source.color_set
        {
            self.local_bounds = source.local_bounds.clone();
            self.meshes.clone_from(&source.meshes);
            self.color_set = source.color_set;
            self.atlas = source.atlas.clone();
            self.reset_history();
        }
        if source.environment.as_ref().is_some_and(|(src, _)| {
            self.environment
                .as_ref()
                .is_none_or(|(dst, _)| !Rc::ptr_eq(src, dst))
        }) {
            self.environment = source.environment.clone();
            self.reset_history();
        }
    }
    pub fn finish_frame(&mut self) -> Result<(Option<f64>, u64)> {
        self.retire(true)?;
        Ok((self.gpu_ms, self.attachment_bytes))
    }
    fn retire(&mut self, wait: bool) -> Result<()> {
        while let Some(work) = self.pending.front() {
            if !wait
                && self.pending.len() < 3
                && let Some(last) = work.last()
                && !last.is_complete()?
            {
                break;
            }
            if let Some(done) = self.pending.pop_front() {
                let mut time = Duration::ZERO;
                let mut failure = None;
                for receipt in done {
                    match receipt.wait_with_gpu_time() {
                        Ok(Some(t)) => time += t,
                        Ok(None) => {}
                        Err(error) => {
                            failure.get_or_insert(error);
                        }
                    }
                }
                if let Some(error) = failure {
                    return Err(error);
                }
                if !time.is_zero() {
                    self.gpu_ms = Some(time.as_secs_f64() * 1000.);
                }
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
        if let Some(map) = s.environment_map {
            if self
                .environment
                .as_ref()
                .is_none_or(|(current, _)| !std::rc::Rc::ptr_eq(current, map))
            {
                let (sky, upload) = map.upload(&self.ctx)?;
                self.pending.push_back(vec![upload]);
                self.environment = Some((map.clone(), Rc::new(sky)));
                self.reset_history();
            }
        } else if self.environment.take().is_some() {
            self.reset_history();
        }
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
        if self.target.as_ref().is_none_or(|t| t.size() != (w, h)) {
            self.target = Some(self.ctx.create_texture(w, h)?);
        }
        let target = self.target.as_ref().expect("allocated view");
        let mut streams = self.streams.borrow_mut();
        streams.prepare(s.frame, s.model, &self.meshes, &mut self.pending)?;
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
            let n = s.model.nodes.get(object.source).ok_or_else(|| {
                NativeError::Recording("object references a missing model node".into())
            })?;
            for j in n.primitives.clone() {
                let id = (u64::from(object.motion_key) << 32) | j as u64;
                let mut chain = self.meshes[j].chain()?;
                if let Some(stream) = streams.get(id) {
                    let old = self.previous.get(&id).filter(|p| !Rc::ptr_eq(p, stream));
                    if s.settings.filter == Filter::Taa {
                        current.insert(id, stream.clone());
                    }
                    chain = chain.with_stream(stream, old.map(|p| &**p))?;
                }
                draws.push((
                    chain,
                    id,
                    object.world,
                    s.model.primitives[j].selected(s.variant),
                ));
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
        let mut cfg = s.settings;
        cfg.filter = cfg.filter.on_device(|mode| self.ctx.supports_msaa(mode));
        let mut lighting = Lighting::new(&self.sky);
        lighting.samples = 8;
        lighting.exposure = cfg.exposure;
        lighting.environment_scale = cfg.environment;
        lighting.irradiance = Vec3::splat(cfg.intensity);
        lighting.shadow = cfg.shadows.then_some(ShadowMap {
            center: s.bounds.0,
            radius: s.bounds.1 * 1.1,
            bias: 0.002,
        });
        let light = Vec3::new(cfg.direction.sin(), 0.88, cfg.direction.cos());
        self.renderer.set_debug_view(cfg.debug);
        self.renderer.set_anti_aliasing(match cfg.filter {
            Filter::Off | Filter::Msaa2 | Filter::Msaa4 | Filter::Msaa8 => AntiAliasing::Off,
            Filter::Fxaa => AntiAliasing::Fxaa,
            Filter::Smaa => AntiAliasing::Smaa,
            Filter::Taa => AntiAliasing::Taa,
        });
        let mut lights = s.lights.to_vec();
        if cfg.fill > 0. {
            let center = s.bounds.0;
            let r = s.bounds.1;
            lights.push(pbr::Light::Point {
                position: center + Vec3::new(-1.6, 0.7, 1.) * r,
                intensity: Vec3::new(0.55, 0.7, 1.) * cfg.fill * r * r,
                range: 5. * r,
            });
            lights.push(pbr::Light::Directional {
                toward: Vec3::new(1., 0.5, -1.),
                irradiance: Vec3::new(1., 0.75, 0.5) * cfg.fill * 0.5,
            });
        }
        lights.extend(
            s.frame
                .lights
                .iter()
                .copied()
                .take(16usize.saturating_sub(lights.len())),
        );
        let frame = pbr::Scene {
            atlas: &self.atlas,
            materials: &s.model.materials,
            instances: &instances,
            msaa: cfg.filter.coverage(),
            max_error_pixels: cfg.lod,
            contact_radius: s.bounds.1 * cfg.contact,
            max_transparent_layers: 8,
        }
        .render(
            &mut self.renderer,
            target,
            size,
            camera.map_or_else(
                || s.camera.view(light),
                |v| tileink::scene3d::View { light, ..v },
            ),
            pbr::Illumination {
                primary: lighting,
                environment: self.environment.as_ref().map(|(_, env)| &**env),
                lights: &lights,
                cascades: cfg.cascades,
            },
        )?;
        self.previous = current;
        self.attachment_bytes = frame.stats.surface_bytes + 4 * u64::from(w) * u64::from(h);
        self.pending.push_back(frame.submissions);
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
        if cfg.filter != s.settings.filter {
            self.stats.push_str(&format!(
                "    {} → {}",
                s.settings.filter.label(),
                cfg.filter.label()
            ));
        }
        Ok(target.clone())
    }
}
