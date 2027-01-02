//! ORCA diffuse reconstruction from the updated `SHaRC` cache.
use super::bindings::Frame;
use super::sharc::Updated;
use crate::scene3d::{hybrid::program::Pass, passes::Result};
use crate::{NativeShaderBatch, NativeShaderResource as Res, NativeTexture};

pub(in crate::native::scene3d) fn reconstruct(
    batch: &mut NativeShaderBatch,
    frame: &mut Frame<'_>,
    [receivers, geometry]: [Res; 2],
    input: &Updated<'_>,
    output: &NativeTexture,
) -> Result<Res> {
    batch.profile_group("Hybrid indirect / ORCA reconstruction");
    let [table, options, seeds] = input.bindings();
    frame.run(
        batch,
        Pass::Orca,
        &[receivers, geometry, table, options, seeds],
        output,
    )
}
