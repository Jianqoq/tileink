//! The host add-on supplies trusted compute programs. The worker receives
//! opaque numeric asset IDs, never a scene-provided shader or library path.
use super::pbr;
use super::{
    Asset, Deserialize, HashMap, NativeContext, NativeTexture, Path, Result, SamplingDevice, fs,
};
use std::{collections::HashSet, rc::Rc};
use tileink::{
    ShaderBinding, ShaderBindingKind as Kind, ShaderDispatch, ShaderExtent, ShaderKernel,
    ShaderPass, ShaderPipeline, ShaderResource as Resource, ShaderResourceKind as ResourceKind,
    ShaderSources, ShaderTextureFormat as Format,
    scene3d::deform::{GpuOutput, evaluate_gpu},
};

#[derive(Deserialize)]
pub(super) struct Job {
    program: u64,
    step: Option<i64>,
    pub(super) streams: Vec<u64>,
    pub(super) lod_scale: Option<f32>,
    parameters: Vec<f32>,
    pub(super) bounds: [[f32; 3]; 2],
}

#[derive(Deserialize)]
struct Pass {
    hlsl: String,
    entry: String,
    threads: [u32; 3],
    groups: [u32; 3],
    reads: Vec<(String, usize)>,
    write: (String, usize),
}

#[derive(Deserialize)]
struct Description {
    #[serde(default)]
    feedback: Vec<[usize; 2]>,
    #[serde(default)]
    maps: HashMap<usize, Channels>,
    outputs: Vec<usize>,
    words: u32,
    arrays: Vec<(u32, u32, Option<u64>)>,
    passes: Vec<Pass>,
}

// Linear data and sRGB can share an allocation, never a color transform.
type Channels = [Option<usize>; 4]; // base, surface, transmission, normal
type Page = (Rc<pbr::Atlas>, Channels);

pub(super) struct Program {
    words: u32,
    counts: Vec<usize>,
    pipeline: ShaderPipeline,
    tables: Vec<NativeTexture>,
    swaps: Vec<[usize; 2]>,
    pages: HashMap<usize, Page>,
    last: Option<i64>,
    streams: Vec<u64>,
}

const F: Format = Format::Rgba32Float;
impl Program {
    fn load(ctx: &NativeContext, dir: &Path, id: u64) -> Result<Self> {
        let d: Description = serde_json::from_slice(&fs::read(dir.join(format!("{id}.pose")))?)?;
        if d.outputs.is_empty()
            || d.passes.is_empty()
            || d.words == 0
            || d.words > 16384
            || !d.words.is_multiple_of(4)
        {
            return Err("invalid GPU pose program layout".into());
        }
        // Handle 0 is the per-frame uniform. Render outputs occupy 1..=N.
        // Scratch handles are pipeline-local and never require a host copy.
        let mut resources = vec![Resource::External {
            index: 0,
            kind: ResourceKind::Buffer,
        }];
        let external = |index| Resource::External {
            index,
            kind: ResourceKind::Texture(F),
        };
        resources.extend((1..=d.outputs.len()).map(external));
        let mut tables = Vec::new();
        let mut pages = HashMap::new();
        let mut slots = HashMap::new();
        let mut writers: HashSet<_> = d.passes.iter().map(|pass| pass.write.1).collect();
        let mut swaps = Vec::new();
        let mut writable = vec![true; resources.len()];
        for (w, h, token) in d.arrays {
            let handle = resources.len();
            if !(1..=16384).contains(&w) || !(1..=16384).contains(&h) {
                return Err("invalid GPU pose texture size".into());
            }
            writable.push(token.is_none());
            resources.push(if let Some(&channels) = d.maps.get(&handle) {
                let top = channels
                    .iter()
                    .flatten()
                    .max()
                    .ok_or("empty material layers")?;
                if token.is_some() || !writers.remove(&handle) || *top >= h as usize {
                    return Err("invalid GPU material target".into());
                }
                let texture = ctx.create_texture(w, h)?;
                let atlas = pbr::Atlas::from_gpu_layers(&texture, *top as u32 + 1)?;
                pages.insert(handle, (Rc::new(atlas), channels));
                tables.push(texture);
                Resource::External {
                    index: d.outputs.len() + tables.len(),
                    kind: ResourceKind::Texture(Format::Rgba8Unorm),
                }
            } else if let Some(key) = token {
                slots.insert(handle, (tables.len(), [w, h]));
                let raw = fs::read(dir.join(format!("{key}.table")))?;
                let data = bytemuck::try_cast_slice::<u8, [f32; 4]>(&raw)
                    .map_err(|_| "invalid GPU pose table")?;
                tables.push(SamplingDevice::new(ctx).upload([w, h], data)?);
                external(d.outputs.len() + tables.len())
            } else {
                Resource::Texture {
                    extent: ShaderExtent::Fixed([w, h]),
                    format: F,
                }
            });
        }
        if pages.len() != d.maps.len() {
            return Err("unknown GPU material target".into());
        }
        for [front, back] in d.feedback {
            let (a, size) = slots.remove(&front).ok_or("invalid feedback input")?;
            let (b, other) = slots.remove(&back).ok_or("invalid feedback output")?;
            if size != other || !writers.remove(&back) {
                return Err("GPU feedback requires a matching written image".into());
            }
            writable[back] = true;
            swaps.push([a, b]);
        }
        let mut passes = Vec::with_capacity(d.passes.len());
        for step in d.passes {
            let target = step.write.1;
            if target == 0 || writable.get(target) != Some(&true) {
                return Err("GPU pose output must be a stream or scratch image".into());
            }
            let mut slots = Vec::new();
            let mut bindings = Vec::new();
            let mut bind = |(name, handle), kind| {
                let slot = bindings.len() as u32;
                bindings.push(ShaderBinding { slot, name, kind });
                slots.push((slot, handle));
            };
            for read in step.reads {
                let kind = if read.1 == 0 {
                    Kind::Uniform(d.words * 4)
                } else {
                    Kind::Texture
                };
                bind(read, kind);
            }
            bind(
                step.write,
                Kind::WriteTexture(if pages.contains_key(&target) {
                    Format::Rgba8Unorm
                } else {
                    F
                }),
            );
            let kernel = ShaderKernel::new(
                ShaderSources {
                    hlsl: Some(step.hlsl),
                    metal: None,
                },
                &step.entry,
                step.threads,
                bindings,
            )?;
            passes.push(ShaderPass {
                kernel,
                bindings: slots,
                dispatch: ShaderDispatch::Groups(step.groups),
            });
        }
        let pipeline = ShaderPipeline::new(resources, passes)?;
        Ok(Self {
            words: d.words,
            counts: d.outputs,
            pipeline,
            tables,
            swaps,
            pages,
            last: None,
            streams: Vec::new(),
        })
    }
}

#[derive(Default)]
pub(super) struct Programs {
    active: HashMap<u64, Program>,
    pub(super) submission: Option<tileink::NativeSubmission>,
}

impl Programs {
    pub(super) fn bind(
        &self,
        [program, handle]: [u64; 2],
        m: &mut pbr::Material,
    ) -> Result<Rc<pbr::Atlas>> {
        let (atlas, channels) = self
            .active
            .get(&program)
            .and_then(|p| p.pages.get(&(handle as usize)))
            .ok_or("missing GPU material")?;
        for (image, slot) in channels.iter().zip([
            pbr::Slot::Base,
            pbr::Slot::Surface,
            pbr::Slot::Transmission,
            pbr::Slot::Normal,
        ]) {
            if let Some(&image) = image.as_ref() {
                m.maps[slot as usize] = Some(pbr::Map {
                    image,
                    uv: 0,
                    address: [tileink::scene3d::AddressMode::Clamp; 2],
                    nearest: false,
                    minification: pbr::Minification::Linear,
                    offset: [0.; 2],
                    scale: [1.; 2],
                    rotation: 0.,
                });
            }
        }
        Ok(Rc::clone(atlas))
    }

    // Loading a program (including after a timeline seek) creates new
    // material textures even when the numeric program ID is unchanged.
    pub(super) fn dispatch(
        &mut self,
        ctx: &NativeContext,
        dir: &Path,
        meshes: &HashMap<u64, Asset>,
        jobs: &[Job],
    ) -> Result<bool> {
        let mut active = HashSet::new();
        if jobs.iter().any(|j| !active.insert(j.program)) {
            return Err("duplicate GPU pose program".into());
        }
        self.submission = None;
        self.active.retain(|key, _| active.contains(key));
        if jobs.is_empty() {
            return Ok(false);
        }
        let mut rebound = false;
        let mut targets = Vec::new();
        let mut pending = Vec::new();
        for job in jobs {
            let p = match self.active.entry(job.program) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    rebound = true;
                    e.insert(Program::load(ctx, dir, job.program)?)
                }
            };
            if job.streams.len() != p.counts.len()
                || job.parameters.len() != p.words as usize
                || job.parameters.iter().any(|v| !v.is_finite())
            {
                return Err("GPU pose layout changed without rebinding".into());
            }
            if !p.swaps.is_empty() {
                let step = job
                    .step
                    .ok_or("stateful GPU program needs a timeline step")?;
                if p.last == Some(step) && p.streams == job.streams {
                    continue;
                }
                if p.last.is_some_and(|prev| prev.checked_add(1) != Some(step)) {
                    *p = Program::load(ctx, dir, job.program)?;
                    rebound = true;
                }
            }
            pending.push(job);
            for (key, count) in job.streams.iter().zip(&p.counts) {
                let stream = meshes
                    .get(key)
                    .and_then(|m| m.stream.as_ref())
                    .ok_or("missing GPU pose stream")?;
                if stream.vertex_count() != *count {
                    return Err("GPU pose stream size mismatch".into());
                }
                targets.push(GpuOutput {
                    stream,
                    bounds: job.bounds,
                });
            }
        }
        // One ordered submission for every producer. Visibility and BLAS
        // maintenance on this queue consume it without a readback or wait.
        if pending.is_empty() {
            return Ok(rebound);
        }
        self.submission = Some(evaluate_gpu(&targets, |batch, outputs| {
            let mut next = 0;
            let mut args = Vec::new();
            for job in &pending {
                let p = &self.active[&job.program];
                let end = next + p.counts.len();
                args.clear();
                args.push(batch.buffer(bytemuck::cast_slice(&job.parameters).to_vec())?);
                args.extend_from_slice(&outputs[next..end]);
                for t in &p.tables {
                    args.push(batch.import_texture(t)?);
                }
                batch.record(&p.pipeline, &args)?;
                next = end;
            }
            Ok(())
        })?);
        for job in pending {
            let p = self
                .active
                .get_mut(&job.program)
                .ok_or("missing submitted GPU program")?;
            for &[a, b] in &p.swaps {
                p.tables.swap(a, b);
            }
            p.last = job.step;
            p.streams.clone_from(&job.streams);
        }
        Ok(rebound)
    }
}
