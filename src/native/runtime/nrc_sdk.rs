//! Optional SDK runtime for the indirect field. Commands have a separate
//! end-of-submit hook because NRC queues work after the graphics submission.
use super::{Device, Result};
use std::{ffi::c_void, ptr::NonNull};
type Create = unsafe extern "C" fn(&Device, u32, u32, *const f32) -> *mut c_void;
type Record = unsafe extern "C" fn(*mut c_void, usize, *const u64, u32) -> bool;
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
    let path = match std::env::var_os("TILEINK_NRC") {
        Some(value) => std::path::PathBuf::from(value),
        None => std::env::current_exe()
            .ok()?
            .parent()?
            .join(libloading::library_filename("tileink_nrc")),
    };
    if !path.is_absolute() || !path.is_file() {
        return None;
    }
    // LoadLibraryExW resolves the bridge's dependencies relative to its
    // directory. Use Win32 path separators even if TILEINK_NRC used '/'.
    #[cfg(windows)]
    let path = std::path::absolute(&path).ok()?;
    // SAFETY: application-selected bridge, ABI checked before using functions.
    unsafe {
        #[cfg(windows)]
        let lib: libloading::Library = libloading::os::windows::Library::load_with_flags(
            &path,
            0x100 | 0x1000, // LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS
        )
        .ok()?
        .into();
        #[cfg(not(windows))]
        let lib = libloading::Library::new(&path).ok()?;
        let version = lib
            .get::<unsafe extern "C" fn() -> u32>(b"tileink_nrc_version")
            .ok()?;
        if version() != 1 {
            return None;
        }
        Some(Api {
            create: *lib.get(b"tileink_nrc_create").ok()?,
            record: *lib.get(b"tileink_nrc_record").ok()?,
            end: *lib.get(b"tileink_nrc_end").ok()?,
            destroy: *lib.get(b"tileink_nrc_destroy").ok()?,
            _library: lib,
        })
    }
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
fn bridge() -> Option<&'static Api> {
    static API: std::sync::OnceLock<Option<Api>> = std::sync::OnceLock::new();
    API.get_or_init(load).as_ref()
}

impl crate::NativeContext {
    /// Whether the configured NRC bridge can be loaded and implements the
    /// expected ABI. The device still needs to support NRC initialization.
    #[must_use]
    pub fn nrc_bridge_available() -> bool {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        {
            bridge().is_some()
        }
        #[cfg(not(any(feature = "dx12", feature = "vulkan")))]
        false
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
        bounds: [f32; 7],
    ) -> Option<Self> {
        #[cfg(feature = "vulkan")]
        if !ctx.adapter.nrc_extensions() {
            return None;
        }
        let api = bridge()?;
        let device = ctx.adapter.reconstruction_device()?;
        // SAFETY: opaque handle borrows the same device as all bound textures.
        let handle =
            NonNull::new(unsafe { (api.create)(&device, size[0], size[1], bounds.as_ptr()) })?;
        Some(Self { api, handle })
    }
    #[cfg(not(any(feature = "dx12", feature = "vulkan")))]
    pub(super) fn new(_: &crate::NativeContext, _: [u32; 2], _: [f32; 7]) -> Option<Self> {
        None
    }
    pub(super) fn record(&self, command: usize, images: &[u64], index: u32) -> Result<()> {
        // SAFETY: validated receiver atlas, path color and output are retained
        // by the batch. Vulkan also supplies the corresponding image views.
        if unsafe { (self.api.record)(self.handle.as_ptr(), command, images.as_ptr(), index) } {
            Ok(())
        } else {
            Err("NRC recording failed".into())
        }
    }
    pub(super) fn end(&self) -> Result<()> {
        // SAFETY: called exactly once after submitting this cache update.
        if unsafe { (self.api.end)(self.handle.as_ptr()) } {
            Ok(())
        } else {
            Err("NRC submission failed".into())
        }
    }
}
impl Drop for Cache {
    fn drop(&mut self) {
        // SAFETY: all queue leases have retired.
        unsafe { (self.api.destroy)(self.handle.as_ptr()) }
    }
}
