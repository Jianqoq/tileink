//! Single system NVAPI module. Capabilities are checked per logical device.
use libloading::os::windows::Library;
use std::{ffi::c_void, sync::OnceLock};
type Ptr = *mut c_void;
type Caps = unsafe extern "C" fn(Ptr, u32, *mut u32, usize) -> i32;
struct Driver {
    _module: Library,
    caps: Caps,
    query: unsafe extern "C" fn(u32) -> Ptr,
}
pub(in crate::native) const fn version<T>() -> u32 {
    (1 << 16) | size_of::<T>() as u32
}
fn api() -> Option<&'static Driver> {
    static DRIVER: OnceLock<Option<Driver>> = OnceLock::new();
    DRIVER
        .get_or_init(|| {
            // SAFETY: LOAD_LIBRARY_SEARCH_SYSTEM32 excludes the application and current
            // directories. Entry points and signatures correspond to nvapi_interface.h
            // and the V1 structures in nvapi.h. The library outlives all calls.
            unsafe {
                let module = Library::load_with_flags("nvapi64.dll", 0x800).ok()?;
                let query = *module
                    .get::<unsafe extern "C" fn(u32) -> Ptr>(b"nvapi_QueryInterface\0")
                    .ok()?;
                let lookup = |id| std::ptr::NonNull::new(query(id)).map(std::ptr::NonNull::as_ptr);
                let init =
                    std::mem::transmute::<Ptr, unsafe extern "C" fn() -> i32>(lookup(0x0150_e828)?);
                let caps = std::mem::transmute::<Ptr, Caps>(lookup(0x85a6_c2a0)?);
                (init() == 0).then_some(Driver {
                    _module: module,
                    caps,
                    query,
                })
            }
        })
        .as_ref()
}

pub(super) fn supports(device: Ptr, kind: u32) -> bool {
    let Some(api) = api() else { return false };
    let mut caps = 0;
    // SAFETY: kinds 3 (cluster ops) and 4 (PTLAS) return one flags word.
    let status = unsafe { (api.caps)(device, kind, &raw mut caps, 4) };
    status == 0 && caps & 1 != 0
}

pub(in crate::native) fn lookup(id: u32) -> Option<Ptr> {
    // SAFETY: The process-wide module and its query function stay loaded.
    std::ptr::NonNull::new(unsafe { (api()?.query)(id) }).map(std::ptr::NonNull::as_ptr)
}
