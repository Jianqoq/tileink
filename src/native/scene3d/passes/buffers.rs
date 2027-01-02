//! Shared GPU buffer initialization.
use crate::scene3d::{
    passes::{Result, invalid},
    sampling::gpu,
};
use crate::{ShaderBindingKind as B, ShaderPipeline, ShaderResourceKind as R, ShaderSources};

pub(in crate::native::scene3d) fn clear_buckets(size: [u32; 2]) -> Result<ShaderPipeline> {
    let [w, h] = size;
    let reset = gpu::program(
        ShaderSources {
            hlsl: Some(format!(
                "RWByteAddressBuffer grid:register(u0);
            [numthreads(8,8,1)] void clear_grid(uint2 p:SV_DispatchThreadID){{
                if(p.x<{w}u&&p.y<{h}u)grid.Store4(16u*(p.x+p.y*{w}u),uint4(0,0,0,0));}}"
            )),
            metal: None,
        },
        "clear_grid",
        size,
        &[R::Buffer],
        vec![(0, "grid", B::ReadWriteBuffer)],
    )
    .map_err(|e| invalid(&e.to_string()))?;
    Ok(reset)
}

pub(in crate::native::scene3d) fn reset_queue() -> Result<ShaderPipeline> {
    gpu::program(
        ShaderSources {
            hlsl: Some(include_str!("../../../shaders/sampling/scene/path_reset.hlsl").into()),
            metal: None,
        },
        "reset_paths",
        [1, 1],
        &[R::Buffer, R::Buffer],
        vec![
            (0, "next_queue", B::ReadWriteBuffer),
            (1, "launch", B::ReadWriteBuffer),
        ],
    )
    .map_err(|e| invalid(&e.to_string()))
}
