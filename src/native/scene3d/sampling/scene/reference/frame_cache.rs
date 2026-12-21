//! Current-frame spatial reuse. No readback, temporal dependency, or SDK session.
use super::{NativeShaderBatch, Result, ShaderPipeline, invalid};
use crate::{
    NativeError, NativeShaderResource,
    native::runtime::{adapter::Adapter, compute::PrivateScratch},
};

// Six u32 words per slot. The final word holds the overflow flag
// and bits for the coarse occupancy check, cleared in the same dispatch.
const STRIDE: u32 = 24;
fn capacity(seeds: u32, limit: u32) -> Result<u32> {
    // Up to five entries per seed. Leave room for collisions but cap working
    // storage at 96 MiB. Failed probes always fall back to ray tracing.
    let limit = (limit / STRIDE).min(1 << 22);
    if seeds == 0 || limit < 8 {
        return Err(invalid("frame cache storage unavailable"));
    }
    let ceiling = 1u32 << limit.ilog2();
    Ok(seeds.saturating_mul(8).min(ceiling).next_power_of_two())
}

pub(super) struct Grid {
    buffer: PrivateScratch,
    slots: u32,
    reset: ShaderPipeline,
}
impl Grid {
    pub fn prepare<'a>(
        current: &'a mut Option<Self>,
        adapter: &Adapter,
        seeds: u32,
    ) -> Result<&'a Self> {
        let slots = capacity(seeds, adapter.limits().storage_buffer_bytes)?;
        if current.as_ref().is_none_or(|g| g.slots != slots) {
            let buffer = PrivateScratch::new(adapter, (slots * STRIDE) as usize)
                .map_err(NativeError::Recording)?;
            // Use a small buffer-only dispatch. Each pair of 24-byte
            // slots covers exactly three 16-byte stores, without padding.
            let width = (slots / 2).min(1024);
            let reset = super::super::photons::clear_buckets([width, (slots / 2 / width) * 3])?;
            *current = Some(Self {
                buffer,
                slots,
                reset,
            });
        }
        current.as_ref().ok_or_else(|| invalid("missing ORCA grid"))
    }
    pub const fn slots(&self) -> u32 {
        self.slots
    }
    pub fn bytes(&self) -> u64 {
        u64::from(self.slots * STRIDE)
    }
    pub fn clear(&self, b: &mut NativeShaderBatch) -> Result<NativeShaderResource> {
        let buffer = self
            .buffer
            .bind(&mut b.batch)
            .map(NativeShaderResource)
            .map_err(NativeError::Recording)?;
        b.record(&self.reset, &[buffer])?;
        Ok(buffer)
    }
}

#[test]
fn frame_cache_capacity_handles_padding_and_device_limits() {
    assert_eq!(capacity(1, u32::MAX).unwrap(), 8);
    assert_eq!(capacity(6, u32::MAX).unwrap(), 64);
    assert_eq!(capacity(129600, u32::MAX).unwrap(), 1 << 20);
    assert_eq!(capacity(518400, 128 << 20).unwrap(), 1 << 22);
    assert_eq!(capacity(518400, 16 << 20).unwrap(), 1 << 19);
    assert!(capacity(0, u32::MAX).is_err());
    assert!(capacity(16, STRIDE * 7).is_err());
}
