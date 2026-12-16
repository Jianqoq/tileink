//! Pairs of timestamps share a device query pool. A command resets only
//! its leased slots. The frame and the profiler each hold a reference until
//! their work is done, including when either one finishes much earlier.
use super::{Result, Vulkan};
use ash::vk;
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};

struct Page {
    device: ash::Device,
    handle: vk::QueryPool,
    free: Cell<u64>,
}
impl Drop for Page {
    fn drop(&mut self) {
        // SAFETY: The device cache owns the page through confirmed GPU
        // completion. Unknown submissions quarantine the cache with the device.
        unsafe {
            self.device.destroy_query_pool(self.handle, None);
        }
    }
}

#[derive(Default)]
pub(super) struct Queries(RefCell<Vec<Rc<Page>>>);

pub(crate) struct Timer {
    page: Weak<Page>,
    first: u32,
    mask: u64,
    period: f32,
}
impl Vulkan {
    pub(crate) const fn graphics_supported(&self) -> bool {
        matches!(self.graphics, super::GraphicsSupport::Forward)
    }
    pub(crate) fn timestamps_supported(&self) -> bool {
        self.families[self.family as usize].timestamp_valid_bits != 0
    }
    pub(crate) fn timer(&self) -> Result<Timer> {
        let bits = self.families[self.family as usize].timestamp_valid_bits;
        if bits == 0 {
            return Err("Vulkan queue does not support timestamps".into());
        }
        let mut pages = self.frame_cache.queries.0.borrow_mut();
        if pages.len() > 1 {
            // Release idle overflow after a long capture. The first page
            // alone covers 64 simultaneous submissions.
            let mut keep_one = true;
            pages.retain(|p| std::mem::take(&mut keep_one) || p.free.get() != u64::MAX);
        }
        let page = if let Some(page) = pages.iter().find(|p| p.free.get() != 0) {
            page
        } else {
            let info = vk::QueryPoolCreateInfo::default()
                .query_type(vk::QueryType::TIMESTAMP)
                .query_count(2 * u64::BITS);
            // SAFETY: This queue supports timestamp queries and the page
            // holds two slots per bit in its availability mask.
            let handle = unsafe { self.device.create_query_pool(&info, None)? };
            pages.push(Rc::new(Page {
                device: self.device.clone(),
                handle,
                free: Cell::new(u64::MAX),
            }));
            pages.last().ok_or("missing Vulkan timestamp page")?
        };
        let pair = page.free.get().trailing_zeros();
        page.free.set(page.free.get() & !(1u64 << pair));
        Ok(Timer {
            page: Rc::downgrade(page),
            first: pair * 2,
            mask: u64::MAX >> (64 - bits),
            period: self.properties.limits.timestamp_period,
        })
    }
}
impl Timer {
    fn page(&self) -> Result<Rc<Page>> {
        self.page
            .upgrade()
            .ok_or_else(|| "Vulkan timestamp context released".into())
    }
    pub(super) fn begin(&self, cmd: vk::CommandBuffer) -> Result<()> {
        self.start(cmd, vk::PipelineStageFlags::TOP_OF_PIPE)
    }
    pub(in crate::native::runtime) fn mark_start(&self, list: vk::CommandBuffer) -> Result<()> {
        self.start(list, vk::PipelineStageFlags::BOTTOM_OF_PIPE)
    }
    pub(in crate::native::runtime) fn mark_end(&self, list: vk::CommandBuffer) -> Result<()> {
        self.end(list)
    }
    fn start(&self, cmd: vk::CommandBuffer, stage: vk::PipelineStageFlags) -> Result<()> {
        let page = self.page()?;
        // SAFETY: Only this timer owns the pair. Other commands using
        // the same page address disjoint query indices.
        unsafe {
            page.device
                .cmd_reset_query_pool(cmd, page.handle, self.first, 2);
            page.device
                .cmd_write_timestamp(cmd, stage, page.handle, self.first);
        }
        Ok(())
    }
    pub(super) fn end(&self, cmd: vk::CommandBuffer) -> Result<()> {
        let page = self.page()?;
        // SAFETY: begin reset both slots before the measured commands.
        unsafe {
            page.device.cmd_write_timestamp(
                cmd,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                page.handle,
                self.first + 1,
            );
        }
        Ok(())
    }
    pub(in crate::native) fn tick_info(&self) -> (f32, u32) {
        (self.period * 1e-6, (self.mask >> 32) as u32)
    }
    pub(super) fn resolve(&self, cmd: vk::CommandBuffer, dst: vk::Buffer) -> Result<()> {
        let page = self.page()?;
        // SAFETY: This pair was written earlier in cmd. The frame owns both
        // resources. WAIT orders the copy on the device, without a host fence.
        unsafe {
            page.device.cmd_copy_query_pool_results(
                cmd,
                page.handle,
                self.first,
                2,
                dst,
                0,
                8,
                vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT,
            );
        }
        Ok(())
    }
    pub(crate) fn elapsed(&self) -> Result<Duration> {
        let page = self.page()?;
        let mut data = [0u64; 2];
        // SAFETY: The submission fence completed, and the reader still
        // retains this pair. Never read neighboring in-flight slots.
        unsafe {
            page.device.get_query_pool_results(
                page.handle,
                self.first,
                &mut data,
                vk::QueryResultFlags::TYPE_64,
            )?;
        }
        let ticks = data[1].wrapping_sub(data[0]) & self.mask;
        Ok(Duration::from_secs_f64(
            ticks as f64 * f64::from(self.period) * 1e-9,
        ))
    }
}
impl Drop for Timer {
    fn drop(&mut self) {
        if let Some(page) = self.page.upgrade() {
            page.free.set(page.free.get() | (1u64 << (self.first / 2)));
        }
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires explicitly pinned physical GPU; run with --ignored"]
fn query_slots_follow_reader_and_queue_lifetimes() -> Result<()> {
    use std::rc::Rc;
    if super::super::isolation::run(
        "native::runtime::vulkan::timing::query_slots_follow_reader_and_queue_lifetimes",
    )? {
        return Ok(());
    }
    let mut device = Vulkan::new(&std::env::var("TILEINK_NATIVE_GPU")?)?;
    let messages = device.validation_messages();
    let timer = Rc::new(device.timer()?);
    let first = timer.first;
    let pool = timer.page()?.handle;
    let batch = super::super::compute::ComputeBatch::new();
    assert!(batch.timer.set(Rc::clone(&timer)).is_ok());
    let ticket = device.submit_compute(&batch)?;
    drop(batch);
    let during = device.timer()?;
    assert_eq!(pool, during.page()?.handle);
    assert_ne!(first, during.first);
    device.readback_batch(&ticket)?;
    assert_ne!(first, device.timer()?.first);
    timer.elapsed()?;
    drop(timer);
    let next = device.timer()?;
    assert_eq!(next.first, first);
    let batch = super::super::compute::ComputeBatch::new();
    assert!(batch.timer.set(Rc::new(next)).is_ok());
    let ticket = device.submit_compute(&batch)?;
    drop(batch);
    assert_ne!(first, device.timer()?.first);
    device.readback_batch(&ticket)?;
    assert_eq!(first, device.timer()?.first);
    let many = std::iter::repeat_with(|| device.timer())
        .take(65)
        .collect::<Result<Vec<_>>>()?;
    assert_ne!(many[64].page()?.handle, pool);
    drop(device);
    assert!(during.elapsed().is_err());
    assert!(messages.lock().unwrap().is_empty());
    Ok(())
}
