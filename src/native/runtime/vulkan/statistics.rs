//! The device cache owns pools. Captures retain weak leases until both
//! queue retirement and receipt release, just like timestamps.
use super::{Result, Vulkan};
use ash::vk;
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

struct Pool {
    device: ash::Device,
    handle: vk::QueryPool,
    capacity: u32,
}
impl Drop for Pool {
    fn drop(&mut self) {
        // SAFETY: the frame cache is destroyed before the device after completion.
        unsafe {
            self.device.destroy_query_pool(self.handle, None);
        }
    }
}
#[derive(Default)]
pub(super) struct Pools(RefCell<Vec<Rc<Pool>>>);
pub(in crate::native::runtime) struct Counters(Weak<Pool>);
impl Vulkan {
    pub(in crate::native::runtime) fn counters(&self, count: u32) -> Result<Option<Counters>> {
        if !self.enabled.statistics {
            return Ok(None);
        }
        let mut pools = self.frame_cache.statistics.0.borrow_mut();
        let mut keep = true;
        pools.retain(|p| {
            Rc::weak_count(p) > 0 || (p.capacity >= count && std::mem::take(&mut keep))
        });
        if let Some(pool) = pools.iter().find(|p| Rc::weak_count(p) == 0) {
            return Ok(Some(Counters(Rc::downgrade(pool))));
        }
        let info = vk::QueryPoolCreateInfo::default()
            .query_type(vk::QueryType::PIPELINE_STATISTICS)
            .pipeline_statistics(vk::QueryPipelineStatisticFlags::COMPUTE_SHADER_INVOCATIONS)
            .query_count(count);
        // SAFETY: pipelineStatisticsQuery was explicitly enabled at device creation.
        let handle = unsafe { self.device.create_query_pool(&info, None)? };
        let pool = Rc::new(Pool {
            device: self.device.clone(),
            handle,
            capacity: count,
        });
        let lease = Rc::downgrade(&pool);
        pools.push(pool);
        Ok(Some(Counters(lease)))
    }
}
impl Counters {
    pub(in crate::native::runtime) fn begin(&self, cmd: vk::CommandBuffer, i: u32) {
        if let Some(p) = self.0.upgrade() {
            // SAFETY: exclusive lease. No other command in this capture uses this slot.
            unsafe {
                p.device.cmd_reset_query_pool(cmd, p.handle, i, 1);
                p.device
                    .cmd_begin_query(cmd, p.handle, i, vk::QueryControlFlags::empty());
            }
        }
    }
    pub(in crate::native::runtime) fn end(&self, cmd: vk::CommandBuffer, i: u32) {
        if let Some(p) = self.0.upgrade() {
            // SAFETY: every active dispatch already began its query in this command buffer.
            unsafe {
                p.device.cmd_end_query(cmd, p.handle, i);
            }
        }
    }
    pub(in crate::native::runtime) fn read(&self, i: u32) -> Result<u64> {
        let p = self.0.upgrade().ok_or("released statistics pool")?;
        let mut value = [0u64];
        // SAFETY: receipt completion guarantees the single requested counter is ready.
        unsafe {
            p.device.get_query_pool_results(
                p.handle,
                i,
                &mut value,
                vk::QueryResultFlags::TYPE_64,
            )?;
        }
        Ok(value[0])
    }
}
