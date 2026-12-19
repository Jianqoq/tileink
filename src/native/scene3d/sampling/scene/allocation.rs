//! Frame-local adaptive resources. The pilot belongs to the previous
//! generation until allocation has finished reading it. Transport then
//! overwrites it once, independently of continuation count or chunking.
use super::super::resident;
use super::{
    GpuVisibility, Result, guiding::Field, invalid, paths::scratch, transport_kernel::Signals,
};
use crate::{NativeShaderBatch, NativeShaderResource as Res, NativeTexture, ShaderPipeline};

pub(super) struct History {
    pub moments: Field,
    pilot: NativeTexture,
}
impl History {
    pub fn new(primary: &GpuVisibility) -> Result<Self> {
        let (device, size) = primary.extent();
        Ok(Self {
            moments: Field::new(primary)?,
            pilot: resident::texture(device, size)?,
        })
    }
    pub fn pilot(&self, b: &mut NativeShaderBatch, discard: bool) -> Result<Res> {
        if discard {
            b.overwrite_texture(&self.pilot)
        } else {
            b.import_texture(&self.pilot)
        }
    }
}

// At most one lane per horizontal pair can exceed nominal SPP. The list
// holds IDs and the payload holds color, optional split lobes and training.
// Keep its stride in sync with reference_dispatch.hlsli.
fn tail_bytes([w, h]: [u32; 2], signals: Signals) -> Result<usize> {
    let stride = match signals {
        Signals::Color => 16,
        Signals::Split | Signals::Distances | Signals::SharedDistances => 48,
        Signals::Training | Signals::Coverage => 64,
    };
    let row = w
        .checked_mul(4)
        .and_then(|bytes| (w / 2).checked_mul(stride)?.checked_add(bytes));
    row.and_then(|bytes| bytes.checked_mul(h))
        .and_then(|bytes| bytes.checked_add(16))
        .map(|bytes| bytes as usize)
        .ok_or_else(|| invalid("adaptive queue too large"))
}
pub(super) fn tail(
    b: &mut NativeShaderBatch,
    reset: &ShaderPipeline,
    size: [u32; 2],
    signals: Signals,
) -> Result<[Res; 2]> {
    let packet = [scratch(b, tail_bytes(size, signals)?)?, scratch(b, 24)?];
    b.record(reset, &packet)?;
    Ok(packet)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sparse_payload_covers_pairs_but_not_unmatched_pixels() {
        for (mode, bytes) in [
            (Signals::Color, 16),
            (Signals::Split, 48),
            (Signals::Coverage, 64),
            (Signals::Training, 64),
        ] {
            assert_eq!(tail_bytes([5, 3], mode).unwrap(), 16 + 4 * 15 + 6 * bytes);
            assert_eq!(tail_bytes([1, 9], mode).unwrap(), 16 + 4 * 9);
            assert!(tail_bytes([u32::MAX, 1], mode).is_err());
            assert!(tail_bytes([65536, 65536], mode).is_err());
        }
    }
}
