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
    pub resident: bool,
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
    pub(in crate::native) assignment: Option<super::buffer::Buffer>,
    pub(in crate::native) regroup: bool,
    pub(in crate::native) partition: Option<Rc<partition::Groups>>,
    pub meshes: usize,
    pub built: Rc<Cell<bool>>,
    pub count: usize,
    pub adapter: Adapter,
}

/// The transform is already in the scene table. Only submit changed IDs,
/// traversal flags, and a device address. The GPU writes native descriptors.
#[cfg(any(feature = "dx12", feature = "vulkan"))]
impl Build {
    pub(super) const fn writes(&self) -> usize {
        if self.resident {
            self.count
        } else {
            self.instances.len()
        }
    }
    pub(super) fn metadata(&self, mut address: impl FnMut(usize) -> u64) -> Vec<[u32; 4]> {
        self.instances
            .iter()
            .map(|p| {
                let va = address(p.mesh);

                [
                    p.index as u32 | (u32::from(p.mask) << 24),
                    u32::from(p.non_opaque) << 31,
                    va as u32,
                    (va >> 32) as u32,
                ]
            })
            .collect()
    }
}
#[test]
fn every_mesh_needs_three_bindings() {
    assert!(!fits_mesh_table(2, 4));
    assert!(fits_mesh_table(2, 6));
}

pub(super) const fn fits_mesh_table(meshes: usize, bindings: u32) -> bool {
    meshes <= bindings as usize / 3
}
