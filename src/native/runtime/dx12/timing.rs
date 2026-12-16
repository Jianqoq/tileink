//! Explicit GPU timestamp queries. Only the 16-byte counter pair is mapped.
use super::{Dx12, Result, buffer};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
    time::Duration,
};
use windows::Win32::Graphics::Direct3D12::*;

// Keep a resolved pair intact until *both* the receipt and queue frame
// release it. A fence can retire before the profiler reads its timestamps.
#[derive(Clone, Default)]
pub(super) struct Pool(Rc<RefCell<Vec<Pair>>>);

#[derive(Clone)]
struct Pair {
    heap: ID3D12QueryHeap,
    output: ID3D12Resource,
}
pub(crate) struct Timer {
    pair: Pair,
    pool: Weak<RefCell<Vec<Pair>>>,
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
        let pool = &self.gpu.timers.0;
        let pair = match pool.borrow_mut().pop() {
            Some(pair) => pair,
            None => self.allocate_timestamp_pair()?,
        };
        Ok(Timer {
            pair,
            pool: Rc::downgrade(pool),
            frequency: self.gpu.frequency,
        })
    }
    fn allocate_timestamp_pair(&self) -> Result<Pair> {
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
        Ok(Pair {
            heap: heap.ok_or("timestamp heap unavailable")?,
            output: buffer::create(
                &self.gpu.device,
                16,
                D3D12_HEAP_TYPE_READBACK,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_FLAG_NONE,
                None,
            )?,
        })
    }
}
impl Drop for Timer {
    fn drop(&mut self) {
        if let Some(pool) = self.pool.upgrade() {
            let mut idle = pool.borrow_mut();
            // Bound idle COM allocations after profiling a long capture.
            if idle.len() < 64 {
                idle.push(self.pair.clone());
            }
        }
    }
}
impl Timer {
    pub(in crate::native) fn tick_info(&self) -> (f32, u32) {
        (1000. / self.frequency as f32, u32::MAX)
    }
    pub(super) fn resolve(&self, list: &ID3D12GraphicsCommandList, dst: &ID3D12Resource) {
        // SAFETY: end has closed both queries. The destination is in COPY_DEST
        // and the frame retains both resources until the queue retires.
        unsafe {
            list.ResolveQueryData(&self.pair.heap, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, dst, 0);
        }
    }
    pub(super) fn begin(&self, list: &ID3D12GraphicsCommandList) {
        // SAFETY: The frame retains both slots until queue completion.
        unsafe {
            list.EndQuery(&self.pair.heap, D3D12_QUERY_TYPE_TIMESTAMP, 0);
        }
    }
    pub(super) fn end(&self, list: &ID3D12GraphicsCommandList) {
        self.stamp_end(list);
        self.resolve_profile(list);
    }
    fn stamp_end(&self, list: &ID3D12GraphicsCommandList) {
        // SAFETY: begin wrote slot 0. Each timer exclusively owns its pair.
        unsafe {
            list.EndQuery(&self.pair.heap, D3D12_QUERY_TYPE_TIMESTAMP, 1);
        }
    }
    pub(in crate::native::runtime) fn resolve_profile(&self, list: &ID3D12GraphicsCommandList) {
        self.resolve(list, &self.pair.output);
    }
    #[allow(
        clippy::unnecessary_wraps,
        reason = "Vulkan timestamp slots can expire"
    )]
    pub(in crate::native::runtime) fn mark_start(
        &self,
        list: &ID3D12GraphicsCommandList,
    ) -> Result<()> {
        self.begin(list);
        Ok(())
    }
    #[allow(
        clippy::unnecessary_wraps,
        reason = "Vulkan timestamp slots can expire"
    )]
    pub(in crate::native::runtime) fn mark_end(
        &self,
        list: &ID3D12GraphicsCommandList,
    ) -> Result<()> {
        self.stamp_end(list);
        Ok(())
    }
    pub(crate) fn elapsed(&self) -> Result<Duration> {
        let bytes = buffer::read(&self.pair.output, 16)?;
        let start = u64::from_le_bytes(bytes[..8].try_into()?);
        let end = u64::from_le_bytes(bytes[8..].try_into()?);
        Ok(Duration::from_secs_f64(
            end.wrapping_sub(start) as f64 / self.frequency as f64,
        ))
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires explicitly pinned physical GPU; run with --ignored"]
fn timer_reuse_waits_for_both_frame_and_reader() -> Result<()> {
    use std::rc::Rc;
    if super::super::isolation::run(
        "native::runtime::dx12::timing::timer_reuse_waits_for_both_frame_and_reader",
    )? {
        return Ok(());
    }
    let mut device = Dx12::new(&std::env::var("TILEINK_NATIVE_GPU")?)?;
    let timer = Rc::new(device.timer()?);
    let heap = timer.pair.heap.clone();
    let output = timer.pair.output.clone();
    let batch = super::super::compute::ComputeBatch::new();
    assert!(batch.timer.set(Rc::clone(&timer)).is_ok());
    let ticket = device.submit_compute(&batch)?;
    drop(batch);
    let other = device.timer()?;
    assert_ne!(heap, other.pair.heap);
    assert_ne!(output, other.pair.output);
    device.readback_batch(&ticket)?;
    let late = device.timer()?;
    assert_ne!(heap, late.pair.heap);
    assert_ne!(output, late.pair.output);
    timer.elapsed()?;
    drop(timer);
    let reused = device.timer()?;
    assert_eq!(heap, reused.pair.heap);
    assert_eq!(output, reused.pair.output);

    // An abandoned reader still leaves a live queue owner.
    let batch = super::super::compute::ComputeBatch::new();
    assert!(batch.timer.set(Rc::new(reused)).is_ok());
    let ticket = device.submit_compute(&batch)?;
    drop(batch);
    let during = device.timer()?;
    assert_ne!(during.pair.heap, heap);
    device.readback_batch(&ticket)?;
    assert_eq!(device.timer()?.pair.heap, heap);
    super::assert_valid(&device.validation_queue())
}
