//! GPU visibility for large, shadowed scenes. Camera and light each need
//! only a subset of the union selected for LOD. Retain the CPU path for small
//! views, where dispatching and staging another buffer costs more than culling.
use super::{ComputeBatch, graphics};
use crate::native::runtime::program_shader::pipeline::record_bindings;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
use crate::{
    ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel, ShaderPass,
    ShaderPipeline, ShaderResource, ShaderResourceKind, ShaderSources,
};

pub(super) fn enabled(count: usize) -> bool {
    cfg!(any(feature = "dx12", feature = "vulkan")) && (1024..=128 * 65535).contains(&count)
}

fn pipeline(groups: u32) -> Result<ShaderPipeline> {
    let kernel = ShaderKernel::new(
        ShaderSources {
            hlsl: Some(include_str!("../../../shaders/visibility.hlsl").into()),
            metal: None,
        },
        "compact",
        [128, 1, 1],
        [
            (0, "candidates", B::ReadBuffer),
            (1, "visible", B::ReadWriteBuffer),
        ]
        .into_iter()
        .map(|(slot, name, kind)| ShaderBinding {
            slot,
            name: name.into(),
            kind,
        })
        .collect(),
    )?;
    Ok(ShaderPipeline::new(
        (0..2)
            .map(|index| ShaderResource::External {
                index,
                kind: ShaderResourceKind::Buffer,
            })
            .collect(),
        vec![ShaderPass {
            kernel,
            bindings: vec![(0, 0), (1, 1)],
            dispatch: ShaderDispatch::Groups([groups, 1, 1]),
        }],
    )?)
}

pub(super) fn record(batch: &mut ComputeBatch, pass: &mut graphics::Pass) -> Result<()> {
    if pass.draws.is_empty() {
        return Ok(());
    }
    let capacity = pass.draws.len().next_multiple_of(128);
    let mut data = Vec::with_capacity(capacity * 160);
    for run in pass.runs() {
        for segment in run.meshes() {
            let first = data.len() / 160 % 128;
            let last = first + segment.len() - 1;
            let span = (first | (last << 8)) as u32;
            for d in segment {
                data.extend_from_slice(bytemuck::bytes_of(&d.constants));
                data.extend_from_slice(bytemuck::bytes_of(&d.bounds[0]));
                data.extend_from_slice(&span.to_le_bytes());
                data.extend_from_slice(bytemuck::bytes_of(&d.bounds[1]));
                data.extend_from_slice(&d.count.to_le_bytes());
            }
        }
    }
    data.resize(capacity * 160, 0);
    let input = batch.buffer(data)?;
    // The first region is an array of complete CBV windows. One indexed
    // indirect argument slot per candidate follows it, addressed by run start.
    let output = batch.buffer(vec![0; capacity * (128 + 20)])?;
    record_bindings(batch, &pipeline((capacity / 128) as u32)?, &[input, output])?;
    pass.indirect = Some(output);
    Ok(())
}
