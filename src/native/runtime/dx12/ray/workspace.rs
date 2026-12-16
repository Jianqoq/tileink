//! Reuse descriptor storage and build scratch independently within one layout.
use super::*;
use crate::native::runtime::ray::TopPlan;

const UAV: D3D12_RESOURCE_FLAGS = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;

pub(in crate::native::runtime::dx12) struct Workspace {
    pub records: ID3D12Resource,
    pub scratch: ID3D12Resource,
    pub record_bytes: u64,
    pub scratch_bytes: u64,
}
impl Workspace {
    pub fn new(device: &ID3D12Device, p: &TopPlan, old: Option<&Self>) -> Result<(Self, bool)> {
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
        let scratch = old.filter(|w| w.scratch_bytes >= p.scratch);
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
                record_bytes,
                scratch_bytes,
            },
            scratch.is_some(),
        ))
    }

    pub const fn sizes(&self) -> [u64; 2] {
        [self.record_bytes, self.scratch_bytes]
    }
}
