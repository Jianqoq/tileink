//! Optional ray filters. SR and FSR keep their original four-image ABI.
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
    pub sun: [f32; 3],
    pub index: u32,
}

type Create = unsafe extern "C" fn(&Device, u32, u32, u32) -> *mut c_void;
type Record = unsafe extern "C" fn(*mut c_void, &Frame, u32, u32, usize, *const u64) -> bool;
type Destroy = unsafe extern "C" fn(*mut c_void);
type Probe = unsafe extern "C" fn(&Device) -> *mut c_void;
type Feature = unsafe extern "C" fn(*mut c_void, u32, u32, u32, u32, u32) -> *mut c_void;
type Features = unsafe extern "C" fn(*mut c_void) -> u32;
type Optimal = unsafe extern "C" fn(*mut c_void, u32, u32, u32, *mut u32) -> bool;

struct Api {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    _library: libloading::Library,
    new: Entry,
    record: Record,
    destroy: Destroy,
}
enum Entry {
    Nrd(Create),
    Ngx(Probe, Feature, Destroy, Features, Optimal),
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
fn load(rr: bool) -> Option<Api> {
    let (name, key) = if rr {
        ("tileink_rr", "TILEINK_DLSS_RR")
    } else {
        ("tileink_nrd", "TILEINK_NRD")
    };
    let path = match std::env::var_os(key) {
        Some(path) => std::path::PathBuf::from(path),
        None => std::env::current_exe()
            .ok()?
            .parent()?
            .join(libloading::library_filename(name)),
    };
    if !path.is_absolute() || !path.is_file() {
        return None;
    }
    // SAFETY: trusted application-specified bridge. The ABI is pinned by
    // build/nrd/abi.h. No library or runtime is loaded from the working directory.
    unsafe {
        let lib = libloading::Library::new(&path)
            .map_err(|e| eprintln!("{}: {e}", path.display()))
            .ok()?;
        let version = lib
            .get::<unsafe extern "C" fn() -> u32>(format!("{name}_version").as_bytes())
            .ok()?;
        if version() != (if rr { 4 } else { 2 }) {
            return None;
        }
        Some(Api {
            new: if rr {
                Entry::Ngx(
                    *lib.get(b"tileink_rr_probe").ok()?,
                    *lib.get(b"tileink_rr_create").ok()?,
                    *lib.get(b"tileink_rr_shutdown").ok()?,
                    *lib.get(b"tileink_dlss_features").ok()?,
                    *lib.get(b"tileink_dlss_size").ok()?,
                )
            } else {
                Entry::Nrd(*lib.get(b"tileink_nrd_create").ok()?)
            },
            record: *lib.get(format!("{name}_record").as_bytes()).ok()?,
            destroy: *lib.get(format!("{name}_destroy").as_bytes()).ok()?,
            _library: lib,
        })
    }
}
fn api(rr: bool) -> Option<&'static Api> {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    {
        use std::sync::OnceLock;
        static NRD: OnceLock<Option<Api>> = OnceLock::new();
        static NGX: OnceLock<Option<Api>> = OnceLock::new();
        (if rr { &NGX } else { &NRD })
            .get_or_init(|| load(rr))
            .as_ref()
    }
    #[cfg(not(any(feature = "dx12", feature = "vulkan")))]
    {
        let _ = rr;
        None
    }
}

pub(crate) struct Runtime {
    api: &'static Api,
    handle: NonNull<c_void>,
    feature: Feature,
    shutdown: Destroy,
    capabilities: u32,
}
impl Drop for Runtime {
    fn drop(&mut self) {
        // SAFETY: the last feature lease has retired before this release.
        unsafe { (self.shutdown)(self.handle.as_ptr()) }
    }
}

impl crate::NativeContext {
    /// True only if NGX reports `SuperSamplingDenoising` on this logical device.
    #[must_use]
    pub fn supports_dlss_ray_reconstruction(&self) -> bool {
        self.ray_ngx().is_some_and(|n| n.capabilities & 1 != 0)
    }
    /// The SDK is loaded separately and requires a compatible logical device.
    #[must_use]
    pub fn supports_nrd(&self) -> bool {
        self.adapter
            .reconstruction_device()
            .is_some_and(|d| (d.instance == 0 || d.minor >= 3) && api(false).is_some())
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
                let api = api(true)?;
                let Entry::Ngx(probe, feature, shutdown, features, _optimal) = api.new else {
                    return None;
                };
                // SAFETY: the native context owns this live API device. The returned
                // probe is destroyed before the adapter and retained by every view.
                let handle = NonNull::new(unsafe { probe(&device) })?;
                Some(Rc::new(Runtime {
                    api,
                    handle,
                    feature,
                    shutdown,
                    // SAFETY: reads the immutable capabilities of the newly acquired handle.
                    capabilities: unsafe { features(handle.as_ptr()) },
                }))
            })
            .as_ref()
    }
}

pub(super) struct Filter {
    api: &'static Api,
    handle: NonNull<c_void>,
    runtime: Option<Rc<Runtime>>,
}
impl Filter {
    pub(super) fn new(
        ctx: &crate::NativeContext,
        size: [u32; 2],
        preset: Option<u32>,
        relax: bool,
    ) -> Option<Self> {
        if size.iter().any(|&x| x == 0 || x > 65535) {
            return None;
        }
        if let Some(model) = preset {
            let n = ctx.ray_ngx()?;
            if n.capabilities & 1 == 0 {
                return None;
            }
            // SAFETY: mask 14 supplies both hit distances and reflection motion at native resolution.
            let handle = NonNull::new(unsafe {
                (n.feature)(n.handle.as_ptr(), 14, model, 0, size[0], size[1])
            })?;
            return Some(Self {
                api: n.api,
                handle,
                runtime: Some(Rc::clone(n)),
            });
        }
        if !ctx.supports_nrd() {
            return None;
        }
        let api = api(false)?;
        let Entry::Nrd(create) = api.new else {
            return None;
        };
        let device = ctx.adapter.reconstruction_device()?;
        // SAFETY: the verified v2 bridge borrows the context's queue and device.
        let handle =
            NonNull::new(unsafe { create(&device, size[0], size[1], if relax { 14 } else { 6 }) })?;
        Some(Self {
            api,
            handle,
            runtime: None,
        })
    }
    pub(super) const fn nrd(&self) -> bool {
        self.runtime.is_none()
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
            (self.api.record)(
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
        unsafe { (self.api.destroy)(self.handle.as_ptr()) }
    }
}
