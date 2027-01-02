//! Optical tracing, receiver continuation and reconstruction input resolve.
use super::bindings::Frame;
use crate::scene3d::{
    hybrid::{
        ViewMode,
        program::{OpticalPass, Pass},
    },
    passes::{Result, invalid},
    sampling::{SamplingDevice, resident::texture},
};
use crate::{NativeShaderBatch, NativeShaderResource as Res, NativeTexture};

pub(in crate::native::scene3d) struct Images([NativeTexture; 2]);

impl Images {
    pub fn acquire<'a>(
        storage: &'a mut Option<Self>,
        device: &SamplingDevice,
        size: [u32; 2],
    ) -> Result<&'a Self> {
        if storage.is_none() {
            *storage = Some(Self([texture(device, size)?, texture(device, size)?]));
        }
        storage
            .as_ref()
            .ok_or_else(|| invalid("missing hybrid optics"))
    }

    pub fn bytes(&self) -> u64 {
        self.0
            .iter()
            .map(|t| u64::from(t.size[0]) * u64::from(t.size[1]) * 16)
            .sum()
    }
}

#[derive(Clone, Copy)]
pub(in crate::native::scene3d) struct RearInputs<'a> {
    pub receivers: Res,
    pub geometry: Res,
    pub queue: Res,
    pub prior_pose: Res,
    pub direct: Res,
    pub guides: [Res; 3],
    pub reusable_prefix: Option<Res>,
    pub transmission: Option<&'a NativeTexture>,
}

pub(in crate::native::scene3d) fn rear_receivers(
    batch: &mut NativeShaderBatch,
    frame: &mut Frame<'_>,
    inputs: RearInputs<'_>,
    signal: &NativeTexture,
) -> Result<(Res, Res)> {
    // NRC's prefix can be aliased after its SDK has consumed it. Other
    // providers keep their hit distance in the original indirect signal.
    let rear = if let Some(prefix) = inputs.reusable_prefix {
        prefix
    } else {
        batch.overwrite_texture(
            inputs
                .transmission
                .ok_or_else(|| invalid("missing transmission lighting texture"))?,
        )?
    };
    let [motion, normal, depth] = inputs.guides;
    batch.profile_group("Hybrid optics / Transmission receivers");
    let ray = frame.run(
        batch,
        Pass::RearTransmission(false),
        &[
            inputs.receivers,
            inputs.geometry,
            inputs.queue,
            rear,
            inputs.prior_pose,
            inputs.direct,
            motion,
            normal,
            depth,
        ],
        signal,
    )?;
    Ok((ray, rear))
}

pub(in crate::native::scene3d) fn rear_matte(
    batch: &mut NativeShaderBatch,
    frame: &mut Frame<'_>,
    [receivers, queue, rear]: [Res; 3],
    signal: &NativeTexture,
) -> Result<Res> {
    frame.run(
        batch,
        Pass::RearTransmission(true),
        &[receivers, queue, rear],
        signal,
    )
}

#[derive(Clone, Copy)]
pub(in crate::native::scene3d) struct TraceInputs {
    pub receivers: Res,
    pub geometry: Res,
    pub base: Res,
    pub queue: Res,
    pub reflection: Res,
    pub diffuse: Option<(Res, Res)>,
    pub transmission: Option<Res>,
}

pub(in crate::native::scene3d) fn trace(
    batch: &mut NativeShaderBatch,
    frame: &mut Frame<'_>,
    input: TraceInputs,
    split: bool,
    output: &Images,
) -> Result<Res> {
    let pass = if split {
        OpticalPass::Reflect
    } else {
        OpticalPass::Unified
    };
    frame.run_with_filter(
        batch,
        Pass::Optics(input.diffuse.is_some(), pass),
        &input.resources(!split),
        input.diffuse.map(|(filtered, _)| filtered),
        &output.0[0],
    )
}

impl TraceInputs {
    fn resources(self, write_transmission: bool) -> Vec<Res> {
        let mut args = vec![
            self.receivers,
            self.geometry,
            self.base,
            self.queue,
            self.reflection,
        ];
        args.extend(self.diffuse.map(|(_, distance)| distance));
        if write_transmission {
            args.extend(self.transmission);
        }
        args
    }
}

pub(in crate::native::scene3d) fn continue_trace(
    batch: &mut NativeShaderBatch,
    frame: &mut Frame<'_>,
    input: TraceInputs,
    records: Res,
) -> Result<()> {
    // The reflection-only pass produced the queue. Use its existing result
    // handle for the continuation, which also owns the transmission writes.
    frame.write(
        batch,
        Pass::Optics(input.diffuse.is_some(), OpticalPass::Continue),
        &input.resources(true),
        input.diffuse.map(|(filtered, _)| filtered),
        records,
        frame.size,
    )
}

pub(in crate::native::scene3d) fn matte(
    batch: &mut NativeShaderBatch,
    frame: &mut Frame<'_>,
    [receivers, queue]: [Res; 2],
    output: &Images,
) -> Result<Res> {
    frame.run(
        batch,
        Pass::Optics(false, OpticalPass::FinishMatte),
        &[receivers, queue],
        &output.0[0],
    )
}

#[derive(Clone, Copy)]
pub(in crate::native::scene3d) struct ResolveInputs {
    pub geometry: Res,
    pub reflection: Res,
    pub records: Res,
    pub queue: Res,
    pub receivers: Res,
    pub signal: Option<(Res, [Res; 3])>,
    pub direct_specular: Option<Res>,
    pub transmission: Option<Res>,
    pub view: ViewMode,
}

pub(in crate::native::scene3d) fn resolve(
    batch: &mut NativeShaderBatch,
    frame: &mut Frame<'_>,
    input: ResolveInputs,
    output: &Images,
) -> Result<Res> {
    batch.profile_group("Hybrid optics / Resolve");
    if input.view == ViewMode::ReflectionSource {
        // Filtering labels would invent hits on unsampled pixels.
        return Ok(input.reflection);
    }
    if let Some((target, [motion, normal, depth])) = input.signal {
        let mut args = vec![
            input.geometry,
            input.reflection,
            input.records,
            input.queue,
            target,
            input.receivers,
            motion,
            normal,
            depth,
        ];
        args.extend(input.direct_specular);
        args.extend(input.transmission);
        frame.run(batch, Pass::Resolve(true), &args, &output.0[1])
    } else {
        frame.run(
            batch,
            Pass::Resolve(false),
            &[input.geometry, input.reflection],
            &output.0[1],
        )
    }
}
