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
    pub(super) sampling: super::PathSampling,
    device: SamplingDevice,
    size: [u32; 2],
    kernel: Option<(Layout, Features, ShaderPipeline)>,
    pub(super) split: bool,
    pub(super) caustics: bool,
    guides: Option<[NativeTexture; 2]>,
    images: [NativeTexture; 2],
    published: Option<usize>,
}
// Reusing one low-dimensional Sobol construction at every path decision
// correlates emitter choice, BSDF and roulette. Keep it for film coverage
// and use separately addressed pseudo-random dimensions for transport.
const ROUTES: Sequences =
    Sequences::uniform(Sequence::Pcg).with(Domain::Camera, Sequence::OwenSobol);

// Keep the medium stack and the replay walk out of programs that cannot
// use them. Palette edits and strategy changes participate in this key.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Signals {
    Color,
    Split,
    Training,
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct Features {
    signals: Signals,
    volume: bool,
    replay: bool,
}
fn kernel(size: [u32; 2], layout: Layout, features: Features) -> Result<ShaderPipeline> {
    let Features {
        signals,
        volume,
        replay,
    } = features;
    let split = signals != Signals::Color;
    let cache = signals == Signals::Training;
    let mut inputs = vec![
        "emitters",
        "light_tree",
        "sky",
        "raw_data",
        "previous",
        "primary_hits",
        "reservoir_samples",
    ];
    if split {
        inputs.extend(["prior_signals", "feedback_out"]);
    }
    if cache {
        inputs.extend(["cached_hits", "irradiance"]);
    }
    layout.append_inputs(&mut inputs, true);
    let header = resident::routed_prelude(
        ROUTES,
        &format!(
            "#define TI_PREFIX 4\n#define TI_INTEGRATE 1\n#define TI_NO_MAPS {}\n#define TI_SURFACE_ONLY {}\n#define TI_REPLAY {}\n#define TI_CACHE {}\n#define TI_SIGNALS {}\n{}\n{}\n{}\n{}\n{}",
            u32::from(layout.pages == 0),
            u32::from(!volume),
            u32::from(replay),
            u32::from(cache),
            u32::from(split),
            super::QUERY,
            super::material::PATH_SURFACE,
            super::light_tree::ADDRESS,
            super::paths::PATH_LIBRARY,
            concat!(
                include_str!("../../../../shaders/sampling/scene/allocation.hlsli"),
                include_str!("../../../../shaders/sampling/scene/response.hlsli"),
                include_str!("../../../../shaders/sampling/scene/medium_transport.hlsli"),
                include_str!("../../../../shaders/sampling/scene/photometry.hlsli"),
                include_str!("../../../../shaders/sampling/scene/connections.hlsli"),
                include_str!("../../../../shaders/sampling/scene/replay_connection.hlsli"),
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
            sampling: super::PathSampling::Independent,
            device: device.clone(),
            size,
            kernel: None,
            split: false,
            caustics: false,
            guides: None,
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
    pub(super) fn guides(&self) -> Option<&NativeTexture> {
        Some(&self.guides.as_ref()?[self.published?])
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
        self.integrate(
            scene,
            primary,
            lights,
            super::transport::Inputs {
                settings: super::TransportSettings {
                    mode: super::TransportMode::Reference,
                    rays: options,
                    ..Default::default()
                },
                history: None,
                bank: None,
                raster: None,
            },
        )
    }
    pub(super) fn integrate(
        &mut self,
        scene: &QueryView,
        primary: &GpuVisibility,
        lights: &GpuLights,
        input: super::transport::Inputs<'_>,
    ) -> Result<NativeSubmission> {
        let options = input.settings.rays;
        let sampling = if input.settings.mode == super::TransportMode::Reference {
            super::PathSampling::Independent
        } else {
            self.sampling
        };
        let limit = if sampling == super::PathSampling::Adaptive {
            options.samples.saturating_add(options.samples / 2)
        } else {
            options.samples
        };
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
        let cache = input.history.is_some();
        let planes = if cache { 7 } else { 6 };
        if self.split
            && self
                .guides
                .as_ref()
                .is_none_or(|g| g[0].size().1 != size[1] * planes)
        {
            let extent = [
                size[0],
                size[1]
                    .checked_mul(planes)
                    .ok_or_else(|| invalid("guide extent"))?,
            ];
            self.guides = Some([
                resident::texture(device, extent)?,
                resident::texture(device, extent)?,
            ]);
        } else if !self.split {
            self.guides = None;
        }
        let features = Features {
            signals: if cache {
                Signals::Training
            } else if self.split {
                Signals::Split
            } else {
                Signals::Color
            },
            volume: palette.has_solids,
            replay: input.bank.is_some(),
        };
        if self
            .kernel
            .as_ref()
            .is_none_or(|(l, f, _)| *f != features || !l.supports(layout))
        {
            self.kernel = Some((layout, features, kernel(size, layout, features)?));
        }
        let step = &self
            .kernel
            .as_ref()
            .ok_or_else(|| invalid("missing reference shader"))?
            .2;
        let set = lights.resolve(scene)?;
        let [reverse, mask] = primary.camera_flags()?;
        let mut raw = vec![[0u32; 4]; 12];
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
        raw[1][1] = raw.len() as u32;
        raw.extend_from_slice(super::energy::table());
        raw[1][2] = raw.len() as u32;
        raw[1][3] = set.mesh_ranges.len() as u32;
        raw.extend_from_slice(&set.mesh_ranges);
        raw[3][0] = Domain::User as u32;
        raw[3][1] = raw.len() as u32;
        for (i, lamp) in lights
            .source
            .iter()
            .filter(|x| x.emission != [0.; 3])
            .enumerate()
        {
            if matches!(lamp.kind, super::LightKind::Rectangle { .. }) {
                raw.push([i as u32, 0, 0, 0]);
            }
        }
        raw[3][2] = raw.len() as u32 - raw[3][1];
        lights.append_profiles(&mut raw);
        let mut cfg = resident::params(size);
        raw[4][0] = u32::from(input.settings.mode == super::TransportMode::Hybrid);
        if let Some((_, lo, hi)) = input.bank {
            raw[4][1] = if input.settings.reuse == super::TransportReuse::Direct {
                1
            } else {
                2
            };
            raw[4][2] = lo;
            raw[4][3] = hi;
        }
        let frame = if input.settings.mode == super::TransportMode::Reference {
            0
        } else {
            input.settings.frame
        };
        cfg[0] = [size[0], size[1], set.active, frame];
        cfg[1] = [sampler.seed, sampler.bits, ROUTES.packed(), 0];
        raw[5][2] = input.history.map_or(0, |h| h.frame);
        raw[5][3] = u32::from(self.caustics);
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
                b.buffer(bytemuck::cast_slice(&raw).to_vec())?,
            ];
            let mut geometry = scene.bind(&mut b)?;
            palette.append(&mut b, &mut geometry)?;
            let hits = b.import_texture(input.raster.unwrap_or_else(|| primary.hits()))?;
            let bank = if let Some((texture, ..)) = input.bank {
                b.import_texture(texture)?
            } else {
                sky
            };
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
            let prediction = if let Some(h) = input.history {
                if h.frame != 0 {
                    Some([b.import_texture(&h.hits)?, b.import_texture(&h.prediction)?])
                } else {
                    Some([hits, sky])
                }
            } else {
                None
            };
            let mut aux = [sky; 2];
            if let Some(guides) = &self.guides {
                for j in 0..2 {
                    aux[j] = if first == 0 || j == slot {
                        b.overwrite_texture(&guides[j])?
                    } else {
                        b.import_texture(&guides[j])?
                    };
                }
            }
            for _ in 0..16 {
                let count = (limit - first).min(4);
                cfg[1][3] = first;
                cfg[5] = [count, options.max_bounces, options.samples, sampling as u32];
                let mut args = vec![b.buffer(bytemuck::bytes_of(&cfg).to_vec())?];
                args.extend(shared);
                args.push(prev);
                args.extend([hits, bank]);
                if self.split {
                    args.extend([if first == 0 { sky } else { aux[1 - slot] }, aux[slot]]);
                }
                if let Some(inputs) = prediction {
                    args.extend(inputs);
                }
                args.extend_from_slice(&geometry);
                args.push(images[slot]);
                b.record(step, &args)?;
                prev = images[slot];
                slot = 1 - slot;
                first += count;
                if first == limit {
                    break;
                }
            }
            let last = b.submit()?;
            if first == limit {
                self.published = Some(1 - slot);
                return Ok(last);
            }
        }
    }
}
