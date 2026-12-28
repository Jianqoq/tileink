//! The probe directory and its directional intervals share a single GPU
//! allocation. This is a per-frame solve, so no camera-relative data can
//! survive a world change. The buffer is cleared by the device.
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
    bytes: u32,
}

impl Work {
    pub fn new(device: &SamplingDevice, [w, h]: [u32; 2]) -> Result<Self> {
        let adapter = &device.context.adapter;
        let bytes = w
            .checked_mul(h)
            .and_then(|n| n.checked_mul(8))
            .and_then(|n| n.checked_add(16))
            .filter(|&n| n <= adapter.limits().storage_buffer_bytes)
            .ok_or_else(|| invalid("hybrid work list exceeds device limits"))?;
        Ok(Self {
            clear: super::super::photons::clear_buckets([1, 1])?,
            buffer: Buffer::new(adapter, bytes as usize).map_err(NativeError::Recording)?,
            bytes,
        })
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
        self.bytes.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
