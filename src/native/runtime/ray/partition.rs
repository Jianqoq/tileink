//! Stable hit IDs and spatially coherent PTLAS partitions. The native backends
//! use the same indirect `WRITE_INSTANCE` wire format. A new layout is created
//! only for a full build. Updates keep the assignment of each instance slot.
use super::Build;
use std::rc::Rc;

pub(in crate::native) struct Groups {
    pub slots: u32,
    pub size: u32,
    pub count: u32,
}
impl Groups {
    pub const fn new(slots: usize, size: u32) -> Self {
        Self {
            slots: slots as u32,
            size,
            count: (slots as u32).div_ceil(size),
        }
    }
    pub(in crate::native::runtime) fn updating(&self, data: &Build) -> bool {
        data.reuse
            .as_ref()
            .and_then(|a| a.partition.as_deref())
            .is_some_and(|g| std::ptr::eq(g, self))
    }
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
        [flags, self.slots, self.size, self.count, 0]
    }
}
/// One indirect operation, preceded by its count and alignment padding.
pub(in crate::native::runtime) fn command(addr: u64, count: usize, compact: bool) -> [u32; 8] {
    [
        u32::from(!compact),
        0,
        0,
        if compact { 0 } else { count as u32 },
        addr as u32,
        (addr >> 32) as u32,
        104,
        0,
    ]
}
