//! NVIDIA's shipping D3D12 PTLAS interface. Only the system driver is
//! loaded, once per process. Capabilities are queried per logical device.
use super::*;
use crate::native::runtime::ray::partition::{Groups, command};
use libloading::os::windows::Library;
use std::{ffi::c_void, sync::OnceLock};
type Ptr = *mut c_void;
type Caps = unsafe extern "C" fn(Ptr, u32, *mut u32, usize) -> i32;
type Sizes = unsafe extern "C" fn(Ptr, *const Prebuild) -> i32;
type Run = unsafe extern "C" fn(Ptr, *const Params) -> i32;
struct Api {
    _module: Library,
    caps: Caps,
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
const fn version<T>() -> u32 {
    (1 << 16) | size_of::<T>() as u32
}
fn api() -> Option<&'static Api> {
    static DRIVER: OnceLock<Option<Api>> = OnceLock::new();
    DRIVER
        .get_or_init(|| {
            // SAFETY: LOAD_LIBRARY_SEARCH_SYSTEM32 excludes the application and current
            // directories. Entry points and signatures correspond to nvapi_interface.h
            // and the V1 PTLAS structures in nvapi.h. The library outlives all calls.
            unsafe {
                let module = Library::load_with_flags("nvapi64.dll", 0x800).ok()?;
                let query = *module
                    .get::<unsafe extern "C" fn(u32) -> Ptr>(b"nvapi_QueryInterface\0")
                    .ok()?;
                let lookup = |id| std::ptr::NonNull::new(query(id)).map(std::ptr::NonNull::as_ptr);
                let init =
                    std::mem::transmute::<Ptr, unsafe extern "C" fn() -> i32>(lookup(0x0150_e828)?);
                let caps = std::mem::transmute::<Ptr, Caps>(lookup(0x85a6_c2a0)?);
                let sizes = std::mem::transmute::<Ptr, Sizes>(lookup(0xcdfd_c5f2)?);
                let run = std::mem::transmute::<Ptr, Run>(lookup(0x7cfc_6fc3)?);
                (init() == 0).then_some(Api {
                    _module: module,
                    caps,
                    sizes,
                    run,
                })
            }
        })
        .as_ref()
}
impl Dx12 {
    pub(in crate::native::runtime) fn partition_limit(&self) -> u32 {
        let Some(api) = api() else { return 0 };
        let mut caps = 0;
        // SAFETY: capability type 4 is a single 32-bit PTLAS flags word.
        let status = unsafe { (api.caps)(self.gpu.device.as_raw(), 4, &raw mut caps, 4) };
        if status == 0 && caps & 1 != 0 {
            1 << 24
        } else {
            0
        }
    }
}
pub(super) fn sizes(device: &ID3D12Device5, g: &Groups) -> Result<[u64; 2]> {
    let api = api().ok_or("NVAPI PTLAS unavailable")?;
    let inputs = g.inputs(1);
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
    _records: ID3D12Resource,
    header: ID3D12Resource,
    update: bool,
}
pub(super) fn address(r: &ID3D12Resource) -> u64 {
    // SAFETY: every caller holds a live buffer resource.
    unsafe { r.GetGPUVirtualAddress() }
}
impl Ops {
    pub(super) fn new(
        g: &Groups,
        b: &Build,
        bottom: &[Rc<Bottom>],
        upload: impl Fn(&[u8]) -> Result<ID3D12Resource>,
    ) -> Result<Self> {
        let writes = g.writes(b, |m| address(&bottom[m].handle));
        let records = upload(bytemuck::cast_slice(&writes))?;
        let header = upload(bytemuck::bytes_of(&command(
            address(&records),
            b.instances.len(),
        )))?;
        Ok(Self {
            inputs: g.inputs(1),
            _records: records,
            header,
            update: g.updating(b),
        })
    }
    pub(super) fn record(&self, list: &ID3D12GraphicsCommandList4, s: &Storage) -> Result<()> {
        let api = api().ok_or("missing NVAPI PTLAS")?;
        let dst = address(&s.top);
        let count = address(&self.header);
        let desc = Desc {
            inputs: self.inputs,
            src: if self.update { dst } else { 0 },
            dst,
            scratch: address(&s.scratch),
            count,
            ops: count + 8,
        };
        let args = Params {
            version: version::<Params>(),
            desc: &raw const desc,
        };
        // SAFETY: the queue serializes in-place updates. The frame owns both
        // upload buffers, scratch, destination and referenced BLAS until retirement.
        let result = unsafe { (api.run)(list.as_raw(), &raw const args) };
        if result != 0 {
            return Err(format!("NVAPI PTLAS recording failed ({result})").into());
        }
        Ok(())
    }
}
