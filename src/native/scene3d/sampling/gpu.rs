//! A native evaluation target for the lab. Normal rendering never instantiates
//! this object or reads samples back. A timed run only records the dispatch.
use super::super::invalid;
use super::GpuBudget;
use super::{Address, Sampler, SamplingDevice, Sequence, Sequences, resources::source};
use crate::native::runtime::compute::ComputeBatch;
use crate::{
    NativeError, NativeShaderBatch, NativeSubmission, NativeTexture, ShaderBinding,
    ShaderBindingKind as B, ShaderDispatch, ShaderKernel, ShaderPass, ShaderPipeline,
    ShaderResource, ShaderResourceKind as R, ShaderSources, ShaderTextureFormat as F,
};

#[derive(Clone, Copy, Debug)]
pub enum Probe {
    Pair(u32),
    Triple(u32),
    Integrate { count: u32, offset: u32 },
}

pub struct SampleGrid {
    device: SamplingDevice,
    output: NativeTexture,
    kernel: ShaderPipeline,
    adaptive: Option<ShaderPipeline>,
    sequence: Sequences,
    size: [u32; 2],
}

impl SampleGrid {
    /// Allocate a single reusable result texture. Independent grids can share
    /// the same `SamplingDevice` with different dimensions and frame counters.
    /// # Errors
    /// Invalid size, unsupported format, or invalid kernel interface.
    pub fn new(
        device: &SamplingDevice,
        size: [u32; 2],
        sequence: Sequence,
    ) -> Result<Self, NativeError> {
        Self::routed(device, size, Sequences::uniform(sequence))
    }
    /// A single kernel can route multiple domains with a packed uniform.
    /// # Errors
    /// Invalid size, unsupported format, or invalid kernel interface.
    pub fn routed(
        device: &SamplingDevice,
        size: [u32; 2],
        sequence: Sequences,
    ) -> Result<Self, NativeError> {
        if size.contains(&0) {
            return Err(invalid("empty sampling grid"));
        }
        let output = device
            .context
            .create_texture_format(size, 1, false, F::Rgba32Float)?;
        let kernel = pipeline(sequence, size, false).map_err(|e| invalid(&e.to_string()))?;
        Ok(Self {
            device: device.clone(),
            output,
            kernel,
            sequence,
            size,
            adaptive: None,
        })
    }

    /// # Errors
    /// Rejects address overflow, incompatible sequence and out-of-block draws.
    pub fn run(
        &self,
        s: Sampler,
        a: Address,
        probe: Probe,
    ) -> Result<NativeSubmission, NativeError> {
        self.dispatch(s, a, probe, &self.kernel, None)
    }
    #[must_use]
    pub const fn texture(&self) -> &NativeTexture {
        &self.output
    }

    /// Integrate with independent draws using GPU counts from a completed
    /// or queue-ordered pilot. No count buffer is involved in fixed mode.
    /// # Errors
    /// Incompatible sizes, unsupported shader, or counts outside the block.
    pub fn run_allocated(
        &mut self,
        s: Sampler,
        a: Address,
        offset: u32,
        budget: &GpuBudget,
    ) -> Result<NativeSubmission, NativeError> {
        if budget.size != self.size || budget.assigned.is_none_or(|b| b.max > s.capacity()) {
            return Err(invalid("incompatible allocation"));
        }
        if self.adaptive.is_none() {
            self.adaptive = Some(
                pipeline(self.sequence, self.size, true).map_err(|e| invalid(&e.to_string()))?,
            );
        }
        let kernel = self
            .adaptive
            .as_ref()
            .ok_or_else(|| invalid("missing adaptive pipeline"))?;
        self.dispatch(
            s,
            a,
            Probe::Integrate {
                count: s.capacity(),
                offset,
            },
            kernel,
            Some(budget.texture()),
        )
    }
    fn dispatch(
        &self,
        s: Sampler,
        a: Address,
        probe: Probe,
        kernel: &ShaderPipeline,
        counts: Option<&NativeTexture>,
    ) -> Result<NativeSubmission, NativeError> {
        if !self.sequence.uses(s.sequence(a.domain))
            || (0..2).any(|i| a.pixel[i].checked_add(self.size[i] - 1).is_none())
        {
            return Err(invalid("sampling grid address mismatch"));
        }
        let (mode, n, offset) = match probe {
            Probe::Pair(i) if i < s.capacity => (0, i, 0),
            Probe::Triple(i) if i < s.capacity => (1, i, 0),
            Probe::Integrate { count, offset } if (1..=s.capacity).contains(&count) => {
                (2, count, offset)
            }
            _ => return Err(invalid("sampling grid index outside block")),
        };
        let [w, h] = self.size;
        let data = [
            [w, h, a.pixel[0], a.pixel[1]],
            [s.seed, s.frame, s.bits, mode],
            [a.domain as u32, a.bounce, a.dimension, n],
            [offset, s.sequences.packed(), 0, 0],
        ];
        let mut batch = NativeShaderBatch::new(&self.device.context);
        let params = batch.buffer(bytemuck::bytes_of(&data).to_vec())?;
        let output = batch.overwrite_texture(&self.output)?;
        let mut args = vec![params, output];
        if self.sequence.uses(Sequence::Stbn) {
            args.push(batch.import_texture(self.device.blue_noise()?)?);
        }
        if let Some(counts) = counts {
            args.push(batch.import_texture(counts)?);
        }
        batch.record(kernel, &args)?;
        batch.submit()
    }

    /// # Errors
    /// Fails before a successful run or if device readback fails.
    pub fn read(&self) -> Result<Vec<[f32; 4]>, NativeError> {
        read(&self.device, &self.output)
    }
}

pub(super) fn read(
    device: &SamplingDevice,
    texture: &NativeTexture,
) -> Result<Vec<[f32; 4]>, NativeError> {
    let bytes = read_bytes(device, texture)?;
    Ok(bytes
        .as_chunks::<16>()
        .0
        .iter()
        .map(|b| bytemuck::pod_read_unaligned(b))
        .collect())
}

pub(super) fn read_bytes(
    device: &SamplingDevice,
    texture: &NativeTexture,
) -> Result<Vec<u8>, NativeError> {
    let mut batch = ComputeBatch::new();
    let image = batch
        .import_texture(texture)
        .map_err(NativeError::Recording)?;
    batch.readback(image).map_err(NativeError::Recording)?;
    device
        .context
        .submit_compute(&batch)?
        .readback()?
        .pop()
        .ok_or_else(|| invalid("missing sample grid"))
}

const PARAMS: &str = "struct TiParams {uint4 region;uint4 stream;uint4 address;uint4 extra;};\n";

fn pipeline(
    seq: Sequences,
    size: [u32; 2],
    allocated: bool,
) -> Result<ShaderPipeline, crate::ShaderError> {
    let prelude = format!(
        "#define TI_ALLOCATED {}\n{}{PARAMS}{}",
        u8::from(allocated),
        seq.shader_library(),
        source!("diagnostics.hlsli")
    );
    let src = ShaderSources {
        hlsl: Some(format!("{prelude}\n{}", source!("diagnostics.hlsl"))),
        metal: Some(format!(
            "#include <metal_stdlib>\nusing namespace metal;\n{prelude}\n{}",
            source!("diagnostics.metal")
        )),
    };
    let mut kinds = vec![R::Buffer, R::Texture(F::Rgba32Float)];
    let mut slots = vec![
        (0, "settings", B::Uniform(64)),
        (2, "destination", B::WriteTexture(F::Rgba32Float)),
    ];
    if seq.uses(Sequence::Stbn) {
        kinds.push(R::Texture(F::Rgba8Unorm));
        slots.push((1, "ti_mask", B::Texture));
    }
    if allocated {
        kinds.push(R::Texture(F::Rgba32Float));
        slots.push((3, "allocation", B::Texture));
    }
    program(src, "sample_grid", size, &kinds, slots)
}

pub(in crate::native::scene3d) fn program(
    src: ShaderSources,
    entry: &'static str,
    size: [u32; 2],
    kinds: &[R],
    slots: Vec<(u32, &'static str, B)>,
) -> Result<ShaderPipeline, crate::ShaderError> {
    let bindings = slots.iter().enumerate().map(|(i, b)| (b.0, i)).collect();
    let kernel = ShaderKernel::new(
        src,
        entry,
        [8, 8, 1],
        slots
            .into_iter()
            .map(|(slot, name, kind)| ShaderBinding {
                slot,
                name: name.into(),
                kind,
            })
            .collect(),
    )?;
    ShaderPipeline::new(
        kinds
            .iter()
            .copied()
            .enumerate()
            .map(|(index, kind)| ShaderResource::External { index, kind })
            .collect(),
        vec![ShaderPass {
            kernel,
            bindings,
            dispatch: ShaderDispatch::Groups([size[0].div_ceil(8), size[1].div_ceil(8), 1]),
        }],
    )
}
