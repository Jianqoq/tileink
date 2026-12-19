//! Narrow, versioned interface to the separately installed reconstruction SDKs.
//! Only absolute, application-owned library paths are searched. No SDK symbols
//! are linked into an ordinary Tileink executable.
#[path = "cache_sdk.rs"]
mod cache_sdk;
#[path = "fsr.rs"]
mod fsr;
#[path = "ray_sdk.rs"]
pub(crate) mod ray_sdk;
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
    pub projection: [f32; 4],
    pub jitter: [f32; 2],
}
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Frame {
    pub current: Camera,
    pub index: u32,
}

type Record = unsafe extern "C" fn(*mut c_void, &Frame, u32, u32, usize, *const u64) -> bool;
type Destroy = unsafe extern "C" fn(*mut c_void);
type Probe = unsafe extern "C" fn(&Device) -> *mut c_void;
type Feature = unsafe extern "C" fn(*mut c_void, u32, u32, u32) -> *mut c_void;
type Features = unsafe extern "C" fn(*mut c_void) -> u32;
type Optimal = unsafe extern "C" fn(*mut c_void, u32, u32, u32, *mut u32) -> bool;

struct Api {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    _library: libloading::Library,
    new: (Probe, Feature, Destroy, Features, Optimal),
    record: Record,
    destroy: Destroy,
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
fn load() -> Option<Api> {
    let (name, key) = ("tileink_sr", "TILEINK_DLSS_SR");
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
    // build/dlss/abi.h. No library or runtime is loaded from the working directory.
    unsafe {
        let lib = libloading::Library::new(&path)
            .map_err(|e| eprintln!("{}: {e}", path.display()))
            .ok()?;
        let version = lib
            .get::<unsafe extern "C" fn() -> u32>(format!("{name}_version").as_bytes())
            .ok()?;
        if version() != 3 {
            return None;
        }
        Some(Api {
            new: (
                *lib.get(b"tileink_sr_probe").ok()?,
                *lib.get(b"tileink_sr_create").ok()?,
                *lib.get(b"tileink_sr_shutdown").ok()?,
                *lib.get(b"tileink_dlss_features").ok()?,
                *lib.get(b"tileink_dlss_size").ok()?,
            ),
            record: *lib.get(format!("{name}_record").as_bytes()).ok()?,
            destroy: *lib.get(format!("{name}_destroy").as_bytes()).ok()?,
            _library: lib,
        })
    }
}
fn api() -> Option<&'static Api> {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    {
        use std::sync::OnceLock;
        static NGX: OnceLock<Option<Api>> = OnceLock::new();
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
                let api = api()?;
                let (probe, feature, shutdown, features, optimal) = api.new;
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
    pub output: [u32; 2],
}
enum Engine {
    Fsr(fsr::Upscaler),
    Native(Native),
    Filter(ray_sdk::Filter),
    Cache(cache_sdk::Cache),
}
struct Native {
    api: &'static Api,
    handle: NonNull<c_void>,
    _runtime: Rc<Runtime>,
}
impl Session {
    pub(crate) fn cache(
        ctx: &crate::NativeContext,
        size: [u32; 2],
        neural: bool,
        extent: f32,
        training: [u32; 2],
    ) -> Option<Rc<Self>> {
        Some(Rc::new(Self {
            engine: Engine::Cache(cache_sdk::Cache::new(ctx, size, neural, extent, training)?),
            size,
            output: size,
        }))
    }
    pub(crate) fn end(&self) -> Result<()> {
        if let Engine::Cache(c) = &self.engine {
            c.end()?;
        }
        Ok(())
    }
    pub(crate) fn filter(
        ctx: &crate::NativeContext,
        size: [u32; 2],
        preset: Option<u32>,
        relax: bool,
    ) -> Option<Rc<Self>> {
        Some(Rc::new(Self {
            engine: Engine::Filter(ray_sdk::Filter::new(ctx, size, preset, relax)?),
            size,
            output: size,
        }))
    }
    pub(crate) const fn nrd(&self) -> bool {
        matches!(&self.engine,Engine::Filter(f) if f.nrd())
    }
    pub(crate) const fn image_count(&self) -> usize {
        match &self.engine {
            Engine::Filter(f) if !f.nrd() => RR_FORMATS.len(),
            Engine::Filter(_) => 9,
            Engine::Cache(_) => 3,
            _ => 4,
        }
    }

    pub fn fsr(ctx: &crate::NativeContext, size: [u32; 2], output: [u32; 2]) -> Option<Rc<Self>> {
        let device = ctx.adapter.reconstruction_device()?;
        let engine = Engine::Fsr(fsr::Upscaler::new(&device, size, output)?);
        Some(Rc::new(Self {
            engine,
            size,
            output,
        }))
    }
    pub fn dlss(
        ctx: &crate::NativeContext,
        size: [u32; 2],
        output: [u32; 2],
        mode: u32,
    ) -> Option<Rc<Self>> {
        let ngx = ctx.ngx()?;
        // SAFETY: each queue submission retains the feature and the parent NGX runtime.
        let raw = unsafe { (ngx.feature)(ngx.handle.as_ptr(), mode, output[0], output[1]) };
        Some(Rc::new(Self {
            engine: Engine::Native(Native {
                api: ngx.api,
                handle: NonNull::new(raw)?,
                _runtime: Rc::clone(ngx),
            }),
            size,
            output,
        }))
    }
}
impl Drop for Native {
    fn drop(&mut self) {
        // SAFETY: final Rc, after the last submitted command list retires.
        unsafe { (self.api.destroy)(self.handle.as_ptr()) }
    }
}
// RR v4 order mirrors Context::setup in build/nrd/rr.cpp. Both velocities
// have two components. Depth and hit distances keep full scalar precision.
pub(crate) const RR_FORMATS: [crate::ShaderTextureFormat; 10] = {
    use crate::ShaderTextureFormat::{R32Float, Rg16Float, Rgba16Float};
    [
        Rg16Float,
        Rgba16Float,
        R32Float,
        Rgba16Float,
        Rgba16Float,
        R32Float,
        Rgba16Float,
        R32Float,
        Rg16Float,
        Rgba16Float,
    ]
};

/// Only carry the camera state consumed by this particular SDK.
pub(crate) enum Parameters {
    Upscale(Frame),
    Filter(Box<ray_sdk::Frame>),
    Cache { index: u32, origin: [f32; 3] },
}
pub(crate) struct Pass {
    pub session: Rc<Session>,
    pub params: Parameters,
    // Output textures follow the read-only inputs in all bridge ABIs.
    pub images: Box<[ResourceId]>,
}
impl Pass {
    pub fn outputs(&self) -> &[ResourceId] {
        &self.images[self.images.len() - if self.session.nrd() { 3 } else { 1 }..]
    }
    pub fn record(&self, command: usize, images: &[u64]) -> Result<()> {
        let s = &self.session;
        // One viewport, one recording, and at most eight in-flight leases.
        let count = s.image_count() * if cfg!(feature = "vulkan") { 2 } else { 1 };
        if Rc::strong_count(s) > 10 || images.len() < count {
            return Err("reconstruction frame budget or guide count exceeded".into());
        }
        let (s, frame) = match (&s.engine, &self.params) {
            (Engine::Fsr(f), Parameters::Upscale(frame)) => {
                return f.record(command, images, frame);
            }
            (Engine::Native(n), Parameters::Upscale(frame)) => (n, frame),
            (Engine::Cache(c), Parameters::Cache { index, origin }) => {
                return c.record(command, images, *index, *origin);
            }
            (Engine::Filter(f), Parameters::Filter(frame)) => {
                return f.record(frame, s.size, command, images);
            }
            _ => return Err("mismatched reconstruction parameters".into()),
        };
        // SAFETY: the batch checked dimensions/format and owns the resources.
        // Backends transition each image before calling, on this same queue.
        if unsafe {
            (s.api.record)(
                s.handle.as_ptr(),
                frame,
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
