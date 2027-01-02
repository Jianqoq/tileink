//! Contact shadows and preparation of optional secondary work.
use super::bindings::Frame;
use crate::scene3d::{hybrid::program::Pass, passes::Result};
use crate::{NativeShaderBatch, NativeShaderResource as Res, NativeTexture};

#[derive(Clone, Copy)]
pub(in crate::native::scene3d) struct Inputs<'a> {
    pub receivers: Res,
    pub geometry: Res,
    pub direct: Res,
    pub queue: Option<Res>,
    pub reflection_target: Option<&'a NativeTexture>,
    pub diffuse_signal: Option<Res>,
    pub filtered_shadow: Option<Res>,
}

pub(in crate::native::scene3d) fn record(
    batch: &mut NativeShaderBatch,
    frame: &mut Frame<'_>,
    input: Inputs<'_>,
    output: &NativeTexture,
) -> Result<(Res, Option<Res>)> {
    let reflect = input
        .reflection_target
        .map(|target| batch.overwrite_texture(target))
        .transpose()?;
    let mut resources = vec![input.receivers, input.geometry, input.direct];
    resources.extend(input.queue);
    resources.extend(reflect);
    resources.extend(input.diffuse_signal);
    let ambient = frame.run_with_filter(
        batch,
        Pass::Ambient(
            input.filtered_shadow.is_some(),
            input.diffuse_signal.is_some(),
            input.queue.is_some(),
        ),
        &resources,
        input.filtered_shadow,
        output,
    )?;
    Ok((ambient, reflect))
}
