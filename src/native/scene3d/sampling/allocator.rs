//! Group-local allocator. Observations are supplied by the application or
//! a pilot pass. The result is GPU resident and can feed a subsequent pass
//! directly. No readback or global atomic pass is required.
use super::super::invalid;
use super::{Adaptive, SamplingDevice, gpu, resources::source};
use crate::{
    NativeError, NativeShaderBatch, NativeSubmission, NativeTexture, ShaderBindingKind as B,
    ShaderPipeline, ShaderResourceKind as R, ShaderSources, ShaderTextureFormat as F,
};

#[derive(Clone, Copy)]
pub enum Motion<'a> {
    /// Constant current-to-previous displacement in pixels.
    Translation([f32; 2]),
    /// RGBA32F. XY is current-to-previous displacement, W positive for a
    /// compatible donor. Validate surface identity, normal and depth first.
    Field(&'a NativeTexture),
}

pub struct GpuBudget {
    device: SamplingDevice,
    output: NativeTexture,
    pipeline: ShaderPipeline,
    translation: Option<ShaderPipeline>,
    field: Option<ShaderPipeline>,
    controlled: [Option<ShaderPipeline>; 3],
    pub(super) size: [u32; 2],
    pub(super) assigned: Option<Adaptive>,
}
impl GpuBudget {
    /// # Errors
    /// Requires a nonempty view and support for writable RGBA32F.
    pub fn new(device: &SamplingDevice, size: [u32; 2]) -> Result<Self, NativeError> {
        if size.contains(&0) {
            return Err(invalid("empty budget grid"));
        }
        let pipeline = pipeline(size, false, false, false)?;
        let output = device
            .context
            .create_texture_format(size, 1, false, F::Rgba32Float)?;
        Ok(Self {
            device: device.clone(),
            output,
            pipeline,
            translation: None,
            field: None,
            controlled: Default::default(),
            size,
            assigned: None,
        })
    }
    /// Input RGBA32F = mean, variance, count, temporal difference. Use
    /// `shader::HISTORY` in the producer to incorporate validated history.
    /// Output RGBA32F = sample count, mean, variance, temporal difference.
    /// # Errors
    /// Rejects invalid budget, texture mismatch, or failed GPU recording.
    pub fn allocate(
        &mut self,
        b: Adaptive,
        observations: &NativeTexture,
    ) -> Result<NativeSubmission, NativeError> {
        self.dispatch(b, observations, None, None)
    }

    /// Forward last frame's measured statistics into this frame. The caller
    /// owns two budgets and swaps them after a successful dispatch. On cuts
    /// or resize, restart with allocate and a fresh pilot.
    /// # Errors
    /// Missing history, incompatible resources, or invalid displacement.
    pub fn reproject(
        &mut self,
        b: Adaptive,
        observations: &NativeTexture,
        previous: &Self,
        motion: Motion<'_>,
    ) -> Result<NativeSubmission, NativeError> {
        if previous.size != self.size || previous.assigned.is_none() {
            return Err(invalid("missing budget history"));
        }
        self.dispatch(b, observations, Some((previous.texture(), motion)), None)
    }
    /// Use the GPU controller's target without reading it back.
    /// # Errors
    /// Missing controller output, invalid history or device failure.
    pub fn controlled(
        &mut self,
        b: Adaptive,
        observations: &NativeTexture,
        old: Option<(&Self, Motion<'_>)>,
        control: &super::resident::GpuController,
    ) -> Result<NativeSubmission, NativeError> {
        if old.is_some_and(|(g, _)| g.size != self.size || g.assigned.is_none()) {
            return Err(invalid("missing controlled budget history"));
        }
        let target = control
            .output()
            .ok_or_else(|| invalid("no controller output"))?;
        self.dispatch(
            b,
            observations,
            old.map(|(g, m)| (g.texture(), m)),
            Some(target),
        )
    }
    fn dispatch(
        &mut self,
        b: Adaptive,
        observations: &NativeTexture,
        old: Option<(&NativeTexture, Motion<'_>)>,
        control: Option<&NativeTexture>,
    ) -> Result<NativeSubmission, NativeError> {
        b.validate().map_err(|e| invalid(&e.to_string()))?;
        let [w, h] = self.size;
        if observations.size() != (w, h) {
            return Err(invalid("budget extent mismatch"));
        }
        let mut params = vec![
            w,
            h,
            b.min,
            b.max,
            b.floor.to_bits(),
            b.change_gain.to_bits(),
            (b.target as f32).to_bits(),
            0,
        ];
        let mut batch = NativeShaderBatch::new(&self.device.context);
        let field = matches!(old, Some((_, Motion::Field(_))));
        let kernel = if old.is_none() && control.is_none() {
            &self.pipeline
        } else {
            let variant = if control.is_some() {
                &mut self.controlled[usize::from(old.is_some()) + usize::from(field)]
            } else if field {
                &mut self.field
            } else {
                &mut self.translation
            };
            if variant.is_none() {
                *variant = Some(pipeline(
                    self.size,
                    old.is_some(),
                    field,
                    control.is_some(),
                )?);
            }
            variant
                .as_ref()
                .ok_or_else(|| invalid("missing budget kernel"))?
        };
        let mut extra = Vec::new();
        if let Some((prev, motion)) = old {
            extra.push(batch.import_texture(prev)?);
            match motion {
                Motion::Translation([dx, dy]) if dx.is_finite() && dy.is_finite() => {
                    params.extend([dx.to_bits(), dy.to_bits(), 0, 1f32.to_bits()]);
                }
                Motion::Field(flow) if flow.size() == (w, h) => {
                    extra.push(batch.import_texture(flow)?);
                }
                _ => return Err(invalid("invalid sampling motion")),
            }
        }
        if let Some(t) = control {
            extra.push(batch.import_texture(t)?);
        }
        let settings = batch.buffer(bytemuck::cast_slice(&params).to_vec())?;
        let input = batch.import_texture(observations)?;
        let output = batch.overwrite_texture(&self.output)?;
        let mut args = vec![settings, input, output];
        args.extend(extra);
        batch.record(kernel, &args)?;
        let job = batch.submit()?;
        self.assigned = Some(b);
        Ok(job)
    }
    #[must_use]
    pub const fn texture(&self) -> &NativeTexture {
        &self.output
    }
    /// Diagnostic only. Reuse the texture directly in a real consumer.
    /// # Errors
    /// Requires a previously submitted allocation and a functioning device.
    pub fn read(&self) -> Result<Vec<[f32; 4]>, NativeError> {
        if self.assigned.is_none() {
            return Err(invalid("no allocated sampling budget"));
        }
        gpu::read(&self.device, &self.output)
    }
}

fn pipeline(
    size: [u32; 2],
    history: bool,
    field: bool,
    controlled: bool,
) -> Result<ShaderPipeline, NativeError> {
    let body = source!("budget.hlsli");
    let extra = if history && !field {
        "float4 motion;"
    } else {
        ""
    };
    let prelude = format!(
        "#define TI_CONTROL {}\n#define TI_HISTORY {}\n#define TI_FIELD {}\nstruct TiBudget {{uint4 limits;float4 params;{extra}}};\n{}",
        u8::from(controlled),
        u8::from(history),
        u8::from(field),
        if history { super::shader::HISTORY } else { "" }
    );
    let src = ShaderSources {
        hlsl: Some(format!("{prelude}\n{}\n{body}", source!("budget.hlsl"))),
        metal: Some(format!(
            "#include <metal_stdlib>\nusing namespace metal;\n{prelude}\n{}\n{body}",
            source!("budget.metal")
        )),
    };
    let mut kinds = vec![
        R::Buffer,
        R::Texture(F::Rgba32Float),
        R::Texture(F::Rgba32Float),
    ];
    let mut slots = vec![
        (
            0,
            "settings",
            B::Uniform(if extra.is_empty() { 32 } else { 48 }),
        ),
        (1, "observations", B::Texture),
        (2, "destination", B::WriteTexture(F::Rgba32Float)),
    ];
    if history {
        kinds.push(R::Texture(F::Rgba32Float));
        slots.push((3, "previous", B::Texture));
    }
    if field {
        kinds.push(R::Texture(F::Rgba32Float));
        slots.push((4, "flow", B::Texture));
    }
    if controlled {
        kinds.push(R::Texture(F::Rgba32Float));
        slots.push((5, "target_map", B::Texture));
    }
    gpu::program(src, "allocate_samples", size, &kinds, slots).map_err(|e| invalid(&e.to_string()))
}
