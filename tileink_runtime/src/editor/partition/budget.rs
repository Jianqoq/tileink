//! A portable admission budget for streamed resources. Charge uncompressed
//! texture fallback, two mip chains, all LODs and deformation buffers. Driver
//! heaps, transient uploads and the always-live root have separate lifetimes.
use crate::asset::Model;
use bevy_ecs::prelude::Resource;
#[derive(Resource, Debug, Clone, Copy)]
pub struct StreamBudget {
    pub limit_bytes: u64,
    pub(super) used: u64,
}
impl Default for StreamBudget {
    fn default() -> Self {
        Self {
            limit_bytes: 512 << 20,
            used: 0,
        }
    }
}
impl StreamBudget {
    pub fn used_bytes(&self) -> u64 {
        self.used
    }
}
pub(super) fn estimate(m: &Model) -> u64 {
    let mut bytes = 65536u64;
    for p in &m.primitives {
        let base = 88 * p.vertices.len() as u64 + 4 * p.indices.len() as u64;
        bytes += if let Some(bind) = &p.bind {
            base + 384 * p.vertices.len() as u64
                + 48 * bind.morph_targets().map_or(0, |t| t.len()) as u64
        } else {
            3 * base
        };
    }
    for img in &m.images {
        let [mut w, mut h] = img.size();
        bytes += 4 * u64::from(w) * u64::from(h);
        while w > 1 || h > 1 {
            w = (w / 2).max(1);
            h = (h / 2).max(1);
            bytes += 8 * u64::from(w) * u64::from(h);
        }
    }
    bytes.next_multiple_of(65536)
}
