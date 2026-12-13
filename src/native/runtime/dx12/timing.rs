//! Explicit GPU timestamp queries. Only the 16-byte counter pair is mapped.
use super::{Dx12, Result, buffer};
use std::time::Duration;
use windows::Win32::Graphics::Direct3D12::*;

pub(crate) struct Timer {
    heap: ID3D12QueryHeap,
    output: ID3D12Resource,
    frequency: u64,
}
impl Dx12 {
    pub(crate) const fn timestamps_supported(&self) -> bool {
        self.gpu.frequency != 0
    }
    pub(crate) fn timer(&self) -> Result<Timer> {
        if !self.timestamps_supported() {
            return Err("DX12 timestamps unavailable".into());
        }
        let desc = D3D12_QUERY_HEAP_DESC {
            Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP,
            Count: 2,
            NodeMask: 0,
        };
        let mut heap = None;
        // SAFETY: A private pair is allocated per measured submission.
        unsafe {
            self.gpu
                .device
                .CreateQueryHeap(&raw const desc, &raw mut heap)?;
        }
        Ok(Timer {
            heap: heap.ok_or("timestamp heap unavailable")?,
            output: buffer::create(
                &self.gpu.device,
                16,
                D3D12_HEAP_TYPE_READBACK,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_FLAG_NONE,
                None,
            )?,
            frequency: self.gpu.frequency,
        })
    }
}
impl Timer {
    pub(super) fn begin(&self, list: &ID3D12GraphicsCommandList) {
        // SAFETY: The frame retains both slots until queue completion.
        unsafe {
            list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, 0);
        }
    }
    pub(super) fn end(&self, list: &ID3D12GraphicsCommandList) {
        // SAFETY: Both timestamp slots have been written before resolving into the dedicated buffer.
        unsafe {
            list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, 1);
            list.ResolveQueryData(
                &self.heap,
                D3D12_QUERY_TYPE_TIMESTAMP,
                0,
                2,
                &self.output,
                0,
            );
        }
    }
    pub(crate) fn elapsed(&self) -> Result<Duration> {
        let bytes = buffer::read(&self.output, 16)?;
        let start = u64::from_le_bytes(bytes[..8].try_into()?);
        let end = u64::from_le_bytes(bytes[8..].try_into()?);
        Ok(Duration::from_secs_f64(
            end.wrapping_sub(start) as f64 / self.frequency as f64,
        ))
    }
}
