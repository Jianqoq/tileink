//! One deterministic GPU-resident photon proposal map per transport batch.
//! The grid never accumulates across cameras or light edits.
use super::{Result, SamplingDevice, invalid, paths::scratch};
use crate::{
    NativeShaderBatch, NativeShaderResource as Res, NativeTexture, ShaderBindingKind as B,
    ShaderPipeline, ShaderResourceKind as R, ShaderSources,
};

pub(super) struct Photons {
    reset: ShaderPipeline,
    map: NativeTexture,
    pub emit: ShaderPipeline,
    bytes: usize,
}

pub(super) fn clear_buckets(size: [u32; 2]) -> Result<ShaderPipeline> {
    let [w, h] = size;
    let reset = super::super::gpu::program(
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
impl Photons {
    pub fn new(
        device: &SamplingDevice,
        size: [u32; 2],
        emit: ShaderPipeline,
        vcm: bool,
    ) -> Result<Self> {
        let [w, h] = size;
        let bytes = w
            .checked_mul(h)
            .and_then(|n| n.checked_mul(if vcm { 80 } else { 32 }))
            .ok_or_else(|| invalid("photon grid exceeds 32-bit addressing"))?;
        let reset = clear_buckets(size)?;
        Ok(Self {
            reset,
            emit,
            map: super::super::resident::texture(device, size)?,
            bytes: bytes as usize,
        })
    }
    pub fn prepare(
        &self,
        b: &mut NativeShaderBatch,
        config: &[u8],
        base: &[Res],
        geometry: &[Res],
    ) -> Result<[Res; 2]> {
        let grid = scratch(b, self.bytes)?;
        let map = b.overwrite_texture(&self.map)?;
        b.record(&self.reset, &[grid])?;
        let mut args = base.to_vec();
        args[0] = b.buffer(config.to_vec())?;
        args.push(grid);
        args.extend_from_slice(geometry);
        args.push(map);
        b.record(&self.emit, &args)?;
        Ok([grid, map])
    }
}
