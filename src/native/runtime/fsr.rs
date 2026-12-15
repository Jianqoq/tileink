//! `FidelityFX` SDK 1.1.4 public C ABI (`ffx_api.h`, `ffx_upscale.h`).
//! Use the pinned API directly. No AMD loader, driver override or
//! process-wide device ownership. Each view owns its own history.
use super::{Device, Frame, Result};
use std::{ffi::c_void, ptr};
type Handle = *mut c_void;
type Create = unsafe extern "C" fn(*mut Handle, *mut CreateDesc, Handle) -> u32;
type Dispatch = unsafe extern "C" fn(*mut Handle, &DispatchDesc) -> u32;
type Destroy = unsafe extern "C" fn(*mut Handle, Handle) -> u32;

#[repr(C)]
struct Header {
    kind: u64,
    next: Handle,
}
#[repr(C)]
struct Backend {
    header: Header,
    device: usize,
    // The DX12 descriptor ends here. Vulkan also requires these two handles.
    physical: usize,
    get_proc: usize,
}
#[repr(C)]
struct CreateDesc {
    header: Header,
    flags: u32,
    input: [u32; 2],
    output: [u32; 2],
    log: Handle,
}
#[derive(Default)]
#[repr(C)]
struct Resource {
    image: u64,
    kind: u32,
    format: u32,
    size: [u32; 2],
    depth: u32,
    mips: u32,
    flags: u32,
    usage: u32,
    state: u32,
}
#[repr(C)]
struct DispatchDesc {
    header: Header,
    command: usize,
    color: Resource,
    depth: Resource,
    motion: Resource,
    exposure: Resource,
    reactive: Resource,
    composition: Resource,
    output: Resource,
    jitter: [f32; 2],
    scale: [f32; 2],
    input_size: [u32; 2],
    display_size: [u32; 2],
    sharpen: bool,
    sharpness: f32,
    milliseconds: f32,
    pre_exposure: f32,
    reset: bool,
    near: f32,
    far: f32,
    fov: f32,
    meters: f32,
    flags: u32,
}
struct Api {
    #[cfg(all(
        windows,
        target_pointer_width = "64",
        any(feature = "dx12", feature = "vulkan")
    ))]
    _module: libloading::Library,
    create: Create,
    dispatch: Dispatch,
    destroy: Destroy,
}
#[cfg(all(
    windows,
    target_pointer_width = "64",
    any(feature = "dx12", feature = "vulkan")
))]
fn api(vulkan: bool) -> Option<&'static Api> {
    use std::sync::OnceLock;
    static VK: OnceLock<Option<Api>> = OnceLock::new();
    static DX: OnceLock<Option<Api>> = OnceLock::new();
    (if vulkan { &VK } else { &DX })
        .get_or_init(|| {
            let dir = std::env::var_os("TILEINK_FSR_DIR")
                .map(std::path::PathBuf::from)
                .or_else(|| Some(std::env::current_exe().ok()?.parent()?.to_owned()))?;
            if !dir.is_absolute() {
                return None;
            }
            let path = dir.join(if vulkan {
                "tileink_fsr_vk.dll"
            } else {
                "amd_fidelityfx_dx12.dll"
            });
            if !path.is_file() {
                return None;
            }
            // SAFETY: absolute application-owned DLL path, SDK ABI pinned by
            // install_fsr.ps1. The library stays resident for all live queues.
            unsafe {
                let lib = libloading::Library::new(path).ok()?;
                Some(Api {
                    create: *lib.get(b"ffxCreateContext").ok()?,
                    dispatch: *lib.get(b"ffxDispatch").ok()?,
                    destroy: *lib.get(b"ffxDestroyContext").ok()?,
                    _module: lib,
                })
            }
        })
        .as_ref()
}
#[cfg(not(all(
    windows,
    target_pointer_width = "64",
    any(feature = "dx12", feature = "vulkan")
)))]
fn api(_: bool) -> Option<&'static Api> {
    None
}

pub(super) struct Upscaler {
    context: Handle,
    api: &'static Api,
    input: [u32; 2],
    output: [u32; 2],
    vulkan: bool,
}
impl Upscaler {
    pub fn new(d: &Device, input: [u32; 2], output: [u32; 2]) -> Option<Self> {
        let vulkan = d.instance != 0;
        if vulkan && d.get_proc == 0 {
            return None;
        }
        let api = api(vulkan)?;
        let mut backend = Backend {
            header: Header {
                kind: if vulkan { 3 } else { 2 },
                next: ptr::null_mut(),
            },
            device: d.logical,
            physical: d.physical,
            get_proc: d.get_proc,
        };
        const HDR_REVERSED_AUTO_EXPOSURE: u32 = 1 | 8 | 32;
        let mut desc = CreateDesc {
            header: Header {
                kind: 0x10000,
                next: ptr::from_mut(&mut backend).cast(),
            },
            flags: HDR_REVERSED_AUTO_EXPOSURE,
            input,
            output,
            log: ptr::null_mut(),
        };
        let mut context = ptr::null_mut();
        // SAFETY: both descriptors are borrowed for this call. NativeContext
        // owns the device and all in-flight command buffers retain the session.
        let result = unsafe { (api.create)(&raw mut context, &raw mut desc, ptr::null_mut()) };
        (result == 0 && !context.is_null()).then(|| Self {
            context,
            api,
            input,
            output,
            vulkan,
        })
    }
    pub fn record(&self, command: usize, images: &[u64], frame: &Frame) -> Result<()> {
        // Tileink binds all Vulkan storage images in GENERAL. The DX12 path
        // transitions inputs to NON_PIXEL_SHADER_RESOURCE and output to UAV.
        let resource = |i: usize| Resource {
            image: images[i],
            kind: 2,
            format: 4,
            size: if i == 8 { self.output } else { self.input },
            depth: 1,
            mips: 1,
            flags: 0,
            usage: 2,
            state: if i == 8 || self.vulkan { 2 } else { 4 },
        };
        let [near, far, fov, ms, ..] = frame.current.projection;
        let desc = DispatchDesc {
            header: Header {
                kind: 0x10001,
                next: ptr::null_mut(),
            },
            command,
            color: resource(6),
            depth: resource(2),
            motion: resource(0),
            output: resource(8),
            exposure: Resource::default(),
            reactive: Resource::default(),
            composition: Resource::default(),
            jitter: frame.current.jitter,
            scale: self.input.map(|v| v as f32),
            input_size: self.input,
            display_size: self.output,
            sharpen: true,
            sharpness: 0.3,
            milliseconds: ms,
            pre_exposure: 1.,
            reset: frame.index == 0,
            near: far,
            far: near,
            fov,
            meters: 1.,
            flags: 0,
        };
        let mut handle = self.context;
        // SAFETY: validated single-layer RGBA16F textures, same device and
        // command list. The SDK restores the declared states on completion.
        let status = unsafe { (self.api.dispatch)(&raw mut handle, &desc) };
        if status != 0 {
            return Err(format!("FidelityFX dispatch failed ({status})").into());
        }
        Ok(())
    }
}
impl Drop for Upscaler {
    fn drop(&mut self) {
        // SAFETY: the last lease is retired by the submission fence.
        unsafe {
            (self.api.destroy)(&raw mut self.context, ptr::null_mut());
        }
    }
}
#[test]
#[cfg(target_pointer_width = "64")]
fn fidelityfx_v1_1_4_abi_layout() {
    assert_eq!(size_of::<Resource>(), 48);
    assert_eq!(size_of::<CreateDesc>(), 48);
    assert_eq!(std::mem::offset_of!(DispatchDesc, output), 312);
    assert_eq!(std::mem::offset_of!(DispatchDesc, near), 412);
    assert_eq!(size_of::<DispatchDesc>(), 432);
}

#[test]
fn imported_vulkan_without_fsr_extensions_never_enters_sdk() {
    let d = Device {
        instance: 1,
        ..Default::default()
    };
    assert!(Upscaler::new(&d, [1920, 1080], [1920, 1080]).is_none());
}
