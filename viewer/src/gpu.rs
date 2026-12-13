use crate::{
    asset::{Model, Primitive},
    studio::{Filter, Studio},
};
use glam::Vec3;
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
use tileink::{NativeContext, NativeError, NativeSubmission, NativeTexture, scene3d::*};
type Result<T> = std::result::Result<T, NativeError>;

fn texture(
    ctx: &NativeContext,
    w: u32,
    h: u32,
    pixels: Vec<u8>,
    work: &mut Vec<NativeSubmission>,
) -> Result<NativeTexture> {
    let t = ctx.create_texture(w, h)?;
    work.push(t.upload_rgba8(pixels)?);
    Ok(t)
}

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
struct Geometry {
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
        Ok(Self { full, simplified })
    }
    fn chain(&self) -> Result<LodChain<'_>> {
        let mut chain = LodChain::new(&self.full);
        if let Some((mesh, error)) = &self.simplified {
            chain.push(mesh, *error)?;
        }
        Ok(chain)
    }
}

pub struct Gpu {
    pub ctx: NativeContext,
    renderer: Renderer3D,
    meshes: Vec<Geometry>,
    color_set: usize,
    atlas: pbr::Atlas,
    sky: NativeTexture,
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
    pub fn reset_history(&mut self) {
        self.renderer.reset_history();
    }
    pub fn new(ctx: &NativeContext, model: &Model) -> Result<Self> {
        let mut ctx = ctx.clone();
        ctx.set_gpu_timing(ctx.capabilities().gpu_timestamps)?;
        let mut work = vec![];
        let sky = texture(&ctx, 128, 64, studio_sky(), &mut work)?;
        let meshes = model
            .primitives
            .iter()
            .map(|p| Geometry::new(&ctx, p, 0))
            .collect::<Result<_>>()?;
        let (atlas, receipt) = pbr::Atlas::upload(
            &ctx,
            model
                .images
                .iter()
                .map(|im| ([im.width(), im.height()], im.as_raw().as_slice())),
        )?;
        work.push(receipt);
        Ok(Self {
            renderer: Renderer3D::new(&ctx),
            meshes,
            color_set: 0,
            atlas,
            sky,
            target: None,
            pending: VecDeque::from([work]),
            last: None,
            gpu_ms: None,
            attachment_bytes: 0,
            ctx,
        })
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
                for receipt in done {
                    if let Some(t) = receipt.wait_with_gpu_time()? {
                        time += t;
                    }
                }
                if !time.is_zero() {
                    self.gpu_ms = Some(time.as_secs_f64() * 1000.);
                }
            }
        }
        Ok(())
    }

    pub fn draw(&mut self, s: &mut Studio, size: [u32; 2]) -> Result<NativeTexture> {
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
                self.meshes[id] = mesh;
            }
            self.color_set = s.color_set;
            self.reset_history();
        }
        let [w, h] = size;
        if self.target.as_ref().is_none_or(|t| t.size() != (w, h)) {
            self.target = Some(self.ctx.create_texture(w, h)?);
        }
        let target = self.target.as_ref().expect("allocated view");
        let chains = self
            .meshes
            .iter()
            .map(Geometry::chain)
            .collect::<Result<Vec<_>>>()?;
        let world = s.world();
        let visible = s.effective_visibility();
        let mut instances = Vec::new();
        for (i, n) in s.model.nodes.iter().enumerate() {
            if !visible[i] {
                continue;
            }
            for j in n.primitives.clone() {
                instances.push(pbr::Instance {
                    motion_id: ((i as u64) << 32) | j as u64,
                    geometry: &chains[j],
                    model: world[i],
                    material: s.model.primitives[j].selected(s.variant),
                });
            }
        }
        let cfg = s.settings;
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
            s.camera.view(light),
            lighting,
        )?;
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
        s.stats = format!(
            "{fps}     CPU {cpu:.2} ms     GPU {gpu}     {} tris     {:.1} MiB     {w} × {h}",
            frame.stats.triangles,
            self.attachment_bytes as f64 / 1048576.
        );
        Ok(target.clone())
    }
}
