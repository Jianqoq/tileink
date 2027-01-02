//! Evaluate selected direct-light samples and optionally produce penumbra data.
use super::bindings::Frame;
use crate::scene3d::{hybrid::program::Pass, passes::Result};
use crate::{NativeShaderBatch, NativeShaderResource as Res, NativeTexture};

pub(in crate::native::scene3d) fn record(
    batch: &mut NativeShaderBatch,
    frame: &mut Frame<'_>,
    [receivers, geometry, reservoirs]: [Res; 3],
    penumbra: Option<Res>,
    output: &NativeTexture,
) -> Result<Res> {
    let mut inputs = vec![receivers, geometry, reservoirs];
    inputs.extend(penumbra);
    frame.run(batch, Pass::Direct(penumbra.is_some()), &inputs, output)
}
