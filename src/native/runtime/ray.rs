//! A logical device owns the native address space. Submitted frames retain
//! only the native allocation, never the owning adapter or its queue.
use super::adapter::Adapter;
use std::{cell::Cell, rc::Rc};
pub(in crate::native) struct Placement {
    pub mesh: usize,
    pub transform: [[f32; 4]; 3],
}
impl Placement {
    /// DXR and Vulkan both use row-major affine 3×4, a 24-bit user
    /// index with an 8-bit visibility mask, a zero SBT word, and a GPU VA.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) fn packed(&self, index: usize, address: u64) -> [u32; 16] {
        let mut words = [0u32; 16];
        words[..12].copy_from_slice(bytemuck::cast_slice(&self.transform));
        words[12] = index as u32 | 0xff00_0000;
        words[14] = address as u32;
        words[15] = (address >> 32) as u32;
        words
    }
}
pub(in crate::native) struct Build {
    // Only accepted immutable geometry with identical ordered mesh IDs may
    // supply BLAS references. Native storage retains no adapter or receipt.
    pub reuse: Option<Acceleration>,
    /// Non-empty for GPU poses. Static slots keep their previous BLAS on refit.
    pub posed: Vec<Option<super::buffer::Buffer>>,
    pub vertices: Vec<[f32; 3]>,
    pub meshes: Vec<std::ops::Range<u32>>,
    pub instances: Vec<Placement>,
}
#[cfg(feature = "dx12")]
pub(in crate::native) type Native = super::dx12::ray::Storage;
#[cfg(feature = "vulkan")]
pub(in crate::native) type Native = super::vulkan::ray::Storage;
#[cfg(feature = "metal")]
pub(in crate::native) type Native = super::metal::ray::Storage;
#[derive(Clone)]
pub(crate) struct Acceleration {
    pub native: Rc<Native>,
    pub meshes: usize,
    pub built: Rc<Cell<bool>>,
    pub adapter: Adapter,
}
