//! Independent high-sample estimator. Reuse the sampling implementation,
//! never a previous frame, a reservoir, a radiance cache or a denoiser.
use super::super::{
    Domain, Sampler, Sequence, Sequences, resident, restir::program::indexed_kernel,
};
use super::{GpuLights, GpuVisibility, Layout, QueryView, Result, SamplingDevice, invalid};
use crate::{NativeShaderBatch, NativeSubmission, NativeTexture, ShaderPipeline};

#[derive(Clone, Copy, Debug)]
pub struct ReferenceSettings {
    /// Per pixel. Larger renders are split into ordered GPU batches.
    pub samples: u32,
    /// Secondary interactions after the camera hit, up to 32.
    pub max_bounces: u32,
    pub seed: u32,
    pub exterior_ior: f32,
}
impl Default for ReferenceSettings {
    fn default() -> Self {
        Self {
            samples: 256,
            max_bounces: 6,
            seed: 42,
            exterior_ior: 1.,
        }
    }
}

pub struct GpuReferenceTracer {
    device: SamplingDevice,
    size: [u32; 2],
    kernel: Option<(Layout, ShaderPipeline)>,
    images: [NativeTexture; 2],
    published: Option<usize>,
}
// Reusing one low-dimensional Sobol construction at every path decision
// correlates emitter choice, BSDF and roulette. Keep it for film coverage
// and use separately addressed pseudo-random dimensions for transport.
const ROUTES: Sequences =
    Sequences::uniform(Sequence::Pcg).with(Domain::Camera, Sequence::OwenSobol);

fn kernel(size: [u32; 2], layout: Layout) -> Result<ShaderPipeline> {
    let mut inputs = vec!["emitters", "light_tree", "sky", "raw_data", "previous"];
    layout.append_inputs(&mut inputs, true);
    let header = resident::routed_prelude(
        ROUTES,
        &format!(
            "#define TI_INTEGRATE 1\n#define TI_PREFIX 4\n{}\n{}\n{}\n{}\n{}",
            super::QUERY,
            super::material::PATH_SURFACE,
            super::light_tree::ADDRESS,
            super::paths::PATH_LIBRARY,
            concat!(
                include_str!("../../../../shaders/sampling/scene/response.hlsli"),
                include_str!("../../../../shaders/sampling/scene/reference.hlsli")
            )
        ),
    );
    indexed_kernel(
        size,
        &inputs,
        &header,
        "",
        include_str!("../../../../shaders/sampling/scene/reference_dispatch.hlsli"),
        layout,
    )
}

impl GpuReferenceTracer {
    /// # Errors
    /// Allocation of the two floating point accumulation images failed.
    pub fn new(primary: &GpuVisibility) -> Result<Self> {
        let (device, size) = primary.extent();
        Ok(Self {
            device: device.clone(),
            size,
            kernel: None,
            images: [
                resident::texture(device, size)?,
                resident::texture(device, size)?,
            ],
            published: None,
        })
    }

    /// Scene-linear RGB. Alpha is the fraction of valid samples. Reject any
    /// frame with alpha below one when constructing numerical references.
    #[must_use]
    pub fn output(&self) -> Option<&NativeTexture> {
        self.published.map(|i| &self.images[i])
    }

    /// Jitter primary rays using the visibility camera and trace all paths
    /// on the GPU. Waiting on the returned submission covers all chunks.
    /// # Errors
    /// Invalid depth, sample count, camera or scene bindings, or GPU failure.
    pub fn render(
        &mut self,
        scene: &QueryView,
        primary: &GpuVisibility,
        lights: &GpuLights,
        options: ReferenceSettings,
    ) -> Result<NativeSubmission> {
        let (device, size) = primary.extent();
        let context = &self.device.context;
        if !primary.matches_scene(scene)
            || self.size != size
            || !device.context.shares_device(context)
            || !lights.base.device.context.shares_device(context)
            || options.max_bounces > 32
            || !(1.0..=100.).contains(&options.exterior_ior)
        {
            return Err(invalid("invalid reference settings or visibility"));
        }
        let sampler = Sampler::new(options.seed, ROUTES, options.samples)
            .map_err(|e| invalid(&e.to_string()))?;
        let palette = primary.palette()?;
        let mut layout = scene.descriptors();
        layout.pages = palette.pages_count();
        if self
            .kernel
            .as_ref()
            .is_none_or(|(l, _)| !l.supports(layout))
        {
            self.kernel = Some((layout, kernel(size, layout)?));
        }
        let step = &self
            .kernel
            .as_ref()
            .ok_or_else(|| invalid("missing reference shader"))?
            .1;
        let set = lights.resolve(scene)?;
        let [reverse, mask] = primary.camera_flags()?;
        let mut raw = [[0u32; 4]; 12];
        raw[0] = [
            u32::from(lights.extra.environment.is_some()),
            reverse,
            mask,
            Domain::Camera as u32,
        ];
        raw[1][0] = options.exterior_ior.to_bits();
        raw[2] = primary.ray_origin()?.map(f32::to_bits);
        raw[6] = primary.cone()?;
        raw[7..].copy_from_slice(&primary.ray_frame()?);
        let mut cfg = resident::params(size);
        cfg[0] = [size[0], size[1], set.active, 0];
        cfg[1] = [sampler.seed, sampler.bits, ROUTES.packed(), 0];
        cfg[3] = [
            Domain::ScatterChoice as u32,
            Domain::ScatterDirection as u32,
            0,
            0,
        ];
        cfg[4] = [
            Domain::LightChoice as u32,
            Domain::LightSurface as u32,
            255,
            set.leaf_base(),
        ];
        self.published = None;
        let mut first = 0;
        let mut slot = 0;
        loop {
            let mut b = NativeShaderBatch::new(context);
            let emitters = b.import_texture(&set.data)?;
            let sky = if let Some(env) = &lights.extra.environment {
                b.import_texture(&env.table)?
            } else {
                emitters
            };
            let shared = [
                emitters,
                b.import_texture(set.hierarchy()?)?,
                sky,
                b.buffer(bytemuck::bytes_of(&raw).to_vec())?,
            ];
            let mut geometry = scene.bind(&mut b)?;
            palette.append(&mut b, &mut geometry)?;
            // Bound command memory while preserving the sample sum between
            // dispatches. The first pass does not depend on uninitialized data.
            let mut prev = if first == 0 {
                sky
            } else {
                b.import_texture(&self.images[1 - slot])?
            };
            let mut images = [prev; 2];
            images[slot] = b.overwrite_texture(&self.images[slot])?;
            if first == 0 {
                images[1 - slot] = b.overwrite_texture(&self.images[1 - slot])?;
            }
            for _ in 0..16 {
                let count = (options.samples - first).min(4);
                cfg[1][3] = first;
                cfg[5] = [count, options.max_bounces, options.samples, 0];
                let mut args = vec![b.buffer(bytemuck::bytes_of(&cfg).to_vec())?];
                args.extend(shared);
                args.push(prev);
                args.extend_from_slice(&geometry);
                args.push(images[slot]);
                b.record(step, &args)?;
                prev = images[slot];
                slot = 1 - slot;
                first += count;
                if first == options.samples {
                    break;
                }
            }
            let last = b.submit()?;
            if first == options.samples {
                self.published = Some(1 - slot);
                return Ok(last);
            }
        }
    }
}
