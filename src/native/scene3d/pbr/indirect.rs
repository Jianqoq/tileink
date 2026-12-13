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

use graphics::{INDEXED_ARGS_BYTES, INSTANCE_BYTES, WINDOW};
// The input appends two float3 bounds with one packed word apiece.
const CANDIDATE: usize = INSTANCE_BYTES + 2 * size_of::<[u32; 4]>();
const OUTPUT: usize = INSTANCE_BYTES + INDEXED_ARGS_BYTES;

pub(super) fn enabled(count: usize, storage: u32, dispatch: u32) -> bool {
    let groups = count.div_ceil(WINDOW);
    cfg!(any(feature = "dx12", feature = "vulkan"))
        && count >= 1024
        && groups <= dispatch as usize
        && groups <= storage as usize / (WINDOW * CANDIDATE.max(OUTPUT))
}

fn pipeline(groups: u32) -> Result<ShaderPipeline> {
    let kernel = ShaderKernel::new(
        ShaderSources {
            hlsl: Some(format!(
                "#define WINDOW {WINDOW}\n#define STRIDE {INSTANCE_BYTES}\n\
                 #define CANDIDATE {CANDIDATE}\n#define ARG_BYTES {INDEXED_ARGS_BYTES}\n{}",
                include_str!("../../../shaders/visibility.hlsl")
            )),
            metal: None,
        },
        "compact",
        [WINDOW as u32, 1, 1],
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
    let capacity = pass.draws.len().next_multiple_of(WINDOW);
    let mut data = Vec::with_capacity(capacity * CANDIDATE);
    for run in pass.runs() {
        for segment in run.meshes() {
            let first = data.len() / CANDIDATE % WINDOW;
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
    data.resize(capacity * CANDIDATE, 0);
    let input = batch.buffer(data)?;
    // The first region is an array of complete CBV windows. One indexed
    // indirect argument slot per candidate follows it, addressed by run start.
    let output = batch.scratch(capacity * OUTPUT)?;
    record_bindings(
        batch,
        &pipeline((capacity / WINDOW) as u32)?,
        &[input, output],
    )?;
    pass.indirect = Some(output);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visibility_respects_padded_storage_and_dispatch_limits() {
        let bytes = 9 * 128 * 160;
        assert!(!enabled(1023, bytes, 9));
        assert!(!enabled(1025, bytes - 1, 9));
        assert!(!enabled(1025, bytes, 8));
        assert_eq!(
            enabled(1025, bytes, 9),
            cfg!(any(feature = "dx12", feature = "vulkan"))
        );
        assert!(!enabled(usize::MAX, u32::MAX, u32::MAX));
    }

    #[test]
    fn visibility_reserves_arguments_without_uploading_zeros() -> Result<()> {
        let mut batch = ComputeBatch::new();
        let id = batch.scratch(128 * (128 + 20))?;
        assert_eq!(batch.size(id)?, 128 * (128 + 20));
        assert!(batch.resources()[id.index()].bytes().is_empty());
        assert!(batch.scratch(0).is_err());
        assert!(batch.scratch(3).is_err());
        Ok(())
    }
}
