//! G-buffer evaluation and the initial direct-light reservoir.
use super::bindings::Frame;
use crate::scene3d::{
    hybrid::program::Pass,
    passes::{Result, invalid},
};
use crate::{NativeShaderBatch, NativeShaderResource as Res, NativeTexture};

#[derive(Clone, Copy)]
pub(in crate::native::scene3d) struct Targets<'a> {
    pub geometry: &'a NativeTexture,
    pub reservoirs: &'a NativeTexture,
}

pub(in crate::native::scene3d) fn record(
    batch: &mut NativeShaderBatch,
    frame: &mut Frame<'_>,
    primary_and_history: [Res; 3],
    guides: Option<[Res; 3]>,
    queue: Option<Res>,
    targets: Targets<'_>,
) -> Result<[Res; 2]> {
    let reservoirs = batch.overwrite_texture(targets.reservoirs)?;
    let mut inputs = Vec::from(primary_and_history);
    inputs.push(reservoirs);
    inputs.extend(guides.into_iter().flatten());
    if frame.enclosed() {
        inputs.push(queue.ok_or_else(|| invalid("missing hybrid camera work queue"))?);
    }
    let geometry = frame.run(
        batch,
        Pass::GBuffer(guides.is_some()),
        &inputs,
        targets.geometry,
    )?;
    Ok([geometry, reservoirs])
}
