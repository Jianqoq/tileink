//! NGX Ray Reconstruction. The bridge owns one feature per viewport.
use super::Device;
use std::{ffi::c_void, ptr::NonNull, rc::Rc};
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct Camera {
    pub view: [f32; 16],
    pub projection: [f32; 16],
    pub jitter: [f32; 2],
}
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Frame {
    pub current: Camera,
    pub previous: Camera,
    pub index: u32,
}

type Record = unsafe extern "C" fn(*mut c_void, &Frame, u32, u32, usize, *const u64) -> bool;
type Destroy = unsafe extern "C" fn(*mut c_void);
type Probe = unsafe extern "C" fn(&Device) -> *mut c_void;
type Feature = unsafe extern "C" fn(*mut c_void, u32, u32, u32, u32, u32) -> *mut c_void;
type Features = unsafe extern "C" fn(*mut c_void) -> u32;

struct Api {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    _library: libloading::Library,
    probe: Probe,
    feature: Feature,
    shutdown: Destroy,
    features: Features,
    optimal: Option<super::Optimal>,
    record: Record,
    destroy: Destroy,
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
static NGX: std::sync::OnceLock<Option<Api>> = std::sync::OnceLock::new();

#[cfg(any(feature = "dx12", feature = "vulkan"))]
fn load() -> Option<Api> {
    let (name, key) = ("tileink_rr", "TILEINK_DLSS_RR");
    let path = match std::env::var_os(key) {
        Some(path) => std::path::PathBuf::from(path),
        None => std::env::current_exe()
            .ok()?
            .parent()?
            .join(libloading::library_filename(name)),
    };
    load_at(&path)
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
fn load_at(path: &std::path::Path) -> Option<Api> {
    let name = "tileink_rr";
    if !path.is_absolute() || !path.is_file() {
        return None;
    }
    // SAFETY: trusted application-specified bridge. The ABI is pinned by
    // build/rr/abi.h. No library or runtime is loaded from the working directory.
    unsafe {
        let lib = libloading::Library::new(path)
            .map_err(|e| eprintln!("{}: {e}", path.display()))
            .ok()?;
        let version = lib
            .get::<unsafe extern "C" fn() -> u32>(format!("{name}_version").as_bytes())
            .ok()?;
        if version() != 5 {
            return None;
        }
        Some(Api {
            probe: *lib.get(b"tileink_rr_probe").ok()?,
            feature: *lib.get(b"tileink_rr_create").ok()?,
            shutdown: *lib.get(b"tileink_rr_shutdown").ok()?,
            features: *lib.get(b"tileink_dlss_features").ok()?,
            optimal: lib.get(b"tileink_dlss_size").ok().map(|f| *f),
            record: *lib.get(format!("{name}_record").as_bytes()).ok()?,
            destroy: *lib.get(format!("{name}_destroy").as_bytes()).ok()?,
            _library: lib,
        })
    }
}
fn api() -> Option<&'static Api> {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    {
        NGX.get_or_init(load).as_ref()
    }
    #[cfg(not(any(feature = "dx12", feature = "vulkan")))]
    {
        None
    }
}

pub(crate) struct Runtime {
    api: &'static Api,
    handle: NonNull<c_void>,
    capabilities: u32,
}
impl Drop for Runtime {
    fn drop(&mut self) {
        // SAFETY: the last feature lease has retired before this release.
        unsafe { (self.api.shutdown)(self.handle.as_ptr()) }
    }
}

impl crate::NativeContext {
    /// Load the optional ray reconstruction bridge before the first capability
    /// probe. Useful for a plugin whose host executable lives elsewhere.
    /// This never changes the host environment or library search path.
    /// Returns false for a missing, incompatible or already initialized bridge.
    /// A successful load still requires a per-device capability check.
    ///
    /// # Safety
    /// The absolute path and its dependent libraries must be trusted by the
    /// application and implement the Tileink bridge ABI in `build/rr/abi.h`.
    /// Never take this path from scene files, assets or remote peers.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[must_use]
    pub unsafe fn preload_ray_reconstruction(path: &std::path::Path) -> bool {
        if NGX.get().is_some() {
            return false;
        }
        load_at(path).is_some_and(|api| NGX.set(Some(api)).is_ok())
    }

    /// True only if NGX reports `SuperSamplingDenoising` on this logical device.
    #[must_use]
    pub fn supports_dlss_ray_reconstruction(&self) -> bool {
        self.ray_ngx().is_some_and(|n| n.capabilities & 1 != 0)
    }
    /// Both RR and a local NGX size query are available. Individual target
    /// resolutions can still fall back to native RR.
    #[must_use]
    pub fn supports_scaled_ray_reconstruction(&self) -> bool {
        self.ray_ngx()
            .is_some_and(|n| n.capabilities & 3 == 3 && n.api.optimal.is_some())
    }

    // Query the same runtime that owns RR. A separate SR session would both
    // initialize NGX twice on an imported device and denoise the image twice.
    pub(crate) fn ray_dlss_input(&self, output: [u32; 2], mode: u32) -> Option<[u32; 2]> {
        let runtime = self.ray_ngx()?;
        if runtime.capabilities & 1 == 0 || !(1..=3).contains(&mode) {
            return None;
        }
        let optimal = runtime.api.optimal?;
        let mut input = [0; 2];
        // SAFETY: the retained NGX runtime writes exactly two dimensions.
        unsafe {
            optimal(
                runtime.handle.as_ptr(),
                output[0],
                output[1],
                mode,
                input.as_mut_ptr(),
            )
        }
        .then_some(input)
    }

    fn ray_ngx(&self) -> Option<&Rc<Runtime>> {
        self.ray_ngx
            .get_or_init(|| {
                // An NGX probe must never use an imported queue without the
                // Vulkan device extensions required by the runtime.
                #[cfg(feature = "vulkan")]
                if !self.adapter.ngx_extensions() {
                    return None;
                }
                let device = self.adapter.reconstruction_device()?;
                let api = api()?;
                // SAFETY: the native context owns this live API device. The returned
                // probe is destroyed before the adapter and retained by every view.
                let handle = NonNull::new(unsafe { (api.probe)(&device) })?;
                Some(Rc::new(Runtime {
                    api,
                    handle,
                    // SAFETY: reads the immutable capabilities of the newly acquired handle.
                    capabilities: unsafe { (api.features)(handle.as_ptr()) },
                }))
            })
            .as_ref()
    }
}

pub(super) struct Filter {
    handle: NonNull<c_void>,
    runtime: Rc<Runtime>,
}
impl Filter {
    pub(super) fn new(
        ctx: &crate::NativeContext,
        output: [u32; 2],
        mode: u32,
        model: u32,
    ) -> Option<Self> {
        if mode > 3 || output.iter().any(|&x| x == 0 || x > 65535) {
            return None;
        }
        let n = ctx.ray_ngx()?;
        if n.capabilities & 1 == 0 {
            return None;
        }
        // SAFETY: this mask selects the same image layout used for batch validation.
        let handle = NonNull::new(unsafe {
            (n.api.feature)(n.handle.as_ptr(), 8, model, mode, output[0], output[1])
        })?;
        Some(Self {
            handle,
            runtime: Rc::clone(n),
        })
    }
    pub(super) fn record(
        &self,
        frame: &Frame,
        size: [u32; 2],
        command: usize,
        images: &[u64],
    ) -> super::Result<()> {
        // SAFETY: the batch retains all validated images and the feature
        // through command retirement. Vulkan supplies image views after handles.
        if unsafe {
            (self.runtime.api.record)(
                self.handle.as_ptr(),
                frame,
                size[0],
                size[1],
                command,
                images.as_ptr(),
            )
        } {
            Ok(())
        } else {
            Err("ray filter recording failed".into())
        }
    }
}
impl Drop for Filter {
    fn drop(&mut self) {
        // SAFETY: final command lease retired before dropping this handle.
        unsafe { (self.runtime.api.destroy)(self.handle.as_ptr()) }
    }
}
