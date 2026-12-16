//! Automatic PTLAS uses a single heap for the two mutually exclusive
//! input/scratch layouts. Manual modes keep independent committed buffers.
use super::*;
use crate::native::runtime::ray::TopPlan;

const UAV: D3D12_RESOURCE_FLAGS = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
pub(super) const ALIGN: u64 = D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT as u64;

#[derive(Clone)]
pub(in crate::native::runtime::dx12) struct Workspace {
    pub records: ID3D12Resource,
    pub scratch: ID3D12Resource,
    heap: Option<(ID3D12Heap, u64)>,
    pub record_bytes: u64,
    pub scratch_bytes: u64,
    activate: bool,
}
impl Workspace {
    pub fn new(device: &ID3D12Device, p: &TopPlan, old: Option<&Self>) -> Result<(Self, bool)> {
        let boundary = p.records.next_multiple_of(ALIGN);
        let need = (boundary + p.scratch)
            .max(p.reserve)
            .next_multiple_of(ALIGN);
        if let Some(w) = old {
            let fits = w.record_bytes >= p.records && w.scratch_bytes >= p.scratch;
            if fits && (p.reserve == 0 || w.heap.as_ref().is_some_and(|(_, size)| *size >= need)) {
                return Ok((
                    Self {
                        activate: false,
                        ..w.clone()
                    },
                    true,
                ));
            }
            if let Some((heap, total)) = &w.heap
                && *total >= need
            {
                return Ok((Self::placed(device, heap.clone(), boundary, *total)?, true));
            }
        }
        if p.reserve != 0 {
            let desc = D3D12_HEAP_DESC {
                SizeInBytes: need,
                Properties: D3D12_HEAP_PROPERTIES {
                    Type: D3D12_HEAP_TYPE_DEFAULT,
                    CreationNodeMask: 1,
                    VisibleNodeMask: 1,
                    ..Default::default()
                },
                Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
                ..Default::default()
            };
            let mut heap = None;
            // SAFETY: size is a whole number of default buffer placement units.
            unsafe { device.CreateHeap(&raw const desc, &raw mut heap)? };
            return Ok((
                Self::placed(
                    device,
                    heap.ok_or("missing AS workspace heap")?,
                    boundary,
                    need,
                )?,
                false,
            ));
        }
        let allocate = |n| {
            buffer::create(
                device,
                usize::try_from(n)?,
                D3D12_HEAP_TYPE_DEFAULT,
                D3D12_RESOURCE_STATE_COMMON,
                UAV,
                None,
            )
        };
        let input = old.filter(|w| w.record_bytes >= p.records);
        let scratch = old.filter(|w| w.heap.is_none() && w.scratch_bytes >= p.scratch);
        let (records, record_bytes) = match input {
            Some(w) => (w.records.clone(), w.record_bytes),
            None => (allocate(p.records)?, p.records),
        };
        let (work, scratch_bytes) = match scratch {
            Some(w) => (w.scratch.clone(), w.scratch_bytes),
            None => (allocate(p.scratch)?, p.scratch),
        };
        Ok((
            Self {
                records,
                scratch: work,
                heap: input.and_then(|w| w.heap.clone()),
                record_bytes,
                scratch_bytes,
                activate: false,
            },
            scratch.is_some(),
        ))
    }

    fn placed(device: &ID3D12Device, heap: ID3D12Heap, boundary: u64, total: u64) -> Result<Self> {
        let create = |offset, bytes| -> Result<ID3D12Resource> {
            let desc = buffer::description(bytes, UAV);
            let mut resource = None;
            // SAFETY: these two adjacent ranges are aligned, disjoint and
            // entirely inside the buffer-only heap retained below.
            unsafe {
                device.CreatePlacedResource(
                    &heap,
                    offset,
                    &raw const desc,
                    D3D12_RESOURCE_STATE_COMMON,
                    None,
                    &raw mut resource,
                )?;
            }
            resource.ok_or_else(|| "missing AS workspace buffer".into())
        };
        Ok(Self {
            records: create(0, boundary)?,
            scratch: create(boundary, total - boundary)?,
            heap: Some((heap, total)),
            record_bytes: boundary,
            scratch_bytes: total - boundary,
            activate: true,
        })
    }
    pub const fn sizes(&self) -> [u64; 2] {
        // A new BLAS can outgrow the heap while sparse TLAS edits still
        // depend on the old records. Account for the retained tail too.
        let records = match &self.heap {
            Some((_, n)) if *n < self.record_bytes + self.scratch_bytes => *n,
            _ => self.record_bytes,
        };
        [records, self.scratch_bytes]
    }
    pub fn activate(&self, list: &ID3D12GraphicsCommandList) {
        if !self.activate {
            return;
        }
        // SAFETY: newly placed views are activated before any upload or
        // compute. Previous views remain alive until their fence retires.
        unsafe {
            list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER {
                Type: D3D12_RESOURCE_BARRIER_TYPE_ALIASING,
                ..Default::default()
            }]);
        }
    }
}
