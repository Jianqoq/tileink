use super::{Result, Vulkan};
use ash::vk;
use std::time::Duration;

pub(crate) struct Timer {
    device: ash::Device,
    pool: vk::QueryPool,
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
        let info = vk::QueryPoolCreateInfo::default()
            .query_type(vk::QueryType::TIMESTAMP)
            .query_count(2);
        // SAFETY: The selected queue exposes timestamp bits. One pool per measured submission.
        let pool = unsafe { self.device.create_query_pool(&info, None)? };
        Ok(Timer {
            device: self.device.clone(),
            pool,
            mask: u64::MAX >> (64 - bits),
            period: self.properties.limits.timestamp_period,
        })
    }
}
impl Timer {
    pub(super) fn begin(&self, cmd: vk::CommandBuffer) {
        // SAFETY: The pool belongs exclusively to this frame.
        unsafe {
            self.device.cmd_reset_query_pool(cmd, self.pool, 0, 2);
            self.device
                .cmd_write_timestamp(cmd, vk::PipelineStageFlags::TOP_OF_PIPE, self.pool, 0);
        }
    }
    pub(super) fn end(&self, cmd: vk::CommandBuffer) {
        // SAFETY: Slot one was reset before recording.
        unsafe {
            self.device.cmd_write_timestamp(
                cmd,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                self.pool,
                1,
            );
        }
    }
    pub(crate) fn elapsed(&self) -> Result<Duration> {
        let mut data = [0u64; 2];
        // SAFETY: The caller has completed the submission fence. Only timestamps are copied.
        unsafe {
            self.device.get_query_pool_results(
                self.pool,
                0,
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
        // SAFETY: The frame and receipt retain the pool through submission.
        unsafe {
            self.device.destroy_query_pool(self.pool, None);
        }
    }
}
