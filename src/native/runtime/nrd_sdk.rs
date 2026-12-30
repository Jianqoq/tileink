//! Tileink's optional, single-signal NRD bridge. No SDK headers, libraries
//! or generated kernels are needed to build the renderer.
use super::{Device, Result};
#[path = "nrd_settings.rs"]
pub mod tuning;
use std::{ffi::c_void, ptr::NonNull};
use tuning::NrdSettings;

#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Camera {
    pub view: [f32; 16],
    pub projection: [f32; 16],
    pub jitter: [f32; 2],
}

#[repr(C)]
pub(crate) struct Frame {
    pub current: Camera,
    pub previous: Camera,
    pub sun: [f32; 3],
    pub index: u32,
    pub filters: NrdSettings,
}

#[derive(Clone, Copy)]
#[repr(u32)]
pub(crate) enum Signal {
    Penumbra = 1,
    Specular = 2,
    DiffuseRelax = 3,
    DiffuseReblur = 4,
}
impl Signal {
    const fn min_abi(self) -> u32 {
        match self {
            Self::Penumbra | Self::Specular => 3,
            Self::DiffuseRelax => 4,
            Self::DiffuseReblur => 6,
        }
    }
}

pub(super) const FORMATS: [crate::ShaderTextureFormat; 5] = {
    use crate::ShaderTextureFormat::{Rgb10a2Unorm, Rgba16Float};
    // Velocity, packed normal and roughness, view Z, input and output.
    [
        Rgba16Float,
        Rgb10a2Unorm,
        Rgba16Float,
        Rgba16Float,
        Rgba16Float,
    ]
};

struct Library {
    version: u32,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    _guard: libloading::Library,
    create: unsafe extern "C" fn(&Device, u32, u32, Signal) -> *mut c_void,
    record: unsafe extern "C" fn(*mut c_void, &Frame, u32, u32, usize, *const u64) -> bool,
    record_confidence:
        Option<unsafe extern "C" fn(*mut c_void, &Frame, u32, u32, usize, *const u64) -> bool>,
    destroy: unsafe extern "C" fn(*mut c_void),
}

fn library() -> Option<&'static Library> {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    {
        static API: std::sync::OnceLock<Option<Library>> = std::sync::OnceLock::new();
        API.get_or_init(|| {
            let path = match std::env::var_os("TILEINK_NRD") {
                Some(p) => std::path::PathBuf::from(p),
                None => std::env::current_exe()
                    .ok()?
                    .parent()?
                    .join(libloading::library_filename("tileink_nrd")),
            };
            if !path.is_absolute() || !path.is_file() {
                return None;
            }
            // SAFETY: ABI 5 appends controls without changing the frame
            // prefix. ABI 6 adds a signal with the same image layout.
            // Old libraries only receive their original signals
            // and default settings. See build/nrd/abi.h.
            unsafe {
                let lib = libloading::Library::new(path).ok()?;
                let version = lib
                    .get::<unsafe extern "C" fn() -> u32>(b"tileink_nrd_version")
                    .ok()?;
                let version = version();
                if !(3..=6).contains(&version) {
                    return None;
                }
                Some(Library {
                    version,
                    create: *lib.get(b"tileink_nrd_create").ok()?,
                    record: *lib.get(b"tileink_nrd_record").ok()?,
                    record_confidence: lib.get(b"tileink_nrd_record_confidence").ok().map(|f| *f),
                    destroy: *lib.get(b"tileink_nrd_destroy").ok()?,
                    _guard: lib,
                })
            }
        })
        .as_ref()
    }
    #[cfg(not(any(feature = "dx12", feature = "vulkan")))]
    None
}

const _: () = assert!(std::mem::offset_of!(Frame, filters) == 288);

fn supported(version: u32, signal: Signal, controls: &NrdSettings) -> bool {
    if version < signal.min_abi() {
        return false;
    }
    if version >= 5 {
        return true;
    }
    // Do not silently drop an override or feed differently packed inputs
    // to an older bridge. Retain unaffected signals on that bridge.
    let defaults = NrdSettings::default();
    controls.common == defaults.common
        && match signal {
            Signal::Penumbra => controls.sigma == defaults.sigma,
            Signal::Specular => controls.reblur == defaults.reblur,
            Signal::DiffuseRelax => controls.relax == defaults.relax,
            Signal::DiffuseReblur => false,
        }
}

pub(crate) fn available(signal: Signal, controls: &NrdSettings) -> bool {
    library().is_some_and(|api| supported(api.version, signal, controls))
}

pub(crate) fn supports_confidence() -> bool {
    library().is_some_and(|api| api.record_confidence.is_some())
}

pub(super) struct Denoiser {
    api: &'static Library,
    handle: NonNull<c_void>,
}
impl Denoiser {
    pub fn new(device: &Device, [w, h]: [u32; 2], signal: Signal) -> Option<Self> {
        let api = library()?;
        if api.version < signal.min_abi() {
            return None;
        }
        // SAFETY: creation borrows the live logical device. Submission
        // leases outlive every recording using its NRD signal and history.
        let handle = NonNull::new(unsafe { (api.create)(device, w, h, signal) })?;
        Some(Self { api, handle })
    }

    pub fn record(
        &self,
        frame: &Frame,
        [w, h]: [u32; 2],
        command: usize,
        images: &[u64],
        confidence: bool,
    ) -> Result<()> {
        let record = if confidence {
            self.api
                .record_confidence
                .ok_or("NRD history confidence unavailable")?
        } else {
            self.api.record
        };
        if images.len() >= FORMATS.len() + usize::from(confidence)
            // SAFETY: runtime/compute verifies all five image extents and formats.
            // Native image views, if present, follow the five raw image handles.
            && unsafe {
                record(self.handle.as_ptr(), frame, w, h, command, images.as_ptr())
            }
        {
            Ok(())
        } else {
            Err("NRD denoiser recording failed".into())
        }
    }
}
impl Drop for Denoiser {
    fn drop(&mut self) {
        // SAFETY: final owned signal, after all outstanding GPU leases.
        unsafe { (self.api.destroy)(self.handle.as_ptr()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hybrid_denoisers_do_not_silently_ignore_controls_on_legacy_bridges() {
        let mut f = NrdSettings::default();
        assert!(!supported(3, Signal::DiffuseRelax, &f));
        assert!(supported(3, Signal::Specular, &f));
        assert!(supported(4, Signal::DiffuseRelax, &f));
        f.reblur.distance_base = 10.;
        assert!(!supported(4, Signal::Specular, &f));
        assert!(supported(4, Signal::DiffuseRelax, &f));
        assert!(supported(5, Signal::Specular, &f));
        assert!(!supported(5, Signal::DiffuseReblur, &f));
        assert!(supported(6, Signal::DiffuseReblur, &f));
        f.common.range = 10.;
        assert!(!supported(4, Signal::Penumbra, &f));
        assert!(supported(5, Signal::Penumbra, &f));
    }
}
