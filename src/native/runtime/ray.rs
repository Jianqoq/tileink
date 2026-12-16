//! A logical device owns the native address space. Submitted frames retain
//! only the native allocation, never the owning adapter or its queue.
use super::adapter::Adapter;
pub(in crate::native) mod partition;
use std::{cell::Cell, rc::Rc};
pub(in crate::native) struct Placement {
    pub index: usize,
    pub mesh: usize,
    pub mask: u8,
    pub non_opaque: bool,
    pub transform: [[f32; 4]; 3],
}
impl Placement {
    /// DXR and Vulkan both use row-major affine 3×4, a 24-bit user
    /// index with an 8-bit visibility mask, a 24-bit SBT offset and 8 flag bits, and a GPU VA.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) fn packed(&self, address: u64) -> [u32; 16] {
        let mut words = [0u32; 16];
        words[..12].copy_from_slice(bytemuck::cast_slice(&self.transform));
        words[12] = self.index as u32 | (u32::from(self.mask) << 24);
        words[13] = u32::from(self.non_opaque) << 27;
        words[14] = address as u32;
        words[15] = (address >> 32) as u32;
        words
    }
}
/// Each deformed vertex occupies three float4 texels: position, normal,
/// tangent. The same posed stream is consumed by the raster vertex stage.
#[derive(Clone)]
pub(in crate::native) struct PoseInput {
    pub image: Rc<super::texture::State>,
    pub version: u64,
    pub rows: u32,
}
impl PoseInput {
    pub fn changed(&self) -> bool {
        self.version != self.image.content_version.get()
    }
}
/// Shared indexed raster buffers. The first 12 bytes of either vertex layout
/// are object-space position. No triangle expansion or host readback.
#[derive(Clone)]
pub(in crate::native) struct MeshInput {
    pub geometry: Rc<super::graphics::Geometry>,
    pub stride: u32,
    pub vertices: u32,
    pub indices: u32,
    pub previous: Option<usize>,
    pub cached: Option<Rc<Bottom>>,
    pub pose: Option<PoseInput>,
    pub refresh: bool,

    pub compact: Option<u64>,
}
impl MeshInput {
    pub fn layout(&self) -> f32 {
        if self.pose.is_some() {
            -(self.stride as f32)
        } else {
            self.stride as f32
        }
    }
    pub fn identity(
        &self,
    ) -> (
        *const super::graphics::Geometry,
        *const super::texture::State,
    ) {
        (
            Rc::as_ptr(&self.geometry),
            self.pose
                .as_ref()
                .map_or(std::ptr::null(), |p| Rc::as_ptr(&p.image)),
        )
    }
}
pub(in crate::native) struct Build {
    pub reuse: Option<Acceleration>,
    pub(in crate::native) partition: Option<Rc<partition::Groups>>,
    pub meshes: Vec<MeshInput>,
    /// Sorted writes into the resident TLAS descriptor array.
    pub instances: Vec<Placement>,
    pub count: usize,
    pub refit: bool,
}
#[cfg(feature = "dx12")]
pub(in crate::native) type Native = super::dx12::ray::Storage;
#[cfg(feature = "vulkan")]
pub(in crate::native) type Native = super::vulkan::ray::Storage;
#[cfg(feature = "metal")]
pub(in crate::native) type Native = ();
#[cfg(feature = "dx12")]
type NativeBottom = windows::Win32::Graphics::Direct3D12::ID3D12Resource;
#[cfg(feature = "vulkan")]
type NativeBottom = super::vulkan::ray::Level;
#[cfg(feature = "metal")]
type NativeBottom = ();

/// Static allocations may outlive the TLAS that first built them. They never
/// hold a queue owner. Size feedback arrives only after fence retirement.
pub(in crate::native) struct Bottom {
    pub handle: NativeBottom,
    pub bytes: u64,
    pub compact_size: Cell<Option<u64>>,
}
impl Bottom {
    pub(super) fn new(handle: NativeBottom, bytes: u64) -> Rc<Self> {
        Rc::new(Self {
            handle,
            bytes,
            compact_size: Cell::new(None),
        })
    }
}
#[derive(Clone)]
pub(crate) struct Acceleration {
    pub native: Rc<Native>,
    pub(in crate::native) partition: Option<Rc<partition::Groups>>,
    pub meshes: usize,
    pub built: Rc<Cell<bool>>,
    pub count: usize,
    pub adapter: Adapter,
}

/// Consecutive changed placements need only one buffer copy.
#[cfg(any(feature = "vulkan", feature = "dx12"))]
pub(super) fn ranges(instances: &[Placement]) -> Vec<[u64; 3]> {
    let mut spans: Vec<[u64; 3]> = Vec::new();
    for (src, p) in instances.iter().enumerate() {
        let dst = 64 * p.index as u64;
        if let Some(last) = spans.last_mut()
            && last[1] + last[2] == dst
        {
            last[2] += 64;
        } else {
            spans.push([64 * src as u64, dst, 64]);
        }
    }
    spans
}
