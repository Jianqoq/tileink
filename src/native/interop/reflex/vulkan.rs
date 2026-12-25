//! `VK_NV_low_latency2` for application-owned swapchains.
use super::{Marker, Mode, Reflex};
use ash::vk;

pub(super) struct Driver {
    api: ash::nv::low_latency2::Device,
    device: ash::Device,
    swapchain: vk::SwapchainKHR,
    wake: vk::Semaphore,
}

impl Reflex {
    /// Attach to a freshly created, low-latency-capable swapchain.
    /// # Safety
    /// Device and swapchain must be live children of this instance until
    /// the controller is dropped. The host must enable `VK_NV_low_latency2`,
    /// timeline semaphores, `KHR_present_id` and `latencyModeEnable` on this
    /// swapchain. Use this controller on the presentation thread and drop
    /// it before replacing the swapchain.
    /// # Errors
    /// Returns an error if the timeline semaphore cannot be allocated.
    pub unsafe fn vulkan(
        instance: &ash::Instance,
        device: &ash::Device,
        swapchain: vk::SwapchainKHR,
    ) -> Result<Self, vk::Result> {
        let mut ty =
            vk::SemaphoreTypeCreateInfo::default().semaphore_type(vk::SemaphoreType::TIMELINE);
        // SAFETY: The caller guarantees timeline support and device lifetime.
        let wake = unsafe {
            device.create_semaphore(&vk::SemaphoreCreateInfo::default().push_next(&mut ty), None)?
        };
        Ok(Self::new(Driver {
            api: ash::nv::low_latency2::Device::new(instance, device),
            device: device.clone(),
            swapchain,
            wake,
        }))
    }
}
impl Driver {
    pub(super) fn set(&self, mode: Mode) -> Result<(), String> {
        let info = vk::LatencySleepModeInfoNV::default()
            .low_latency_mode(mode != Mode::Off)
            .low_latency_boost(mode == Mode::Boost);
        // SAFETY: This controller is scoped to a latency-enabled swapchain.
        unsafe { self.api.set_latency_sleep_mode(self.swapchain, Some(&info)) }
            .map_err(|e| format!("vkSetLatencySleepModeNV returned {e}"))
    }
    pub(super) fn sleep(&self, frame: u64) -> Result<(), String> {
        let info = vk::LatencySleepInfoNV::default()
            .signal_semaphore(self.wake)
            .value(frame);
        // SAFETY: This timeline is private and each signal value strictly
        // increases. Wait for the driver's wakeup before sampling input.
        unsafe {
            self.api
                .latency_sleep(self.swapchain, &info)
                .map_err(|e| format!("vkLatencySleepNV returned {e}"))?;
            self.device
                .wait_semaphores(
                    &vk::SemaphoreWaitInfo::default()
                        .semaphores(&[self.wake])
                        .values(&[frame]),
                    u64::MAX,
                )
                .map_err(|e| format!("Reflex timeline wait failed ({e})"))
        }
    }
    #[allow(
        clippy::unnecessary_wraps,
        reason = "NVAPI reports marker failures through the same backend contract"
    )]
    pub(super) fn mark(&self, frame: u64, marker: Marker) -> Result<(), String> {
        let event = vk::SetLatencyMarkerInfoNV::default()
            .present_id(frame)
            .marker(vk::LatencyMarkerNV::from_raw(marker as i32));
        // SAFETY: All markers belong to this live swapchain and the same frame.
        unsafe {
            self.api.set_latency_marker(self.swapchain, &event);
        }
        Ok(())
    }
}
impl Drop for Driver {
    fn drop(&mut self) {
        // SAFETY: Each successful sleep waits synchronously. The caller
        // retains the parent logical device until this destructor returns.
        unsafe {
            self.device.destroy_semaphore(self.wake, None);
        }
    }
}
