//! One resident continuation per pixel. The host records the bound on
//! depth, never the number, addresses or materials of surviving paths.
use super::super::{Domain, Sequence, Sequences, gpu, program::lighting_kernel, resident};
use super::{
    GpuLights, GpuVisibility, Layout, LightDraw, QueryView, Result, SamplingDevice, invalid,
};
use crate::{
    NativeError, NativeShaderBatch, NativeShaderResource as Res, NativeSubmission, NativeTexture,
    ShaderBindingKind as B, ShaderPipeline, ShaderResourceKind as R, ShaderSources,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Roulette {
    /// First outgoing edge to thin. Zero is the primary vertex.
    pub start: u32,
    /// Probability of retaining a candidate. Included in the prefix PDF.
    pub survival: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathBudget {
    /// Maximum number of secondary hits, inclusive range 0..=7.
    pub max_bounces: u32,
    pub roulette: Option<Roulette>,
    /// Absolute IOR surrounding the scene, normally 1 for air.
    pub exterior_ior: f32,
}
impl Default for PathBudget {
    fn default() -> Self {
        Self {
            max_bounces: 2,
            roulette: None,
            exterior_ior: 1.,
        }
    }
}

/// Status stored in tile 0.w. Budget still returns a local proposal pair.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathStop {
    PrimaryMiss = 0,
    Budget = 1,
    Null = 2,
    Roulette = 3,
    Escape = 4,
    MissingMaterial = 5,
    InvalidBoundary = 6,
}
pub struct GpuPathSampler {
    device: SamplingDevice,
    size: [u32; 2],
    reset: ShaderPipeline,
    step: Option<(Layout, u32, ShaderPipeline)>,
    output: NativeTexture,
    ready: bool,
}

pub(super) const PATH_LIBRARY: &str = concat!(
    include_str!("../../../../shaders/sampling/scene/env_draw.hlsli"),
    include_str!("../../../../shaders/sampling/scene/emitter_map.hlsli"),
    "\n#if TI_NEE_FEEDBACK\n#define AT_SIZE settings.region.xy\n#define AT_LIGHTS settings.region.z\n",
    include_str!("../../../../shaders/sampling/scene/nee_layout.hlsli"),
    include_str!("../../../../shaders/sampling/scene/nee_at.hlsli"),
    "\n#endif\n",
    include_str!("../../../../shaders/sampling/scene/light_segment.hlsli"),
    include_str!("../../../../shaders/sampling/scene/nee_global.hlsli"),
    include_str!("../../../../shaders/sampling/scene/nee_select.hlsli"),
    include_str!("../../../../shaders/sampling/scene/media.hlsli"),
    include_str!("../../../../shaders/sampling/scene/bsdf.hlsli"),
    include_str!("../../../../shaders/sampling/scene/light_scatter.hlsli"),
    include_str!("../../../../shaders/sampling/scene/domain_index.hlsli"),
    include_str!("../../../../shaders/sampling/scene/path_sample.hlsli"),
    include_str!("../../../../shaders/sampling/scene/light_pdf.hlsli"),
    include_str!("../../../../shaders/sampling/scene/path_mis.hlsli")
);
fn build(size: [u32; 2], layout: Layout, routes: Sequences) -> Result<ShaderPipeline> {
    let mut inputs = vec![
        "receivers",
        "emitters",
        "light_distribution",
        "sky",
        "raw_data",
        "worklist",
        "next_queue",
        "launch",
        "path_state",
    ];
    if routes.uses(Sequence::Stbn) {
        inputs.push("ti_mask");
    }
    layout.append_inputs(&mut inputs, true);
    let source = resident::routed_prelude(
        routes,
        &format!(
            "#define TI_PATH_WAVE 1\n#define TI_PREFIX 4\n{}\n{}\n{}\n{PATH_LIBRARY}\n{}",
            super::QUERY,
            super::material::PATH_SURFACE,
            super::light_distribution::ADDRESS,
            concat!(
                include_str!("../../../../shaders/sampling/scene/pixel_queue.hlsli"),
                include_str!("../../../../shaders/sampling/scene/path_queue.hlsli")
            )
        ),
    );
    lighting_kernel(
        size,
        &inputs,
        &source,
        "",
        include_str!("../../../../shaders/sampling/scene/path_step.hlsli"),
        layout,
    )
}
pub(super) fn scratch(batch: &mut NativeShaderBatch, len: usize) -> Result<Res> {
    Ok(Res(batch
        .batch
        .scratch(len)
        .map_err(NativeError::Recording)?))
}
pub(super) fn reset_queue() -> Result<ShaderPipeline> {
    gpu::program(
        ShaderSources {
            hlsl: Some(include_str!("../../../../shaders/sampling/scene/path_reset.hlsl").into()),
            metal: None,
        },
        "reset_paths",
        [1, 1],
        &[R::Buffer, R::Buffer],
        vec![
            (0, "next_queue", B::ReadWriteBuffer),
            (1, "launch", B::ReadWriteBuffer),
        ],
    )
    .map_err(|e| invalid(&e.to_string()))
}
impl GpuPathSampler {
    /// # Errors
    /// The result atlas or path state exceeds a native addressing limit.
    pub fn new(primary: &GpuVisibility) -> Result<Self> {
        let (device, [w, h]) = primary.extent();
        let max = device.context.capabilities().max_texture_dimension;
        if w > max / 3 || h > max / 4 || u64::from(w) * u64::from(h) > u64::from(u32::MAX) / 192 {
            return Err(invalid("path grid exceeds device limits"));
        }
        let reset = reset_queue()?;
        Ok(Self {
            device: device.clone(),
            size: [w, h],
            step: None,
            reset,
            output: resident::texture(device, [w * 3, h * 4])?,
            ready: false,
        })
    }
    /// Last reached vertex and its local MIS pair in a 3 by 4 tile atlas.
    /// See docs/native/sampling.md for probability measures and offsets.
    #[must_use]
    pub fn output(&self) -> Option<&NativeTexture> {
        self.ready.then_some(&self.output)
    }

    /// Record the full chain. One BVH leaf is shared by both techniques
    /// at each hit. The visibility mask applies to endpoint tests only.
    /// # Errors
    /// Invalid policy, mismatched or stale resources, or submission failure.
    pub fn run(
        &mut self,
        scene: &QueryView,
        primary: &GpuVisibility,
        lights: &GpuLights,
        draw: LightDraw,
        budget: PathBudget,
    ) -> Result<NativeSubmission> {
        self.run_with_vertices(scene, primary, lights, draw, budget, |_, _, _| Ok(()))
    }

    /// Record a GPU consumer immediately after each wave, before its vertex
    /// atlas is reused. The callback runs while recording commands. A consumer
    /// must check the vertex depth, since terminated pixels retain their record.
    /// # Errors
    /// Same as [`Self::run`]. A consumer error discards the entire batch.
    pub fn run_with_vertices(
        &mut self,
        scene: &QueryView,
        primary: &GpuVisibility,
        lights: &GpuLights,
        draw: LightDraw,
        budget: PathBudget,
        mut record: impl FnMut(u32, &mut NativeShaderBatch, Res) -> Result<()>,
    ) -> Result<NativeSubmission> {
        let (device, size) = primary.extent();
        let context = &self.device.context;
        if !primary.matches_scene(scene)
            || size != self.size
            || !device.context.shares_device(context)
            || !lights.base.device.context.shares_device(context)
        {
            return Err(invalid(
                "path sampler requires current primary hits on one device",
            ));
        }
        let s = draw.sampler;
        if budget.max_bounces > 7
            || !(1.0..=100.).contains(&budget.exterior_ior)
            || draw.index >= s.capacity()
            || budget.roulette.is_some_and(|r| {
                r.start >= budget.max_bounces || !(0.0 < r.survival && r.survival <= 1.0)
            })
        {
            return Err(invalid("invalid path budget or sample index"));
        }
        let palette = primary.palette()?;
        let mut layout = scene.descriptors();
        layout.pages = palette.pages_count();
        let mut routes = Sequences::uniform(s.sequence(Domain::LightChoice));
        for domain in [
            Domain::LightSurface,
            Domain::ScatterChoice,
            Domain::ScatterDirection,
            Domain::Termination,
        ] {
            routes = routes.with(domain, s.sequence(domain));
        }
        let mask = routes.algorithm_mask();
        if self
            .step
            .as_ref()
            .is_none_or(|(l, m, _)| !l.supports(layout) || *m != mask)
        {
            self.step = Some((layout, mask, build(size, layout, routes)?));
        }
        let step = &self
            .step
            .as_ref()
            .ok_or_else(|| invalid("missing path kernel"))?
            .2;
        let set = lights.resolve(scene)?;
        let mut b = NativeShaderBatch::new(context);
        let mut params = [[0u32; 4]; 12];
        params[7..].copy_from_slice(&primary.ray_frame()?);
        params[0][0] = budget.exterior_ior.to_bits();
        params[2] = primary.ray_origin()?.map(f32::to_bits);
        params[6] = primary.cone()?;
        let raw = b.buffer(bytemuck::bytes_of(&params).to_vec())?;
        let mut cfg = lights.lighting_params(size);
        cfg[0] = [size[0], size[1], set.active, s.frame];
        cfg[1] = [s.seed, s.bits, routes.packed(), draw.index];
        cfg[3] = [
            Domain::ScatterChoice as u32,
            Domain::ScatterDirection as u32,
            Domain::Termination as u32,
            0,
        ];
        cfg[4] = [
            Domain::LightChoice as u32,
            Domain::LightSurface as u32,
            u32::from(draw.mask),
            set.table_capacity(),
        ];
        let rr = budget.roulette.unwrap_or(Roulette {
            start: 8,
            survival: 1.,
        });
        cfg[5] = [0, budget.max_bounces, rr.start, rr.survival.to_bits()];
        let n = size[0] as usize * size[1] as usize;
        let state = scratch(&mut b, 192 * n)?;
        let queue_bytes = 16 + n * 4;
        let queues = [scratch(&mut b, queue_bytes)?, scratch(&mut b, queue_bytes)?];
        let launch = [scratch(&mut b, 24)?, scratch(&mut b, 24)?];
        let data = b.import_texture(&set.data)?;
        let sky = if let Some(env) = &lights.extra.environment {
            b.import_texture(env.distribution(false)?)?
        } else {
            data
        };
        let shared = [
            b.import_texture(primary.hits())?,
            data,
            b.import_texture(set.light_table()?)?,
            sky,
            raw,
        ];
        let mut geometry = Vec::new();
        if routes.uses(Sequence::Stbn) {
            geometry.push(b.import_texture(self.device.blue_noise()?)?);
        }
        geometry.extend(scene.bind(&mut b)?);
        palette.append(&mut b, &mut geometry)?;
        let dst = b.overwrite_texture(&self.output)?;
        for depth in 0..=budget.max_bounces {
            let next = (depth % 2) as usize;
            let old = 1 - next;
            cfg[5][0] = depth;
            b.record(&self.reset, &[queues[next], launch[next]])?;
            let mut args = vec![b.buffer(bytemuck::bytes_of(&cfg).to_vec())?];
            args.extend(shared);
            args.extend([
                if depth == 0 { raw } else { queues[old] },
                queues[next],
                launch[next],
                state,
            ]);
            args.extend_from_slice(&geometry);
            args.push(dst);
            b.record(step, &args)?;
            if depth > 0 {
                b.batch
                    .indirect(launch[old].0, 0)
                    .map_err(NativeError::Recording)?;
            }
            record(depth, &mut b, dst)?;
        }
        let job = b.submit()?;
        self.ready = true;
        Ok(job)
    }
}
