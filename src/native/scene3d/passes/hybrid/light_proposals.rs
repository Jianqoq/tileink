//! Light proposal passes for local emissive ranges and the canonical pool.
use super::bindings::Frame;
use crate::scene3d::{
    hybrid::{
        emitters::STRATA_SIZE,
        program::{POOL_SIDE, Pass},
    },
    passes::{Result, invalid},
    sampling::{SamplingDevice, resident::texture},
};
use crate::{NativeShaderBatch, NativeTexture};

pub(in crate::native::scene3d) fn local(
    batch: &mut NativeShaderBatch,
    frame: &mut Frame<'_>,
    device: &SamplingDevice,
    storage: &mut Option<NativeTexture>,
) -> Result<()> {
    let [width, height] = STRATA_SIZE;
    if storage.is_none() {
        *storage = Some(texture(device, [width * 3, height])?);
    }
    let table = storage
        .as_ref()
        .ok_or_else(|| invalid("missing local light samples"))?;
    let strata = frame.run(batch, Pass::LocalSamples, &[], table)?;
    frame.set_local_samples(strata);
    Ok(())
}

pub(in crate::native::scene3d) fn pool(
    batch: &mut NativeShaderBatch,
    frame: &mut Frame<'_>,
    device: &SamplingDevice,
    storage: &mut Option<NativeTexture>,
) -> Result<()> {
    if storage.is_none() {
        // Canonical samples, two sky planes and a resolved secondary draw.
        *storage = Some(texture(device, [POOL_SIDE, 4 * POOL_SIDE])?);
    }
    let image = storage
        .as_ref()
        .ok_or_else(|| invalid("missing light sample storage"))?;
    let target = batch.overwrite_texture(image)?;
    frame.record_light_pool(batch, target)
}
