//! NVAPI D3D V1 calling convention. The system driver is loaded on demand.
use super::{Marker, Mode, Reflex};
use crate::native::runtime::nvapi::{lookup, version};
use std::ffi::c_void;
use windows::{Win32::Graphics::Direct3D12::ID3D12Device, core::Interface};

#[repr(C)]
struct SleepMode {
    version: u32,
    enabled: u8,
    boost: u8,
    padding: [u8; 2],
    interval_us: u32,
    use_markers: u8,
    min_queue: u8,
    reserved: [u8; 30],
}
#[repr(C)]
struct Event {
    version: u32,
    padding: u32,
    frame: u64,
    marker: u32,
    reserved: [u8; 68],
}
const _: () = assert!(size_of::<SleepMode>() == 44 && size_of::<Event>() == 88);

type Set = unsafe extern "C" fn(*mut c_void, *mut SleepMode) -> i32;
type Sleep = unsafe extern "C" fn(*mut c_void) -> i32;
type Mark = unsafe extern "C" fn(*mut c_void, *mut Event) -> i32;
pub(super) struct Driver {
    device: ID3D12Device,
    set: Set,
    sleep: Sleep,
    mark: Mark,
}

impl Reflex {
    /// Create a controller on the device used to present the frame.
    /// Returns None if the driver lacks the Reflex entry points. The first
    /// active `begin_frame` call checks support on this specific device.
    #[must_use]
    pub fn dx12(device: &ID3D12Device) -> Option<Self> {
        // SAFETY: The shared system NVAPI loader owns the module permanently.
        // IDs/signatures are SetSleepMode, Sleep and SetLatencyMarker in
        // NVIDIA nvapi_interface.h and nvapi.h (V1).
        unsafe {
            Some(Self::new(Driver {
                device: device.clone(),
                set: std::mem::transmute::<*mut c_void, Set>(lookup(0xac1c_a9e0)?),
                sleep: std::mem::transmute::<*mut c_void, Sleep>(lookup(0x852c_d1d2)?),
                mark: std::mem::transmute::<*mut c_void, Mark>(lookup(0xd998_4c05)?),
            }))
        }
    }
}

fn status(code: i32, op: &str) -> Result<(), String> {
    if code == 0 {
        Ok(())
    } else {
        Err(format!("NVAPI {op} returned {code}"))
    }
}
impl Driver {
    pub(super) fn set(&self, mode: Mode) -> Result<(), String> {
        let enabled = u8::from(mode != Mode::Off);
        let mut params = SleepMode {
            version: version::<SleepMode>(),
            enabled,
            boost: u8::from(mode == Mode::Boost),
            padding: [0; 2],
            interval_us: 0,
            use_markers: enabled,
            min_queue: 0,
            reserved: [0; 30],
        };
        // SAFETY: The retained device and versioned payload outlive the call.
        status(
            unsafe { (self.set)(self.device.as_raw(), &raw mut params) },
            "SetSleepMode",
        )
    }
    pub(super) fn sleep(&self, _frame: u64) -> Result<(), String> {
        // SAFETY: This is the same device used to set the sleep mode.
        status(unsafe { (self.sleep)(self.device.as_raw()) }, "Sleep")
    }
    pub(super) fn mark(&self, frame: u64, marker: Marker) -> Result<(), String> {
        let mut params = Event {
            version: version::<Event>(),
            padding: 0,
            frame,
            marker: marker as u32,
            reserved: [0; 68],
        };
        // SAFETY: The retained device and versioned payload outlive the call.
        status(
            unsafe { (self.mark)(self.device.as_raw(), &raw mut params) },
            "SetLatencyMarker",
        )
    }
}
