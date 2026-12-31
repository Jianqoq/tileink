//! The probe directory and its directional intervals share a single GPU
//! allocation. This is a per-frame solve, so no camera-relative data can
//! survive a world change. The buffer is cleared by the device.
use super::program::FrontProbes;
use super::{Cascades, Result, SamplingDevice, invalid};
use crate::{
    NativeError, NativeShaderBatch, NativeShaderResource, NativeTexture, ShaderPipeline,
    native::runtime::buffer::Buffer, scene3d::sampling::resident::texture,
};

pub(super) struct Probes {
    pub ray: NativeTexture,
    clear: ShaderPipeline,
    buffer: Buffer,
    bytes: u32,
}

fn layout(c: Cascades, limit: u32) -> Result<u32> {
    // Reserve 16 bytes per slot for the compact owner/signature table
    // (including wraparound reads) and 32 bytes per angular bin.
    // Each successive level doubles spacing and splits each bin in four.
    let mut bytes = 0u64;
    for level in 0..c.levels {
        let scale = 1u64 << (2 * level);
        let probes = (u64::from(c.capacity) / scale).max(1);
        bytes += probes * (16 + 32 * u64::from(c.directions) * scale);
    }
    // Round the clear dispatch up to integral rows of 256 uint4 stores.
    let bytes = bytes.next_multiple_of(4096);
    if bytes == 0 || bytes > u64::from(limit) {
        return Err(invalid(
            "hybrid cascade directory exceeds GPU storage limits",
        ));
    }
    Ok(bytes as u32)
}

impl Probes {
    pub fn acquire<'a>(
        cache: &'a mut Option<Self>,
        d: &SamplingDevice,
        size: [u32; 2],
        c: Cascades,
    ) -> Result<&'a Self> {
        let adapter = &d.context.adapter;
        let bytes = layout(c, adapter.limits().storage_buffer_bytes)?;
        if cache.as_ref().is_none_or(|p| p.bytes != bytes) {
            *cache = Some(Self {
                buffer: Buffer::new(adapter, bytes as usize).map_err(NativeError::Recording)?,
                clear: super::super::photons::clear_buckets([256, bytes / 4096])?,
                ray: texture(d, size)?,
                bytes,
            });
        }
        cache
            .as_ref()
            .ok_or_else(|| invalid("missing hybrid cascade directory"))
    }
    pub fn reset(&self, b: &mut NativeShaderBatch) -> Result<NativeShaderResource> {
        let res = b
            .batch
            .overwrite_buffer(&self.buffer)
            .map(NativeShaderResource)
            .map_err(NativeError::Recording)?;
        b.record(&self.clear, &[res])?;
        Ok(res)
    }
    pub fn bytes(&self) -> u64 {
        u64::from(self.bytes) + u64::from(self.ray.size[0]) * u64::from(self.ray.size[1]) * 16
    }
}

pub(super) struct Work {
    clear: ShaderPipeline,
    buffer: Buffer,
    front: Option<Buffer>,
    front_capacity: [u32; 2],
    bytes: u32,
    pub slots: u32,
}

pub(super) const FRONT_HIT_BYTES: u32 = 32;

// Keep the camera depth and eight containing object IDs after the
// irradiance table. The two work lists and counters keep their offsets.
const SENSOR_BYTES: u32 = 9 * 4;
// The optional
// tail stores current-frame irradiance for sharp optical paths. Each entry
// contains six key words, two counts and six pairs of fixed-point sums.
// Keep the list usable even on devices with no room for the tail.
fn work_layout([w, h]: [u32; 2], reuse: bool, limit: u32) -> Result<(u32, u32)> {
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
    Ok((bytes + slots * STRIDE, slots))
}

impl Work {
    pub fn acquire<'a>(
        work: &'a mut Option<Self>,
        device: &SamplingDevice,
        size: [u32; 2],
        reuse: bool,
        group_front: bool,
    ) -> Result<&'a Self> {
        let adapter = &device.context.adapter;
        let limit = adapter.limits().storage_buffer_bytes;
        let (bytes, slots) = work_layout(size, reuse, limit)?;
        let front_capacity = if group_front {
            [
                front_layout(size, 4, limit),
                front_layout(size, 4 + FRONT_HIT_BYTES, limit),
            ]
        } else {
            [0; 2]
        };
        if work.as_ref().is_none_or(|w| {
            w.bytes != bytes || w.slots != slots || w.front_capacity != front_capacity
        }) {
            let [ordinary, split] = front_capacity;
            let buffer = Buffer::new(adapter, bytes as usize).map_err(NativeError::Recording)?;
            // An optional queue expansion follows the local path state's headroom policy.
            // Query once at allocation time. A failed expansion keeps the ordinary queue.
            let mut front = None;
            if split > 0
                && adapter.memory_usage().is_some_and(|memory| {
                    u64::from(split) <= memory.budget_bytes.saturating_sub(memory.used_bytes) / 8
                })
            {
                front = Buffer::new(adapter, split as usize).ok();
            }
            if front.is_none() && ordinary > 0 {
                front =
                    Some(Buffer::new(adapter, ordinary as usize).map_err(NativeError::Recording)?);
            }
            *work = Some(Self {
                clear: super::super::photons::clear_buckets([1, 1])?,
                buffer,
                front,
                front_capacity,
                bytes,
                slots,
            });
        }
        work.as_ref()
            .ok_or_else(|| invalid("missing hybrid work list"))
    }
    pub fn front_probes(&self) -> FrontProbes {
        match &self.front {
            Some(front) if front.state.size == self.front_capacity[1] => FrontProbes::SplitFirstHit,
            Some(_) => FrontProbes::Grouped,
            None => FrontProbes::Ungrouped,
        }
    }
    pub fn reset(
        &self,
        b: &mut NativeShaderBatch,
    ) -> Result<(NativeShaderResource, Option<NativeShaderResource>)> {
        let mut clear = |buffer: &Buffer| -> Result<NativeShaderResource> {
            let res = b
                .batch
                .overwrite_buffer(buffer)
                .map(NativeShaderResource)
                .map_err(NativeError::Recording)?;
            b.record(&self.clear, &[res])?;
            Ok(res)
        };
        Ok((
            clear(&self.buffer)?,
            self.front.as_ref().map(clear).transpose()?,
        ))
    }
    pub fn bytes(&self) -> u64 {
        u64::from(self.bytes) + self.front.as_ref().map_or(0, |b| u64::from(b.state.size))
    }
}

fn front_layout([w, h]: [u32; 2], stride: u32, limit: u32) -> u32 {
    w.checked_mul(h)
        .and_then(|pixels| pixels.checked_mul(stride))
        .and_then(|bytes| bytes.checked_add(16))
        .filter(|&bytes| bytes <= limit)
        .unwrap_or(0)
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
            let front = 16 + n * 4;
            assert_eq!(front_layout(size, 4, front), front);
            assert_eq!(front_layout(size, 4, front - 1), 0);
            let split_front = front + n * FRONT_HIT_BYTES;
            assert_eq!(
                front_layout(size, 4 + FRONT_HIT_BYTES, split_front),
                split_front
            );
            assert_eq!(front_layout(size, 4 + FRONT_HIT_BYTES, split_front - 1), 0);
            assert_eq!(work_layout(size, false, u32::MAX).unwrap(), (mandatory, 0));
            assert!(work_layout(size, true, mandatory - 1).is_err());
            for room in [0, 79, 80, 480, 1 << 27] {
                let limit = mandatory + room;
                let (bytes, slots) = work_layout(size, true, limit).unwrap();
                assert!(slots == 0 || slots.is_power_of_two());
                assert_eq!(slots > 0, room >= 80 && n >= 16);
                assert!(5 * slots <= n && slots <= 1 << 17);
                assert_eq!(bytes, mandatory + slots * 80);
                assert!(bytes <= limit);
            }
        }
        assert!(work_layout([u32::MAX, 2], true, u32::MAX).is_err());
        assert_eq!(front_layout([u32::MAX, 2], 4, u32::MAX), 0);
        assert_eq!(front_layout([1 << 29, 1], 4 + FRONT_HIT_BYTES, u32::MAX), 0);
    }

    #[test]
    fn hybrid_cascade_storage_is_bounded_and_cleared_in_full_rows() {
        let mut c = Cascades {
            levels: 6,
            spacing: 0.1,
            directions: 3,
            capacity: 64,
        };
        let mut expected = 0;
        for i in 0..6 {
            let k = 4u32.pow(i);
            expected += (64 / k).max(1) * (16 + 32 * 3 * k);
        }
        let n = layout(c, u32::MAX).unwrap();
        assert_eq!(n, expected.next_multiple_of(4096));
        assert!(layout(c, n - 1).is_err());
        c.capacity = 1 << 20;
        c.directions = 64;
        assert!(layout(c, u32::MAX).is_err());
    }
}
