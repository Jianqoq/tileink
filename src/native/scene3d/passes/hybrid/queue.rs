//! Secondary work lists and the optional optical irradiance cache.
use crate::native::runtime::buffer::Buffer;
use crate::scene3d::passes::dispatch;
use crate::scene3d::{
    passes::{Result, buffers::clear_buckets, invalid},
    sampling::SamplingDevice,
};
use crate::{NativeError, NativeShaderBatch, NativeShaderResource, ShaderPipeline};

pub(in crate::native::scene3d) struct Work {
    clear: ShaderPipeline,
    buffer: Buffer,
    bytes: u32,
    pub slots: u32,
    pub matte_capacity: u32,
}

// Keep the camera depth and eight containing object IDs after the
// irradiance table. The two work lists and counters keep their offsets.
const SENSOR_BYTES: u32 = 9 * 4;
const MATTE_BYTES: u32 = 112;
// The optional
// tail stores current-frame irradiance for sharp optical paths. Each entry
// contains six key words, two counts and six pairs of fixed-point sums.
// Keep the list usable even on devices with no room for the tail.
fn work_layout(
    [w, h]: [u32; 2],
    reuse: bool,
    matte_budget_mib: u32,
    limit: u32,
) -> Result<(u32, u32, u32)> {
    const STRIDE: u32 = 80;
    let pixels = w
        .checked_mul(h)
        .ok_or_else(|| invalid("hybrid work list overflow"))?;
    let bytes = pixels
        .checked_mul(8)
        .and_then(|n| n.checked_add(16 + SENSOR_BYTES))
        .filter(|&n| n <= limit)
        .ok_or_else(|| invalid("hybrid work list exceeds device limits"))?;
    let max_slots = ((limit - bytes) / STRIDE).min(1 << 17);
    let slots = if reuse && max_slots > 0 && pixels >= 16 {
        // One entry per 16 pixels, rounded up. Five uint4 stores per slot
        // fit in the ambient pass even for the smallest enabled extent.
        pixels
            .div_ceil(16)
            .next_power_of_two()
            .min(1 << max_slots.ilog2())
    } else {
        0
    };
    let bytes = bytes + slots * STRIDE;
    let matte_bytes = (limit - bytes).min(matte_budget_mib.saturating_mul(1 << 20));
    let matte_capacity = pixels.min(matte_bytes / MATTE_BYTES);
    Ok((bytes + matte_capacity * MATTE_BYTES, slots, matte_capacity))
}

impl Work {
    pub fn acquire<'a>(
        work: &'a mut Option<Self>,
        device: &SamplingDevice,
        size: [u32; 2],
        reuse: bool,
        matte_budget_mib: u32,
    ) -> Result<&'a Self> {
        let adapter = &device.context.adapter;
        let limit = adapter.limits().storage_buffer_bytes;
        let (bytes, slots, matte_capacity) = work_layout(size, reuse, matte_budget_mib, limit)?;
        if work.as_ref().is_none_or(|w| {
            w.bytes != bytes || w.slots != slots || w.matte_capacity != matte_capacity
        }) {
            let buffer = Buffer::new(adapter, bytes as usize).map_err(NativeError::Recording)?;
            *work = Some(Self {
                clear: clear_buckets([1, 1])?,
                buffer,
                bytes,
                slots,
                matte_capacity,
            });
        }
        work.as_ref()
            .ok_or_else(|| invalid("missing hybrid work list"))
    }
    pub fn reset(&self, b: &mut NativeShaderBatch) -> Result<NativeShaderResource> {
        let res = b
            .batch
            .overwrite_buffer(&self.buffer)
            .map(NativeShaderResource)
            .map_err(NativeError::Recording)?;
        dispatch(b, &self.clear, &[res])?;
        Ok(res)
    }

    pub fn bytes(&self) -> u64 {
        u64::from(self.bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hybrid_optical_work_preserves_both_queues_and_fits_the_clear_dispatch() {
        for size in [
            [1, 1],
            [2, 7],
            [4, 4],
            [17, 1],
            [111, 75],
            [1920, 1080],
            [4096, 2160],
        ] {
            let n = size[0] * size[1];
            let mandatory = 16 + n * 8 + SENSOR_BYTES;
            assert_eq!(
                work_layout(size, false, 0, u32::MAX).unwrap(),
                (mandatory, 0, 0)
            );
            assert!(work_layout(size, true, 0, mandatory - 1).is_err());
            for room in [0, 79, 80, 480, 1 << 27] {
                let limit = mandatory + room;
                let (bytes, slots, matte_capacity) = work_layout(size, true, 0, limit).unwrap();
                assert!(slots == 0 || slots.is_power_of_two());
                assert_eq!(slots > 0, room >= 80 && n >= 16);
                assert!(5 * slots <= n && slots <= 1 << 17);
                assert_eq!(bytes, mandatory + slots * 80);
                assert_eq!(matte_capacity, 0);
                assert!(bytes <= limit);
            }
        }
        assert!(work_layout([u32::MAX, 2], true, 0, u32::MAX).is_err());
    }

    #[test]
    fn hybrid_matte_work_fits_the_buffer_and_caps_its_own_capacity() {
        let size = [1920, 1080];
        let mandatory = 16 + size[0] * size[1] * 8 + SENSOR_BYTES;
        for budget in [0, 1, 64, 128] {
            for room in [0, MATTE_BYTES - 1, 2 * MATTE_BYTES, 256 << 20] {
                let (bytes, slots, capacity) =
                    work_layout(size, false, budget, mandatory + room).unwrap();
                assert_eq!(slots, 0);
                assert_eq!(capacity, room.min(budget << 20) / MATTE_BYTES);
                assert_eq!(bytes, mandatory + capacity * MATTE_BYTES);
            }
        }
        let (bytes, _, capacity) = work_layout([2, 7], false, 128, u32::MAX).unwrap();
        assert_eq!(capacity, 14);
        assert_eq!(bytes, 16 + SENSOR_BYTES + 14 * (8 + MATTE_BYTES));
    }
}
