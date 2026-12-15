//! Narrow, versioned interface to the separately installed reconstruction SDKs.
//! Only absolute, application-owned library paths are searched. No SDK symbols
//! are linked into an ordinary Tileink executable.
#[path = "fsr.rs"]
mod fsr;
use super::{Result, compute::ResourceId};
use std::{ffi::c_void, ptr::NonNull, rc::Rc};

#[repr(C)]
#[derive(Default)]
pub(crate) struct Device {
    pub logical: usize,
    pub queue: usize,
    pub instance: usize,
    pub physical: usize,
    pub family: u32,
    pub minor: u32,
    pub get_proc: usize,
}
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
        if version() != (if rr { 3 } else { 1 }) {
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
    optimal: Optimal,
}
impl Drop for Runtime {
    fn drop(&mut self) {
        // SAFETY: the last feature lease has retired before this release.
        unsafe { (self.shutdown)(self.handle.as_ptr()) }
    }
}
impl crate::NativeContext {
    /// Availability is probed once on this logical device. Each viewport
    /// gets an independent upscaler and history at its actual resolution.
    #[must_use]
    pub fn supports_fsr(&self) -> bool {
        *self.fsr.get_or_init(|| {
            self.adapter
                .reconstruction_device()
                .is_some_and(|d| fsr::Upscaler::new(&d, [128, 128], [128, 128]).is_some())
        })
    }
    /// True only if NGX reports `SuperSamplingDenoising` on this logical device.
    #[must_use]
    pub fn supports_dlss_ray_reconstruction(&self) -> bool {
        self.ngx().is_some_and(|n| n.capabilities & 1 != 0)
    }
    /// The installed Super Resolution runtime and the current device must both support SR.
    #[must_use]
    pub fn supports_dlss_super_resolution(&self) -> bool {
        self.ngx().is_some_and(|n| n.capabilities & 2 != 0)
    }
    #[must_use]
    pub fn supports_dlaa(&self) -> bool {
        self.ngx().is_some_and(|n| n.capabilities & 4 != 0)
    }
    pub(crate) fn dlss_input(&self, output: [u32; 2], mode: u32) -> Option<[u32; 2]> {
        let n = self.ngx()?;
        let mut input = [0; 2];
        // SAFETY: NGX borrows the live runtime and writes exactly two dimensions.
        unsafe {
            (n.optimal)(
                n.handle.as_ptr(),
                output[0],
                output[1],
                mode,
                input.as_mut_ptr(),
            )
        }
        .then_some(input)
    }
    /// The SDK is loaded separately and requires a compatible logical device.
    #[must_use]
    pub fn supports_nrd(&self) -> bool {
        self.adapter
            .reconstruction_device()
            .is_some_and(|d| (d.instance == 0 || d.minor >= 3) && api(false).is_some())
    }
    fn ngx(&self) -> Option<&Rc<Runtime>> {
        self.ngx
            .get_or_init(|| {
                // An NGX probe must never use an imported queue without the
                // Vulkan device extensions required by the runtime.
                #[cfg(feature = "vulkan")]
                if !self.adapter.ngx_extensions() {
                    return None;
                }
                let device = self.adapter.reconstruction_device()?;
                let api = api(true)?;
                let Entry::Ngx(probe, feature, shutdown, features, optimal) = api.new else {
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
                    optimal,
                }))
            })
            .as_ref()
    }
}

pub(crate) struct Session {
    engine: Engine,
    pub size: [u32; 2],
    pub mask: u32,
    pub output: [u32; 2],
}
enum Engine {
    Fsr(fsr::Upscaler),
    Native(Native),
}
struct Native {
    api: &'static Api,
    handle: NonNull<c_void>,
    runtime: Option<Rc<Runtime>>,
}
impl Session {
    pub fn fsr(ctx: &crate::NativeContext, size: [u32; 2], output: [u32; 2]) -> Option<Rc<Self>> {
        let device = ctx.adapter.reconstruction_device()?;
        let engine = Engine::Fsr(fsr::Upscaler::new(&device, size, output)?);
        Some(Rc::new(Self {
            engine,
            size,
            output,
            mask: 0,
        }))
    }
    pub fn dlss(
        ctx: &crate::NativeContext,
        size: [u32; 2],
        output: [u32; 2],
        mode: u32,
        mask: u32,
        preset: u32,
    ) -> Option<Rc<Self>> {
        let ngx = ctx.ngx()?;
        // SAFETY: each queue submission retains the feature and the parent NGX runtime.
        let raw = unsafe {
            (ngx.feature)(
                ngx.handle.as_ptr(),
                mask,
                preset,
                mode,
                output[0],
                output[1],
            )
        };
        Some(Rc::new(Self {
            engine: Engine::Native(Native {
                api: ngx.api,
                handle: NonNull::new(raw)?,
                runtime: Some(Rc::clone(ngx)),
            }),
            size,
            mask,
            output,
        }))
    }
    pub fn new(
        ctx: &crate::NativeContext,
        size: [u32; 2],
        mask: u32,
        rr: Option<crate::scene3d::pbr::trace::RayPreset>,
        output: [u32; 2],
        mode: u32,
    ) -> Option<Rc<Self>> {
        if size.iter().any(|v| *v == 0 || *v > 65535) || !(1..=7).contains(&mask) {
            return None;
        }
        if let Some(preset) = rr
            && let Some(session) = Self::dlss(ctx, size, output, mode, mask, preset as u32)
        {
            return Some(session);
        }
        if !ctx.supports_nrd() {
            return None;
        }
        let device = ctx.adapter.reconstruction_device()?;
        let api = api(false)?;
        let Entry::Nrd(create) = api.new else {
            return None;
        };
        // SAFETY: the native context owns these handles. Session leases are
        // held inside its queue or alongside the owning viewport's textures.
        let handle = NonNull::new(unsafe { create(&device, size[0], size[1], mask) })?;
        Some(Rc::new(Self {
            engine: Engine::Native(Native {
                api,
                handle,
                runtime: None,
            }),
            output: size,
            size,
            mask,
        }))
    }
    /// Both standalone DLSS SR and Ray Reconstruction use the NGX image layout.
    pub const fn uses_ngx(&self) -> bool {
        matches!(&self.engine, Engine::Native(n) if n.runtime.is_some())
    }
    pub const fn single_output(&self) -> bool {
        self.mask == 0 || self.uses_ngx()
    }
}
impl Drop for Native {
    fn drop(&mut self) {
        // SAFETY: final Rc, after the last submitted command list retires.
        unsafe { (self.api.destroy)(self.handle.as_ptr()) }
    }
}
pub(crate) struct Pass {
    pub session: Rc<Session>,
    pub frame: Frame,
    pub images: [ResourceId; 9],
}
impl Pass {
    pub fn outputs(&self) -> &[ResourceId] {
        &self.images[if self.session.single_output() { 8 } else { 6 }..]
    }
    pub fn record(&self, command: usize, images: &[u64]) -> Result<()> {
        let s = &self.session;
        // One viewport, one recording, and at most eight in-flight leases.
        let count = if s.uses_ngx() && cfg!(feature = "vulkan") {
            18
        } else {
            9
        };
        if Rc::strong_count(s) > 10 || images.len() < count {
            return Err("reconstruction frame budget or guide count exceeded".into());
        }
        let s = match &s.engine {
            Engine::Fsr(f) => return f.record(command, images, &self.frame),
            Engine::Native(n) => n,
        };
        // SAFETY: the batch checked dimensions/format and owns the resources.
        // Backends transition each image before calling, on this same queue.
        if unsafe {
            (s.api.record)(
                s.handle.as_ptr(),
                &self.frame,
                self.session.size[0],
                self.session.size[1],
                command,
                images.as_ptr(),
            )
        } {
            Ok(())
        } else {
            Err("native reconstruction recording failed".into())
        }
    }
}
