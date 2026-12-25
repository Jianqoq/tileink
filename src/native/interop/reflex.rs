//! NVIDIA Reflex for single-queue window hosts.
//!
//! Sleep once before polling input, then mark simulation, rendering and
//! presentation with the same frame ID.
//! No frame limiter or extra GPU submissions are added by the renderer.
#[cfg(feature = "dx12")]
mod dx12;
#[cfg(feature = "dx12")]
use dx12::Driver;
#[cfg(feature = "vulkan")]
mod vulkan;
#[cfg(feature = "vulkan")]
use vulkan::Driver;

/// Pacing is opt-in. Boost additionally asks the driver to favor latency
/// over idle power consumption.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Off,
    On,
    Boost,
}

/// Both NVAPI and `VK_NV_low_latency2` assign these IDs to the same events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Marker {
    SimulationStart = 0,
    SimulationEnd = 1,
    RenderStart = 2,
    RenderEnd = 3,
    PresentStart = 4,
    PresentEnd = 5,
    Input = 6,
}

/// One live controller per presentation device (DX12) or swapchain (Vulkan).
/// The host must serialize its calls with rendering and presentation.
pub struct Reflex {
    driver: Driver,
    mode: Mode,
    sequence: u64,
}

impl Reflex {
    const fn new(driver: Driver) -> Self {
        Self {
            driver,
            mode: Mode::Off,
            sequence: 0,
        }
    }

    /// Change modes only at a frame boundary. Begin just before polling input.
    /// On success in an active mode, the next marker should be `SimulationStart`.
    /// # Errors
    /// Returns the native failure if pacing cannot be configured or completed.
    pub fn begin_frame(&mut self, mode: Mode) -> Result<(), String> {
        if self.mode != mode {
            self.driver.set(mode)?;
            self.mode = mode;
        }
        if mode != Mode::Off {
            self.sequence = self
                .sequence
                .checked_add(1)
                .ok_or("Reflex frame ID exhausted")?;
            self.driver.sleep(self.sequence)?;
        }
        Ok(())
    }

    /// Current active ID, also suitable for Vulkan presentation with `KHR_present_id`.
    #[must_use]
    pub const fn frame_id(&self) -> Option<u64> {
        match self.mode {
            Mode::Off => None,
            Mode::On | Mode::Boost => Some(self.sequence),
        }
    }

    /// Record one boundary of the current frame. Disabled mode is a no-op.
    /// # Errors
    /// Returns a driver error if the marker was rejected.
    pub fn mark(&self, marker: Marker) -> Result<(), String> {
        if let Some(id) = self.frame_id() {
            self.driver.mark(id, marker)?;
        }
        Ok(())
    }
}

impl Drop for Reflex {
    fn drop(&mut self) {
        if self.mode != Mode::Off {
            let _ = self.driver.set(Mode::Off);
        }
    }
}
