//! NVIDIA's shipping D3D12 PTLAS interface. Only the system driver is
//! loaded, once per process. Capabilities are queried per logical device.
use super::nvapi::{self, lookup, version};
use super::*;
use crate::native::runtime::ray::partition::Groups;
use std::{ffi::c_void, sync::OnceLock};
type Ptr = *mut c_void;
type Sizes = unsafe extern "C" fn(Ptr, *const Prebuild) -> i32;
type Run = unsafe extern "C" fn(Ptr, *const Params) -> i32;
struct Api {
    sizes: Sizes,
    run: Run,
}
#[repr(C)]
struct Prebuild {
    version: u32,
    inputs: *const [u32; 5],
    sizes: *mut [u64; 2],
}
#[repr(C)]
struct Params {
    version: u32,
    desc: *const Desc,
}
#[repr(C)]
struct Desc {
    inputs: [u32; 5],
    src: u64,
    dst: u64,
    scratch: u64,
    count: u64,
    ops: u64,
}
fn api() -> Option<&'static Api> {
    static DRIVER: OnceLock<Option<Api>> = OnceLock::new();
    DRIVER
        .get_or_init(|| {
            // SAFETY: nvapi_interface.h IDs and V1 PTLAS signatures in nvapi.h.
            unsafe {
                Some(Api {
                    sizes: std::mem::transmute::<Ptr, Sizes>(lookup(0xcdfd_c5f2)?),
                    run: std::mem::transmute::<Ptr, Run>(lookup(0x7cfc_6fc3)?),
                })
            }
        })
        .as_ref()
}
impl Dx12 {
    pub(in crate::native::runtime) fn partition_limit(&self) -> u32 {
        if api().is_some() && nvapi::supports(self.gpu.device.as_raw(), 4) {
            1 << 24
        } else {
            0
        }
    }
}
// NVAPI uses its own flag values, distinct from the DXR build flags.
const PREFER_FAST_BUILD: u32 = 2;
fn sizes(device: &ID3D12Device5, g: &Groups) -> Result<[u64; 2]> {
    let api = api().ok_or("NVAPI PTLAS unavailable")?;
    let inputs = g.inputs(PREFER_FAST_BUILD);
    let mut sizes = [0u64; 2];
    let args = Prebuild {
        version: version::<Prebuild>(),
        inputs: &raw const inputs,
        sizes: &raw mut sizes,
    };
    // SAFETY: ID3D12Device5 is live and V1 descriptors remain valid through this synchronous call.
    let result = unsafe { (api.sizes)(device.as_raw(), &raw const args) };
    if result != 0 || sizes[0] == 0 {
        return Err(format!("NVAPI PTLAS prebuild failed ({result})").into());
    }
    Ok(sizes)
}
pub(super) struct Ops {
    inputs: [u32; 5],
    pub(super) sizes: [u64; 2],
    update: bool,
}
pub(super) fn address(r: &ID3D12Resource) -> u64 {
    // SAFETY: every caller holds a live buffer resource.
    unsafe { r.GetGPUVirtualAddress() }
}
impl Ops {
    pub(super) fn new(
        device: &ID3D12Device5,
        g: &Groups,
        b: &Build,
        old: Option<&Self>,
    ) -> Result<Self> {
        let inputs = g.inputs(PREFER_FAST_BUILD);
        let sizes = match old.filter(|o| o.inputs == inputs) {
            Some(prev) => prev.sizes,
            None => sizes(device, g)?,
        };
        Ok(Self {
            inputs,
            sizes,
            update: g.updating(b),
        })
    }
    pub(super) fn record(&self, list: &ID3D12GraphicsCommandList4, s: &Storage) -> Result<()> {
        let api = api().ok_or("missing NVAPI PTLAS")?;
        let dst = address(&s.top);
        let count = address(&s.work.records);
        let desc = Desc {
            inputs: self.inputs,
            src: if self.update { dst } else { 0 },
            dst,
            scratch: address(&s.work.scratch),
            count,
            ops: count + 8,
        };
        let args = Params {
            version: version::<Params>(),
            desc: &raw const desc,
        };
        // SAFETY: the queue serializes in-place updates. The frame owns both
        // command and record storage, scratch, destination and referenced BLAS.
        let result = unsafe { (api.run)(list.as_raw(), &raw const args) };
        if result != 0 {
            return Err(format!("NVAPI PTLAS recording failed ({result})").into());
        }
        Ok(())
    }
}
