//! Packed scratch layouts. Per-level occupancy is bounded independently.
//! All byte addressing in the shaders is unsigned 32-bit. Reject the
//! allocation before rounding or multiplying can wrap.
use super::{Cascades, Result, invalid};

pub(super) const MAX_LEVELS: usize = 6;
const SENSOR_BYTES: u32 = 16 * MAX_LEVELS as u32;
const SLOT: u64 = 16;
const BIN: u64 = 32;
pub(super) const ROW: u32 = 256;

#[derive(Default, Clone, Copy)]
pub(super) struct Grid {
    /// Capacity, directional count, data byte offset, hash table byte offset.
    pub levels: [[u32; 4]; MAX_LEVELS],
    /// Frame grid size, index buffer size, octahedral map base, ray tickets base.
    pub extent: [u32; 4],
    pub tile: [u32; 4],
}

fn narrow(size: u64, limit: u32) -> Result<u32> {
    u32::try_from(size)
        .ok()
        .filter(|&n| n <= limit)
        .ok_or_else(|| invalid("hybrid scratch exceeds the addressable range"))
}
fn layout(c: Cascades, limit: u32) -> Result<u32> {
    let mut bytes = 0u64;
    for i in 0..c.levels {
        let fan = 4u64.pow(i);
        bytes +=
            (u64::from(c.capacity) / fan).max(1) * (SLOT + BIN * fan * u64::from(c.directions));
    }
    narrow(bytes.next_multiple_of(4096), limit)
}

// Both per-pixel queues have room even for a full-screen sheet. Optional
// correspondence records contain separate hit, geometry and radiance state.
pub(super) fn work_layout(size: [u32; 2], enable: bool, limit: u32) -> Result<(u32, u32)> {
    let count = narrow(u64::from(size[0]) * u64::from(size[1]), limit)?;
    let bare = narrow(16 + u64::from(SENSOR_BYTES) + 8 * u64::from(count), limit)?;
    let room = ((limit - bare) / 80).min(count / 5).min(1 << 17);
    let slots = if enable && count >= 16 && room > 0 {
        1 << room.ilog2()
    } else {
        0
    };
    Ok((bare + 80 * slots, slots))
}
impl Grid {
    pub fn for_view(c: Cascades, size: [u32; 2]) -> Result<Self> {
        if c.levels == 0 {
            return Ok(Self::default());
        }
        let bytes = layout(c, u32::MAX)?;
        let mut grid = Self::default();
        let (tickets, _) = work_layout(size, false, u32::MAX)?;
        let mut hash = tickets;
        let mut position = 0;
        for i in 0..c.levels {
            let fan = 4u32.pow(i);
            let capacity = (c.capacity / fan).max(1);
            let dirs = c.directions * fan;
            grid.levels[i as usize] = [capacity, dirs, position, hash];
            position += capacity * (16 + 32 * dirs);
            // Four hash buckets per physical slot. Key and indirection
            // are separate so only occupied probes need angular storage.
            hash += capacity * 4 * 16;
        }
        let map = hash.next_multiple_of(16);
        let index_bytes = narrow(
            (u64::from(map) + u64::from(c.capacity) * (64 * 16 + 48)).next_multiple_of(4096),
            u32::MAX,
        )?;
        grid.extent = [bytes, index_bytes, map, 16 + SENSOR_BYTES];
        // Exact 2:1 cylindrical grid for the authors' 32 directions.
        // A rectangular grid also handles prime test counts without dropping a direction.
        let height = (1..=c.directions)
            .filter(|n| c.directions.is_multiple_of(*n))
            .min_by_key(|n| (c.directions / n).abs_diff(2 * n))
            .unwrap_or(1);
        grid.tile = [c.directions / height, height, c.levels, c.capacity];
        Ok(grid)
    }
    pub fn dispatch_size(items: u32) -> [u32; 2] {
        [ROW, items.div_ceil(ROW).max(1)]
    }
    pub fn clear(self) -> [u32; 2] {
        Self::dispatch_size(self.extent[0].max(self.extent[1]) / 16)
    }
    pub fn probes(self, i: u32) -> [u32; 2] {
        Self::dispatch_size(self.levels[i as usize][0])
    }
    pub fn cones(self, i: u32) -> [u32; 2] {
        let [n, d, ..] = self.levels[i as usize];
        Self::dispatch_size(n * (if i > 0 { d / 4 } else { d }))
    }
    pub fn octahedra(self) -> [u32; 2] {
        Self::dispatch_size(self.tile[3] * 64)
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
