//! One deterministic GPU-resident photon proposal map per transport batch.
//! The grid never accumulates across cameras or light edits.
use crate::scene3d::{
    passes::{Result, buffers::clear_buckets, dispatch, invalid},
    sampling::{SamplingDevice, resident, scene::paths::scratch},
};
use crate::{NativeShaderBatch, NativeShaderResource as Res, NativeTexture, ShaderPipeline};

pub(in crate::native::scene3d) struct Photons {
    reset: ShaderPipeline,
    map: NativeTexture,
    emit: ShaderPipeline,
    bytes: usize,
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
            map: resident::texture(device, size)?,
            bytes: bytes as usize,
        })
    }
    pub fn clear(&self, batch: &mut NativeShaderBatch) -> Result<Res> {
        let grid = scratch(batch, self.bytes)?;
        dispatch(batch, &self.reset, &[grid])?;
        Ok(grid)
    }

    pub fn emit(
        &self,
        batch: &mut NativeShaderBatch,
        grid: Res,
        config: &[u8],
        base: &[Res],
        geometry: &[Res],
    ) -> Result<Res> {
        let map = batch.overwrite_texture(&self.map)?;
        let mut args = base.to_vec();
        args[0] = batch.buffer(config.to_vec())?;
        args.push(grid);
        args.extend_from_slice(geometry);
        args.push(map);
        dispatch(batch, &self.emit, &args)?;
        Ok(map)
    }
}
