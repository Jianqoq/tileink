//! DIRECT queues support the pipeline statistics query. One readback
//! allocation holds every dispatch of a capture, including indirect grids.
use super::{Dx12, Result, buffer};
use windows::Win32::Graphics::Direct3D12::*;
const STRIDE: usize = size_of::<D3D12_QUERY_DATA_PIPELINE_STATISTICS>();
const FIELD: usize = std::mem::offset_of!(D3D12_QUERY_DATA_PIPELINE_STATISTICS, CSInvocations);
const KIND: D3D12_QUERY_TYPE = D3D12_QUERY_TYPE_PIPELINE_STATISTICS;

pub(in crate::native::runtime) struct Counters {
    heap: ID3D12QueryHeap,
    output: ID3D12Resource,
    bytes: usize,
    read: std::cell::OnceCell<Vec<u8>>,
}
impl Dx12 {
    pub(in crate::native::runtime) fn counters(&self, count: u32) -> Result<Counters> {
        let bytes = (count as usize)
            .checked_mul(STRIDE)
            .ok_or("statistics overflow")?;
        let desc = D3D12_QUERY_HEAP_DESC {
            Type: D3D12_QUERY_HEAP_TYPE_PIPELINE_STATISTICS,
            Count: count,
            NodeMask: 0,
        };
        let mut heap = None;
        // SAFETY: count is nonzero and all command lists use a DIRECT queue.
        unsafe {
            self.gpu
                .device
                .CreateQueryHeap(&raw const desc, &raw mut heap)?;
        }
        Ok(Counters {
            heap: heap.ok_or("statistics heap unavailable")?,
            output: buffer::create(
                &self.gpu.device,
                bytes,
                D3D12_HEAP_TYPE_READBACK,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_FLAG_NONE,
                None,
            )?,
            bytes,
            read: std::cell::OnceCell::new(),
        })
    }
}
impl Counters {
    pub(in crate::native::runtime) fn begin(&self, cmd: &ID3D12GraphicsCommandList, i: u32) {
        // SAFETY: each active dispatch uses its own slot within this capture.
        unsafe {
            cmd.BeginQuery(&self.heap, KIND, i);
        }
    }
    pub(in crate::native::runtime) fn end(&self, cmd: &ID3D12GraphicsCommandList, i: u32) {
        // SAFETY: only emitted after begin for the same dispatch.
        unsafe {
            cmd.EndQuery(&self.heap, KIND, i);
        }
    }
    pub(in crate::native::runtime) fn resolve(&self, cmd: &ID3D12GraphicsCommandList, i: u32) {
        // SAFETY: only active slots are resolved. The frame retains both COM objects.
        unsafe {
            cmd.ResolveQueryData(
                &self.heap,
                KIND,
                i,
                1,
                &self.output,
                u64::from(i) * STRIDE as u64,
            );
        }
    }
    pub(in crate::native::runtime) fn read(&self, i: u32) -> Result<u64> {
        if self.read.get().is_none() {
            let _ = self.read.set(buffer::read(&self.output, self.bytes)?);
        }
        let offset = i as usize * STRIDE + FIELD;
        let bytes = self.read.get().ok_or("pipeline statistics unavailable")?;
        Ok(u64::from_le_bytes(bytes[offset..offset + 8].try_into()?))
    }
}
