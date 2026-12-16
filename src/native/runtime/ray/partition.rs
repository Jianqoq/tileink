//! Stable hit IDs and spatially coherent PTLAS partitions. The native backends
//! use the same indirect `WRITE_INSTANCE` wire format. A new layout is created
//! only for a full build. Updates keep the assignment of each instance slot.
use super::{Build, Placement};
use std::rc::Rc;

pub(in crate::native) struct Groups {
    pub index: Vec<u32>,
    pub size: u32,
    pub count: u32,
}
impl Groups {
    pub fn new(items: &[Placement], size: u32) -> Self {
        let mut lo = glam::Vec3::splat(f32::INFINITY);
        let mut hi = -lo;
        let center = |p: &Placement| {
            glam::Vec3::new(p.transform[0][3], p.transform[1][3], p.transform[2][3])
        };
        for p in items.iter().filter(|p| p.mask != 0) {
            let x = center(p);
            lo = lo.min(x);
            hi = hi.max(x);
        }
        let scale = glam::Vec3::splat(1023.) / (hi - lo).max(glam::Vec3::splat(1e-10));
        let mut sorted = items
            .iter()
            .map(|p| {
                let v = ((center(p) - lo) * scale).as_uvec3();
                let code = if p.mask == 0 {
                    u32::MAX
                } else {
                    spread(v.x) | (spread(v.y) << 1) | (spread(v.z) << 2)
                };
                (code, p.index)
            })
            .collect::<Vec<_>>();
        sorted.sort_unstable();
        let mut index = vec![0; items.len()];
        for (rank, (_, slot)) in sorted.into_iter().enumerate() {
            index[slot] = rank as u32 / size;
        }
        Self {
            index,
            size,
            count: (items.len() as u32).div_ceil(size),
        }
    }
    pub fn touched(&self, writes: &[Placement]) -> usize {
        if writes.len() == self.index.len() {
            return self.count as usize;
        }
        if writes.len() < 2 {
            return writes.len();
        }
        let mut ids = writes
            .iter()
            .map(|p| self.index[p.index])
            .collect::<Vec<_>>();
        ids.sort_unstable();
        ids.dedup();
        ids.len()
    }
    pub(in crate::native::runtime) fn updating(&self, data: &Build) -> bool {
        data.reuse
            .as_ref()
            .and_then(|a| a.partition.as_deref())
            .is_some_and(|g| std::ptr::eq(g, self))
    }
}
const fn spread(mut x: u32) -> u32 {
    x &= 1023;
    x = (x | (x << 16)) & 0x0300_00ff;
    x = (x | (x << 8)) & 0x0300_f00f;
    x = (x | (x << 4)) & 0x030c_30c3;
    (x | (x << 2)) & 0x0924_9249
}
impl Build {
    pub fn inherit_partitions(&mut self) {
        self.partition = self
            .reuse
            .as_ref()
            .and_then(|a| a.partition.as_ref().map(Rc::clone));
    }
}
#[cfg(any(feature = "dx12", feature = "vulkan"))]
impl Groups {
    pub(in crate::native::runtime) const fn inputs(&self, flags: u32) -> [u32; 5] {
        [flags, self.index.len() as u32, self.size, self.count, 0]
    }
    pub(in crate::native::runtime) fn writes(
        &self,
        data: &Build,
        mut address: impl FnMut(usize) -> u64,
    ) -> Vec<u32> {
        let mut out = Vec::with_capacity(data.instances.len() * 26);
        for p in &data.instances {
            let va = address(p.mesh);
            out.extend_from_slice(bytemuck::cast_slice(&p.transform));
            out.extend([0; 6]); // no explicit AABB
            out.extend([
                p.index as u32,
                u32::from(p.mask),
                0,
                u32::from(p.non_opaque) << 3,
                p.index as u32,
                self.index[p.index],
                va as u32,
                (va >> 32) as u32,
            ]);
        }
        out
    }
}
/// One indirect operation, preceded by its count and alignment padding.
pub(in crate::native::runtime) const fn command(addr: u64, count: usize) -> [u32; 8] {
    [
        1,
        0,
        0,
        count as u32,
        addr as u32,
        (addr >> 32) as u32,
        104,
        0,
    ]
}
