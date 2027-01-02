//! A logical device owns the native address space. Submitted frames retain
//! only the native allocation, never the owning adapter or its queue.
use super::adapter::Adapter;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(in crate::native) mod cluster;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(in crate::native) mod opacity;
#[cfg(feature = "dx12")]
pub(in crate::native) mod organization;
pub(in crate::native) mod partition;
use std::{cell::Cell, rc::Rc};
pub(in crate::native) struct Placement {
    pub index: usize,
    pub mesh: usize,
    pub mask: u8,
    /// None is opaque. Zero is a valid masked placement with no inline UV data.
    pub opacity_corners: Option<u32>,
}
/// Each row holds 256 positions and normals, optionally with tangents.
/// Raster, BLAS construction and ray hits share the same vertex layout.
#[derive(Clone)]
pub(in crate::native) struct PoseInput {
    pub source: Rc<super::pose::Storage>,
    /// Follows pose updates even when the geometry slot survives a refit.
    pub bounds: Rc<Cell<Option<[glam::Vec3; 2]>>>,
    pub version: u64,
    /// A dormant cut can lag behind the shared vertex stream. Its BLAS
    /// must catch up on activation even if the producer has since stopped.
    pub pending_refit: bool,
    /// Refit age of a physical group head. Independent of the TLAS clock.
    pub refit_age: Option<u32>,
    pub size: [u32; 2],
}
impl PoseInput {
    pub const fn stride(&self) -> u32 {
        self.size[0] / 256 * 16
    }
    pub fn changed(&self) -> bool {
        self.version != self.source.version.get()
    }
}
// A shared cut needs two identities. All cuts of a source can reproject
// the same pose, but only one exact page can reuse a bottom-level build.
// The lease lives on the page so both resources have one eviction policy.
#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[derive(Default)]
pub(in crate::native) struct Lod {
    pub origin: Rc<()>,
    // Multiple pages packed into one rigid cut always change together.
    // A separately streamed page or a pose never has this property.
    pub packed: bool,
    page: Option<std::cell::RefCell<Option<Lease>>>,
}
#[cfg(any(feature = "dx12", feature = "vulkan"))]
struct Lease {
    clustered: bool,
    ready: Rc<Cell<bool>>,
    bottom: Rc<Bottom>,
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
impl Lod {
    pub fn rigid_cut(&self, pages: usize) -> Rc<Self> {
        Rc::new(Self {
            origin: Rc::clone(&self.origin),
            packed: pages > 1,
            page: Some(std::cell::RefCell::default()),
        })
    }
    pub fn cached(&self, clustered: bool) -> Option<Rc<Bottom>> {
        let item = self.page.as_ref()?.borrow();
        let lease = item.as_ref()?;
        (lease.clustered == clustered && lease.ready.get()).then(|| Rc::clone(&lease.bottom))
    }
    pub fn publish(&self, clustered: bool, ready: &Rc<Cell<bool>>, bottom: &Rc<Bottom>) {
        if let Some(page) = &self.page {
            *page.borrow_mut() = Some(Lease {
                clustered,
                ready: Rc::clone(ready),
                bottom: Rc::clone(bottom),
            });
        }
    }
    pub fn release_clustered(&self) {
        if let Some(page) = &self.page {
            page.borrow_mut().take_if(|lease| lease.clustered);
        }
    }
    pub fn bytes(&self) -> u64 {
        self.page
            .as_ref()
            .map_or(0, |p| p.borrow().as_ref().map_or(0, |l| l.bottom.bytes))
    }
}
/// Shared indexed raster buffers. The first 12 bytes of either vertex layout
/// are object-space position. CLAS gathers indexed positions on the GPU.
#[derive(Clone)]
pub(in crate::native) struct MeshInput {
    pub local_bounds: [glam::Vec3; 2],
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub emitter_bounds: Option<Rc<[[glam::Vec3; 2]]>>,
    #[cfg(feature = "dx12")]
    pub closed_box_faces: Option<[u16; 6]>,
    /// Micromaps belong to the BLAS, including rigid geometry without a pose.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub cutout: Option<opacity::Cutout>,
    pub geometry: Rc<super::graphics::Geometry>,
    pub stride: u32,
    pub vertices: u32,
    pub indices: u32,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub primitive_id: super::graphics::PrimitiveId,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub cluster_width: u32,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub clas_pool: Rc<super::residency::Budget>,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub ray_partition: Option<Rc<cluster::Partition>>,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub lod: Option<Rc<Lod>>,
    pub clustered: bool,
    pub previous: Option<usize>,
    pub cached: Option<Rc<Bottom>>,
    pub pose: Option<PoseInput>,
    pub refresh: bool,

    pub compact: Option<u64>,
}
impl MeshInput {
    pub fn vertex_stride(&self) -> u32 {
        self.pose.as_ref().map_or(self.stride, PoseInput::stride)
    }
    // Negative selects the pose buffer. The low byte always retains the
    // bind stride for UVs and colors. Bit 8 marks a 48-byte tangent pose.
    pub fn layout(&self) -> f32 {
        if let Some(pose) = &self.pose {
            debug_assert!(self.stride < 256);
            -((self.stride | (u32::from(pose.stride() == 48) << 8)) as f32)
        } else {
            self.stride as f32
        }
    }
    pub fn identity(
        &self,
    ) -> (
        *const super::graphics::Geometry,
        *const super::pose::Storage,
    ) {
        (
            Rc::as_ptr(&self.geometry),
            self.pose
                .as_ref()
                .map_or(std::ptr::null(), |p| Rc::as_ptr(&p.source)),
        )
    }
}
/// Adjacent mesh slots become geometries of one bottom level. Material,
/// motion and instance indices remain logical, only the TLAS is packed.
pub(in crate::native) struct PoseGroups {
    /// Number of geometries at a head, one at a singleton, zero at a member.
    pub widths: Box<[usize]>,
    /// The same physical record for every member of an instance.
    pub records: Box<[u32]>,
    pub count: usize,
}

pub(in crate::native) struct Build {
    #[cfg(feature = "dx12")]
    pub organization: Option<Rc<organization::Layout>>,
    pub groups: Option<Rc<PoseGroups>>,
    pub reuse: Option<Acceleration>,
    pub(in crate::native) partition: Option<Rc<partition::Groups>>,
    pub meshes: Vec<MeshInput>,
    /// Sorted writes into the resident TLAS descriptor array.
    pub instances: Vec<Placement>,
    pub resident: bool,
    pub rebuild_meshes: bool,
    pub count: usize,
    pub refit: bool,
}
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(super) struct Refits {
    pub top: bool,
    uniform: bool,
    per_mesh: Box<[bool]>,
}
#[cfg(any(feature = "dx12", feature = "vulkan"))]
impl Refits {
    pub(super) fn mesh(&self, slot: usize) -> bool {
        self.per_mesh.get(slot).copied().unwrap_or(self.uniform)
    }

    #[cfg(feature = "dx12")]
    pub(super) fn batch_updates(&self) -> bool {
        self.uniform || !self.per_mesh.is_empty()
    }
}
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(super) struct PoseBuffer {
    pub vertices: Rc<super::buffer::State>,
    pub upload: bool,
}

impl Build {
    /// A single stream can feed several physical BLASes and index cuts.
    /// The first dirty consumer owns the transfer. A direct producer has
    /// already filled this allocation and still needs the normal BLAS refit.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) fn pose_buffers(
        &self,
        mut allocate: impl FnMut(&PoseInput) -> super::Result<super::buffer::Allocation>,
    ) -> super::Result<Vec<Option<PoseBuffer>>> {
        let mut uploads = rustc_hash::FxHashSet::default();
        self.meshes
            .iter()
            .map(|m| {
                let Some(p) = &m.pose else { return Ok(None) };
                let vertices = p.source.acquire(|| allocate(p))?;
                let upload = (m.previous.is_none() || m.refresh)
                    && !p.source.direct()
                    && uploads.insert(Rc::as_ptr(&p.source));
                Ok(Some(PoseBuffer { vertices, upload }))
            })
            .collect()
    }

    pub(in crate::native) fn width(&self, slot: usize) -> usize {
        self.groups.as_ref().map_or(1, |g| g.widths[slot])
    }

    pub(in crate::native) fn native_count(&self) -> usize {
        #[cfg(feature = "dx12")]
        if let Some(layout) = &self.organization {
            return layout.count();
        }
        self.groups.as_ref().map_or(self.count, |g| g.count)
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) fn refits(&self) -> Refits {
        Refits {
            top: self.refit,
            uniform: self.refit && !self.rebuild_meshes,
            per_mesh: if self.reuse.is_some()
                && (self.groups.is_some()
                    || self
                        .meshes
                        .iter()
                        .any(|m| m.pose.as_ref().is_some_and(|p| p.refit_age.is_some())))
            {
                (0..self.meshes.len()).map(|i| self.refit_mesh(i)).collect()
            } else {
                Box::default()
            },
        }
    }

    pub(in crate::native) fn refit_mesh(&self, slot: usize) -> bool {
        if self.reuse.is_some()
            && let Some(age) = self.meshes[slot].pose.as_ref().and_then(|p| p.refit_age)
        {
            return age > 0;
        }
        self.refit && !self.rebuild_meshes
    }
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
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    _reservation: super::residency::Reservation,
    pub bytes: u64,
    /// Maximum of build and update scratch for this immutable geometry layout.
    /// Compaction destinations and clusters have separate build plans.
    pub scratch: u64,
    pub compact_size: Cell<Option<u64>>,
    // Posed CLAS retain their own packed positions, independent of which
    // other meshes changed or were evicted from the scene this frame.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(in crate::native) animation: Option<Box<cluster::Resident>>,
}
impl Bottom {
    pub(super) fn new(handle: NativeBottom, bytes: u64, scratch: u64) -> Rc<Self> {
        Rc::new(Self {
            handle,
            bytes,
            scratch,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            animation: None,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            _reservation: super::residency::Reservation::default(),
            compact_size: Cell::new(None),
        })
    }
}
#[derive(Clone)]
pub(crate) struct Acceleration {
    pub(in crate::native) groups: Option<Rc<PoseGroups>>,
    pub native: Rc<Native>,
    pub(in crate::native) assignment: Option<super::buffer::Buffer>,
    pub(in crate::native) regroup: bool,
    pub(in crate::native) partition: Option<Rc<partition::Groups>>,
    pub meshes: usize,
    pub built: Rc<Cell<bool>>,
    pub count: usize,
    pub adapter: Adapter,
}
impl Acceleration {
    pub(in crate::native) fn organized(&self) -> bool {
        #[cfg(feature = "dx12")]
        return self.native.organized_records().is_some();
        #[cfg(not(feature = "dx12"))]
        false
    }

    pub(in crate::native) fn owns_mesh(&self, mesh: usize) -> bool {
        #[cfg(feature = "dx12")]
        return self.native.owns_mesh(mesh);
        #[cfg(not(feature = "dx12"))]
        {
            let _ = mesh;
            false
        }
    }
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(super) struct RefitScratch {
    capacity: u64,
    alignment: u64,
    end: u64,
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
impl RefitScratch {
    pub(super) const fn new(capacity: u64, alignment: u64) -> Self {
        Self {
            capacity,
            alignment,
            end: 0,
        }
    }

    /// Offsets are relative to the aligned workspace base. A zero starts
    /// a new batch. The caller orders the preceding writes before reuse.
    pub(super) fn reserve(&mut self, bytes: u64) -> u64 {
        assert!(bytes <= self.capacity);
        if bytes == 0 {
            self.end = 0;
            return 0;
        }
        let offset = self
            .end
            .checked_next_multiple_of(self.alignment)
            .filter(|&at| at <= self.capacity - bytes)
            .unwrap_or(0);
        self.end = offset + bytes;
        offset
    }
}

#[cfg(all(test, any(feature = "dx12", feature = "vulkan")))]
#[test]
fn refit_scratch_packs_disjoint_ranges_and_wraps_only_at_a_barrier() {
    let mut pool = RefitScratch::new(960, 256);
    let offsets = [960, 1, 257, 192, 128, 832].map(|bytes| pool.reserve(bytes));
    assert_eq!(offsets, [0, 0, 256, 768, 0, 0]);
    // A driver may return an unaligned size or request no scratch at all.
    let mut pool = RefitScratch::new(129, 64);
    assert_eq!(
        [0, 1, 63, 1, 1].map(|n| pool.reserve(n)),
        [0, 0, 64, 128, 0]
    );
    let mut huge = RefitScratch::new(u64::MAX, 256);
    assert_eq!(huge.reserve(u64::MAX), 0);
    assert_eq!(huge.reserve(1), 0);
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(super) struct TopPlan {
    pub top: u64,
    pub records: u64,
    pub scratch: u64,
}
/// The transform is already in the scene table. Only submit changed IDs,
/// traversal flags, and a device address. The GPU writes native descriptors.
#[cfg(any(feature = "dx12", feature = "vulkan"))]
impl Build {
    // Native top-level storage is reused only within the selected layout.
    pub(super) fn reusable_top(&self) -> Option<&Native> {
        #[cfg(feature = "dx12")]
        if let Some(old) = &self.reuse
            && (self.organization.is_some() != old.organized()
                || old
                    .native
                    .organized_records()
                    .is_some_and(|r| r.len() != self.native_count()))
        {
            return None;
        }
        self.reuse
            .as_ref()
            .filter(|a| a.count == self.count && a.partition.is_some() == self.partition.is_some())
            .map(|a| &*a.native)
    }
    /// The ordinary descriptor format and build flags are fixed. A previous
    /// sizing result stays valid across motion updates at equal capacity.
    pub(super) fn standard_sizes(&self, query: impl FnOnce() -> [u64; 2]) -> [u64; 2] {
        if self.partition.is_some() {
            return [0; 2];
        }
        self.reusable_top()
            .map(|s| s.standard)
            .filter(|s| s[0] != 0)
            .unwrap_or_else(query)
    }
    /// Allocate for one layout, sharing scratch with bottom-level builds.
    pub(super) fn top_plan(
        &self,
        standard: [u64; 2],
        partitioned: Option<[u64; 2]>,
        bottom_scratch: u64,
    ) -> TopPlan {
        let ([top, scratch], records) = match partitioned {
            Some(sizes) => (sizes, 32 + self.writes() as u64 * 104),
            None => (standard, self.native_count() as u64 * 64),
        };
        TopPlan {
            top,
            records,
            scratch: scratch.max(bottom_scratch),
        }
    }
    const fn writes(&self) -> usize {
        if self.resident {
            self.count
        } else {
            self.instances.len()
        }
    }
    pub(super) fn metadata(
        &self,
        has_map: impl Fn(usize) -> bool,
        mut address: impl FnMut(usize) -> u64,
    ) -> Vec<[u32; 4]> {
        self.instances
            .iter()
            .filter_map(|p| {
                let binding = if let Some(g) = &self.groups {
                    // Grouped builds are opaque and have no spare records.
                    if p.mask == 0 || g.widths[p.mesh] == 0 {
                        return None;
                    }
                    debug_assert!(p.opacity_corners.is_none());
                    g.records[p.index] + 1
                } else {
                    p.opacity_corners.map_or(0, |uv| {
                        // Only these charts prove the complete alpha test. Extended
                        // vertices may multiply alpha again. Keep the corner code
                        // for rays that explicitly request non-opaque candidates.
                        let mesh = &self.meshes[p.mesh];
                        let mapped = mesh.stride == 32
                            && matches!(mesh.cutout, Some(opacity::Cutout::Indexed(_)))
                            && has_map(p.mesh);
                        (1 << 31) | (u32::from(mapped) << 30) | uv
                    })
                };
                let va = address(p.mesh);
                Some([
                    p.index as u32 | (u32::from(p.mask) << 24),
                    binding,
                    va as u32,
                    (va >> 32) as u32,
                ])
            })
            .collect()
    }
}
#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[test]
fn fixed_layout_only_reserves_its_own_records_and_shared_blas_scratch() {
    let build = Build {
        #[cfg(feature = "dx12")]
        organization: None,
        groups: None,
        count: 100,
        resident: true,
        rebuild_meshes: false,
        refit: false,
        instances: vec![],
        meshes: vec![],
        reuse: None,
        partition: None,
    };
    let p = build.top_plan([20000, 8192], Some([16000, 512]), 1024);
    assert_eq!((p.top, p.records, p.scratch), (16000, 10432, 1024));
    let q = build.top_plan([20000, 8192], None, 1024);
    assert_eq!((q.top, q.records, q.scratch), (20000, 6400, 8192));
}
#[test]
fn every_mesh_needs_three_bindings() {
    assert!(!fits_mesh_table(2, 4));
    assert!(fits_mesh_table(2, 6));
}

pub(super) const fn fits_mesh_table(meshes: usize, bindings: u32) -> bool {
    meshes <= bindings as usize / 3
}
