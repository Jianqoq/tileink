//! Hybrid NRC probe tracing and optional SDK update and query.
use super::bindings::Frame;
use crate::scene3d::{
    hybrid::{NrcGi, nrc::Cache, program::Pass},
    passes::{Result, invalid},
};
use crate::{NativeShaderBatch, NativeShaderResource as Res, NativeTexture};

#[derive(Clone, Copy)]
pub(in crate::native::scene3d) struct Trace {
    pub distance: Res,
    records: Res,
}

pub(in crate::native::scene3d) fn trace(
    batch: &mut NativeShaderBatch,
    frame: &mut Frame<'_>,
    cache: &Cache,
    [receivers, geometry]: [Res; 2],
    settings: NrcGi,
) -> Result<Trace> {
    let network = cache
        .state
        .current()
        .ok_or_else(|| invalid("missing NRC GI network"))?;
    let prefix = cache
        .prefix
        .as_ref()
        .ok_or_else(|| invalid("missing NRC GI prefix"))?;
    let records = batch.overwrite_texture(&network.records)?;
    let options = batch.buffer(
        bytemuck::cast_slice(&[
            settings.bounces,
            u32::from(cache.training_frames >= settings.training_frames),
        ])
        .to_vec(),
    )?;
    let distance = frame.run(
        batch,
        Pass::NrcTrace,
        &[receivers, geometry, records, options],
        prefix,
    )?;
    Ok(Trace { distance, records })
}

pub(in crate::native::scene3d) fn update<'a>(
    batch: &mut NativeShaderBatch,
    cache: &'a Cache,
    trace: Trace,
    index: u32,
) -> Result<(Res, &'a NativeTexture)> {
    let network = cache
        .state
        .current()
        .ok_or_else(|| invalid("missing NRC GI network"))?;
    let signal = network.record(batch, trace.records, trace.distance, index)?;
    Ok((signal, &network.output))
}
