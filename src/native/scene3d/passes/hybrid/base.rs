//! Base lighting combine, before optical contributions and display.
use super::bindings::Frame;
use crate::scene3d::{hybrid::program::Pass, passes::Result};
use crate::{NativeShaderBatch, NativeShaderResource as Res, NativeTexture};

pub(in crate::native::scene3d) fn record(
    batch: &mut NativeShaderBatch,
    frame: &mut Frame<'_>,
    geometry_and_lighting: [Res; 4],
    indirect: Option<Res>,
    filtered_diffuse: Option<Res>,
    output: &NativeTexture,
) -> Result<Res> {
    let mut inputs = Vec::from(geometry_and_lighting);
    inputs.extend(indirect);
    frame.run_with_filter(
        batch,
        Pass::Base {
            diffuse: filtered_diffuse.is_some(),
            indirect: indirect.is_some(),
        },
        &inputs,
        filtered_diffuse,
        output,
    )
}
