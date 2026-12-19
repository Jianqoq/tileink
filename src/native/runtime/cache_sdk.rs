//! Optional SDK runtime for the indirect field. Commands have a separate
//! end-of-submit hook because NRC queues work after the graphics submission.
use super::{Device, Result};
use std::{ffi::c_void, ptr::NonNull};
type Create = unsafe extern "C" fn(&Device, u32, u32, u32, f32, u32, u32) -> *mut c_void;
type Record = unsafe extern "C" fn(*mut c_void, usize, *const u64, u32, *const f32) -> bool;
type End = unsafe extern "C" fn(*mut c_void) -> bool;
type Destroy = unsafe extern "C" fn(*mut c_void);
struct Api {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    _library: libloading::Library,
    create: Create,
    record: Record,
    end: End,
    destroy: Destroy,
}
#[cfg(any(feature = "dx12", feature = "vulkan"))]
fn load() -> Option<Api> {
    let path = std::path::PathBuf::from(std::env::var_os("TILEINK_CACHE")?);
    if !path.is_absolute() || !path.is_file() {
        return None;
    }
    // SAFETY: application-selected bridge, ABI checked before using functions.
    unsafe {
        let lib = libloading::Library::new(&path).ok()?;
        let version = lib
            .get::<unsafe extern "C" fn() -> u32>(b"tileink_cache_version")
            .ok()?;
        if version() != 2 {
            return None;
        }
        Some(Api {
            create: *lib.get(b"tileink_cache_create").ok()?,
            record: *lib.get(b"tileink_cache_record").ok()?,
            end: *lib.get(b"tileink_cache_end").ok()?,
            destroy: *lib.get(b"tileink_cache_destroy").ok()?,
            _library: lib,
        })
    }
}
pub(super) struct Cache {
    api: &'static Api,
    handle: NonNull<c_void>,
}
impl Cache {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) fn new(
        ctx: &crate::NativeContext,
        size: [u32; 2],
        neural: bool,
        extent: f32,
        training: [u32; 2],
    ) -> Option<Self> {
        #[cfg(feature = "vulkan")]
        if !ctx.adapter.cache_extensions() {
            return None;
        }
        static API: std::sync::OnceLock<Option<Api>> = std::sync::OnceLock::new();
        let api = API.get_or_init(load).as_ref()?;
        let device = ctx.adapter.reconstruction_device()?;
        // SAFETY: opaque handle borrows the same device as all bound textures.
        let handle = NonNull::new(unsafe {
            (api.create)(
                &device,
                size[0],
                size[1],
                u32::from(neural),
                extent,
                training[0],
                training[1],
            )
        })?;
        Some(Self { api, handle })
    }
    #[cfg(not(any(feature = "dx12", feature = "vulkan")))]
    pub(super) fn new(
        _: &crate::NativeContext,
        _: [u32; 2],
        _: bool,
        _: f32,
        _: [u32; 2],
    ) -> Option<Self> {
        None
    }
    pub(super) fn record(
        &self,
        command: usize,
        images: &[u64],
        index: u32,
        eye: [f32; 3],
    ) -> Result<()> {
        // SAFETY: validated visibility, split atlas and output are retained
        // by the batch. Vulkan also supplies the corresponding image views.
        if unsafe {
            (self.api.record)(
                self.handle.as_ptr(),
                command,
                images.as_ptr(),
                index,
                eye.as_ptr(),
            )
        } {
            Ok(())
        } else {
            Err("cache recording failed".into())
        }
    }
    pub(super) fn end(&self) -> Result<()> {
        // SAFETY: called exactly once after submitting this cache update.
        if unsafe { (self.api.end)(self.handle.as_ptr()) } {
            Ok(())
        } else {
            Err("cache submission failed".into())
        }
    }
}
impl Drop for Cache {
    fn drop(&mut self) {
        // SAFETY: all queue leases have retired.
        unsafe { (self.api.destroy)(self.handle.as_ptr()) }
    }
}
