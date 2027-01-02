//! Narrow, versioned interface to the separately installed reconstruction SDKs.
//! Only absolute, application-owned library paths are searched. No SDK symbols
//! are linked into an ordinary Tileink executable.
#[path = "fsr.rs"]
mod fsr;
#[path = "nrc_sdk.rs"]
mod nrc_sdk;
#[path = "nrd_sdk.rs"]
pub(crate) mod nrd_sdk;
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
static NGX: std::sync::OnceLock<Option<Api>> = std::sync::OnceLock::new();

#[cfg(any(feature = "dx12", feature = "vulkan"))]
fn load_at(path: &std::path::Path) -> Option<Api> {
    if !path.is_absolute() || !path.is_file() {
        return None;
    }
    // SAFETY: trusted application-specified bridge. The ABI is pinned by
    // build/dlss/abi.h. No library or runtime is loaded from the working directory.
    unsafe {
        let lib = libloading::Library::new(path)
            .map_err(|e| eprintln!("{}: {e}", path.display()))
            .ok()?;
        let version = lib
            .get::<unsafe extern "C" fn() -> u32>(b"tileink_sr_version")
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
            record: *lib.get(b"tileink_sr_record").ok()?,
            destroy: *lib.get(b"tileink_sr_destroy").ok()?,
            _library: lib,
        })
    }
}
fn api() -> Option<&'static Api> {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    {
        NGX.get_or_init(|| {
            let path = match std::env::var_os("TILEINK_DLSS_SR") {
                Some(path) => std::path::PathBuf::from(path),
                None => std::env::current_exe()
                    .ok()?
                    .parent()?
                    .join(libloading::library_filename("tileink_sr")),
            };
            load_at(&path)
        })
        .as_ref()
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
    /// Load a host-selected DLSS Super Resolution bridge before the first probe.
    /// The `TILEINK_DLSS_SR` override takes priority when set.
    ///
    /// # Safety
    /// The host must trust this absolute path and its dependent libraries.
    /// The bridge must implement the ABI in `build/dlss/abi.h`.
    #[must_use]
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub unsafe fn preload_dlss_super_resolution(path: &std::path::Path) -> bool {
        if std::env::var_os("TILEINK_DLSS_SR").is_some() || NGX.get().is_some() {
            return false;
        }
        load_at(path).is_some_and(|api| NGX.set(Some(api)).is_ok())
    }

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
    Nrd(nrd_sdk::Denoiser),
    Nrc(nrc_sdk::Cache),
    Fsr(fsr::Upscaler),
    Native(Native),
    Filter(ray_sdk::Filter),
}
struct Native {
    api: &'static Api,
    handle: NonNull<c_void>,
    _runtime: Rc<Runtime>,
}
impl Session {
    pub(crate) fn denoise(
        ctx: &crate::NativeContext,
        size: [u32; 2],
        signal: nrd_sdk::Signal,
    ) -> Option<Rc<Self>> {
        if !ctx.adapter.denoiser_io() {
            return None;
        }
        let device = ctx.adapter.reconstruction_device()?;
        Some(Rc::new(Self {
            engine: Engine::Nrd(nrd_sdk::Denoiser::new(&device, size, signal)?),
            size,
            output: size,
        }))
    }
    pub(crate) fn nrc(
        ctx: &crate::NativeContext,
        size: [u32; 2],
        bounds: [f32; 7],
    ) -> Option<Rc<Self>> {
        Some(Rc::new(Self {
            engine: Engine::Nrc(nrc_sdk::Cache::new(ctx, size, bounds)?),
            size,
            output: size,
        }))
    }
    pub(crate) fn end_nrc(&self) -> Result<()> {
        match &self.engine {
            Engine::Nrc(cache) => cache.end(),
            _ => Err("not an NRC session".into()),
        }
    }
    pub(crate) const fn image_extent(&self, index: usize) -> [u32; 2] {
        if index + 1 == self.image_count() {
            self.output
        } else if index == 0 && matches!(self.engine, Engine::Nrc(_)) {
            nrc_extent(self.size)
        } else {
            self.size
        }
    }
    pub(crate) fn filter(
        ctx: &crate::NativeContext,
        size: [u32; 2],
        output: [u32; 2],
        mode: u32,
        preset: u32,
    ) -> Option<Rc<Self>> {
        Some(Rc::new(Self {
            engine: Engine::Filter(ray_sdk::Filter::new(ctx, output, mode, preset)?),
            size,
            output,
        }))
    }
    pub(crate) const fn rr_formats(&self) -> Option<&'static [crate::ShaderTextureFormat]> {
        match &self.engine {
            Engine::Nrd(_) => Some(&nrd_sdk::FORMATS),
            Engine::Filter(_) => Some(&RTXPT_FORMATS),
            Engine::Nrc(_) => Some(&[crate::ShaderTextureFormat::Rgba32Float; 3]),
            _ => None,
        }
    }
    pub(crate) const fn image_count(&self) -> usize {
        match self.engine {
            Engine::Nrd(_) => nrd_sdk::FORMATS.len(),
            Engine::Filter(_) => RTXPT_FORMATS.len(),
            Engine::Nrc(_) => 3,
            _ => 4,
        }
    }

    pub(crate) const fn fsr_version(&self) -> Option<[u32; 3]> {
        match &self.engine {
            Engine::Fsr(fsr) => fsr.version,
            _ => None,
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
// Motion, normal/roughness, hardware depth, diffuse and specular albedo,
// combined radiance, reflection motion and the single reconstructed result.
pub(crate) const RTXPT_FORMATS: [crate::ShaderTextureFormat; 8] = {
    use crate::ShaderTextureFormat::{R32Float, Rg16Float, Rgba16Float};
    [
        Rg16Float,
        Rgba16Float,
        R32Float,
        Rgba16Float,
        Rgba16Float,
        Rgba16Float,
        Rg16Float,
        Rgba16Float,
    ]
};

/// Only carry the camera state consumed by this particular SDK.
pub(crate) enum Parameters {
    Denoise(Box<nrd_sdk::Frame>),
    Nrc(u32),
    Upscale(Frame),
    Filter(Box<ray_sdk::Frame>),
}
pub(crate) struct Pass {
    pub session: Rc<Session>,
    pub params: Parameters,
    // Output textures follow the read-only inputs in all bridge ABIs.
    pub images: Box<[ResourceId]>,
}
impl Pass {
    pub fn is_denoiser(&self) -> bool {
        matches!(self.session.engine, Engine::Nrd(_))
    }
    pub fn is_terminal(&self) -> bool {
        !matches!(self.session.engine, Engine::Nrd(_) | Engine::Nrc(_))
    }
    pub fn outputs(&self) -> &[ResourceId] {
        &self.images[self.images.len() - 1..]
    }
    pub fn record(&self, command: usize, images: &[u64]) -> Result<()> {
        let s = &self.session;
        // One viewport, one recording, and at most eight in-flight leases.
        let count = s.image_count() * if cfg!(feature = "vulkan") { 2 } else { 1 };
        if Rc::strong_count(s) > 10 || images.len() < count {
            return Err("reconstruction frame budget or guide count exceeded".into());
        }
        let (s, frame) = match (&s.engine, &self.params) {
            (Engine::Nrd(filter), Parameters::Denoise(frame)) => {
                return filter.record(frame, s.size, command, images);
            }
            (Engine::Nrc(cache), Parameters::Nrc(index)) => {
                return cache.record(command, images, *index);
            }
            (Engine::Fsr(f), Parameters::Upscale(frame)) => {
                return f.record(command, images, frame);
            }
            (Engine::Native(n), Parameters::Upscale(frame)) => (n, frame),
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

// Three receiver planes plus one sparse prefix per training tile.
pub(crate) const fn nrc_extent([w, h]: [u32; 2]) -> [u32; 2] {
    [w, 3 * h + h.div_ceil(8)]
}
