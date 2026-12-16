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
    /// Eligible GPU streams can change layout after motion feedback. Reserve
    /// shared capacity on stream entry, never a second resident structure.
    pub switchable: bool,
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

#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(super) struct TopPlan {
    pub top: u64,
    pub records: u64,
    pub scratch: u64,
    pub reserve: u64,
}
/// The transform is already in the scene table. Only submit changed IDs,
/// traversal flags, and a device address. The GPU writes native descriptors.
#[cfg(any(feature = "dx12", feature = "vulkan"))]
impl Build {
    /// A reused allocation does not imply that an update is legal. A layout
    /// change always emits all records and uses a null build source.
    pub(super) fn reusable_top(&self) -> Option<&Native> {
        self.reuse
            .as_ref()
            .filter(|a| {
                a.count == self.count
                    && (a.partition.is_some() == self.partition.is_some()
                        || (self.switchable && !self.refit))
            })
            .map(|a| &*a.native)
    }
    /// The ordinary descriptor format and build flags are fixed. A previous
    /// sizing result stays valid across motion updates at equal capacity.
    pub(super) fn standard_sizes(&self, query: impl FnOnce() -> [u64; 2]) -> [u64; 2] {
        if self.partition.is_some() && !self.switchable {
            return [0; 2];
        }
        self.reusable_top()
            .map(|s| s.standard)
            .filter(|s| s[0] != 0)
            .unwrap_or_else(query)
    }
    /// Size mutually exclusive layouts together. PTLAS needs more input,
    /// conventional TLAS can need more scratch. Only the active pair lives
    /// in this range and both regions are rewritten after every switch.
    pub(super) fn top_plan(
        &self,
        standard: [u64; 2],
        partitioned: Option<[u64; 2]>,
        bottom_scratch: u64,
        alignment: u64,
    ) -> TopPlan {
        let slots = self.count as u64;
        let records = slots * 64;
        let scratch = standard[1].max(bottom_scratch);
        let Some([bytes, work]) = partitioned else {
            return TopPlan {
                top: standard[0],
                records,
                scratch,
                reserve: 0,
            };
        };
        let mut plan = TopPlan {
            top: bytes,
            records: 32 + self.writes() as u64 * 104,
            scratch: work.max(bottom_scratch),
            reserve: 0,
        };
        if self.switchable {
            if !self.refit {
                plan.top = plan.top.max(standard[0]);
            }
            // Input and scratch are adjacent. The boundary may move, never
            // the slot count. Do not multiply spare BLAS space per layout.
            plan.reserve = (records.next_multiple_of(alignment) + scratch)
                .max((32 + slots * 104).next_multiple_of(alignment) + plan.scratch);
        }
        plan
    }
    const fn writes(&self) -> usize {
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
#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[test]
fn shared_top_reserves_the_larger_pair_and_keeps_blas_scratch() {
    let mut build = Build {
        count: 100,
        resident: true,
        switchable: true,
        refit: false,
        instances: vec![],
        meshes: vec![],
        reuse: None,
        partition: None,
    };
    let p = build.top_plan([20000, 8192], Some([16000, 512]), 1024, 256);
    assert_eq!(
        (p.top, p.records, p.scratch, p.reserve),
        (20000, 10432, 1024, 6400 + 8192)
    );
    let q = build.top_plan([1000, 128], Some([16000, 512]), 16384, 256);
    assert_eq!((q.top, q.scratch, q.reserve), (16000, 16384, 10496 + 16384));
    build.switchable = false;
    let m = build.top_plan([20000, 8192], Some([16000, 512]), 0, 256);
    assert_eq!(
        (m.top, m.records, m.scratch, m.reserve),
        (16000, 10432, 512, 0)
    );
}
#[test]
fn every_mesh_needs_three_bindings() {
    assert!(!fits_mesh_table(2, 4));
    assert!(fits_mesh_table(2, 6));
}

pub(super) const fn fits_mesh_table(meshes: usize, bindings: u32) -> bool {
    meshes <= bindings as usize / 3
}
