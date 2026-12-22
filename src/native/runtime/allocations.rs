//! Optional accounting of native allocations, including memory sitting in pools.
//! Creation is confined to the adapter thread. A destruction notification
//! may arrive on a driver thread, so leases only weakly reference shared data.
use super::adapter::Adapter;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    sync::{Arc, Mutex, Weak},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum AllocationKind {
    Buffer,
    Texture,
    Attachment,
    Acceleration,
    Upload,
    Readback,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct NativeAllocation {
    /// Unique for this tracking interval. Reusing a pooled allocation preserves the ID.
    pub id: u64,
    pub kind: AllocationKind,
    pub local: bool,
    /// Native aligned requirement, not the logical shader payload.
    pub bytes: u64,
    /// Image width, height and layers. Zero for buffers.
    pub extent: [u32; 3],
    /// Offset and capacity of each logical buffer inside one native allocation.
    pub buffers: Vec<(u64, u64)>,
}

#[derive(Debug, serde::Serialize)]
pub struct AllocationSnapshot {
    pub live: Vec<NativeAllocation>,
    pub local_bytes: u64,
    pub peak_local_bytes: u64,
    pub created: u64,
    pub untracked: u64,
}

#[derive(Default)]
struct Book {
    live: BTreeMap<u64, NativeAllocation>,
    bytes: u64,
    peak: u64,
    created: u64,
    untracked: u64,
}
type Shared = Mutex<Book>;
thread_local! {
    static TRACKERS:RefCell<BTreeMap<u64,Weak<Shared>>>=const{RefCell::new(BTreeMap::new())};
}

/// Tracks new native allocations for this device and thread.
///
/// Excludes prior allocations, imports, driver metadata and opaque SDK heaps.
/// Dropping the last handle stops collection.
#[derive(Clone)]
pub struct NativeAllocationTracker {
    _owner: Adapter,
    book: Arc<Shared>,
}
impl NativeAllocationTracker {
    pub(super) fn new(owner: Adapter, key: u64) -> Self {
        let book = TRACKERS.with_borrow_mut(|map| {
            map.retain(|_, b| b.strong_count() > 0);
            if let Some(book) = map.get(&key).and_then(Weak::upgrade) {
                return book;
            }
            let book = Arc::default();
            map.insert(key, Arc::downgrade(&book));
            book
        });
        Self {
            _owner: owner,
            book,
        }
    }
    #[must_use]
    pub fn snapshot(&self) -> AllocationSnapshot {
        let b = self
            .book
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        AllocationSnapshot {
            live: b.live.values().cloned().collect(),
            local_bytes: b.bytes,
            peak_local_bytes: b.peak,
            created: b.created,
            untracked: b.untracked,
        }
    }
}

#[derive(Debug)]
pub(super) struct Lease {
    book: Weak<Shared>,
    id: u64,
}
impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(book) = self.book.upgrade() {
            let mut b = book
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(a) = b.live.remove(&self.id)
                && a.local
            {
                b.bytes -= a.bytes;
            }
        }
    }
}
fn observe(key: u64, make: impl FnOnce() -> NativeAllocation) -> Option<Lease> {
    let book = TRACKERS.with_borrow(|m| m.get(&key).and_then(Weak::upgrade))?;
    let mut record = make();
    let mut b = book
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    b.created += 1;
    let id = b.created;
    record.id = id;
    if record.local {
        b.bytes += record.bytes;
        b.peak = b.peak.max(b.bytes);
    }
    b.live.insert(id, record);
    drop(b);
    Some(Lease {
        book: Arc::downgrade(&book),
        id,
    })
}
#[cfg(feature = "vulkan")]
pub(super) fn vk(
    device: &ash::Device,
    bytes: u64,
    kind: AllocationKind,
    local: bool,
    extent: [u32; 3],
    offsets: &[u64],
    sizes: &[u64],
) -> Option<Lease> {
    use ash::vk::Handle;
    observe(device.handle().as_raw(), || NativeAllocation {
        id: 0,
        kind,
        bytes,
        local,
        extent,
        buffers: offsets.iter().copied().zip(sizes.iter().copied()).collect(),
    })
}

#[cfg(feature = "dx12")]
pub(super) fn dx(
    device: &windows::Win32::Graphics::Direct3D12::ID3D12Device,
    resource: &windows::Win32::Graphics::Direct3D12::ID3D12Resource,
    desc: &windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_DESC,
    heap_type: windows::Win32::Graphics::Direct3D12::D3D12_HEAP_TYPE,
    kind: AllocationKind,
) {
    use windows::{
        Win32::Graphics::{
            Direct3D::ID3DDestructionNotifier, Direct3D12::D3D12_RESOURCE_DIMENSION_BUFFER,
        },
        core::Interface,
    };
    let Some(lease) = observe(device.as_raw() as u64, || {
        // SAFETY: The descriptor is the one just accepted for this committed resource.
        let bytes =
            unsafe { device.GetResourceAllocationInfo(0, std::slice::from_ref(desc)) }.SizeInBytes;
        let (extent, buffers) = if desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER {
            ([0; 3], vec![(0, desc.Width)])
        } else {
            (
                [
                    desc.Width as u32,
                    desc.Height,
                    u32::from(desc.DepthOrArraySize),
                ],
                Vec::new(),
            )
        };
        NativeAllocation {
            id: 0,
            kind,
            bytes,
            local: {
                use windows::Win32::Graphics::Direct3D12::{
                    D3D12_HEAP_TYPE_DEFAULT, D3D12_MEMORY_POOL_L0,
                };
                // SAFETY: node zero belongs to this live device. UMA shares L0.
                let heap = unsafe { device.GetCustomHeapProperties(0, D3D12_HEAP_TYPE_DEFAULT) };
                dx_local(heap_type, heap.MemoryPoolPreference == D3D12_MEMORY_POOL_L0)
            },
            extent,
            buffers,
        }
    }) else {
        return;
    };
    unsafe extern "system" fn release(data: *mut std::ffi::c_void) {
        // SAFETY: Registration transfers exactly one Box to the final COM release.
        unsafe {
            drop(Box::from_raw(data.cast::<Lease>()));
        }
    }
    let data = Box::into_raw(Box::new(lease));
    // SAFETY: Our resource reference outlives registration. No callback is
    // installed on failure, in which case ownership remains here.
    let result = resource
        .cast::<ID3DDestructionNotifier>()
        .and_then(|notify| unsafe {
            notify.RegisterDestructionCallback(Some(release), data.cast())
        });
    if result.is_err() {
        // SAFETY: Registration failed. Reclaim the unique Box immediately.
        let lease = unsafe { Box::from_raw(data) };
        if let Some(book) = lease.book.upgrade() {
            book.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .untracked += 1;
        }
    }
}

#[cfg(all(test, feature = "dx12"))]
#[test]
fn unified_memory_places_host_heaps_on_the_local_segment() {
    use windows::Win32::Graphics::Direct3D12::*;
    for heap in [D3D12_HEAP_TYPE_UPLOAD, D3D12_HEAP_TYPE_READBACK] {
        assert!(dx_local(heap, true));
        assert!(!dx_local(heap, false));
    }
    assert!(dx_local(D3D12_HEAP_TYPE_DEFAULT, false));
    assert!(dx_local(D3D12_HEAP_TYPE_GPU_UPLOAD, false));
}

#[cfg(feature = "dx12")]
const fn dx_local(
    heap: windows::Win32::Graphics::Direct3D12::D3D12_HEAP_TYPE,
    unified: bool,
) -> bool {
    use windows::Win32::Graphics::Direct3D12::{D3D12_HEAP_TYPE_READBACK, D3D12_HEAP_TYPE_UPLOAD};
    unified || !matches!(heap, D3D12_HEAP_TYPE_UPLOAD | D3D12_HEAP_TYPE_READBACK)
}
