//! Agility 1.620 adds versioned feature checks. windows 0.62 stops at
//! `ID3D12Device14`. Keep this extension local until it has `ID3D12Device16`.
use std::ffi::c_void;
use windows::{
    Win32::Graphics::Direct3D12::*,
    core::{GUID, HRESULT, IUnknown, Interface},
};

#[derive(Clone)]
#[repr(transparent)]
struct Device16(IUnknown);
#[repr(C)]
struct Vtable {
    base: ID3D12Device14_Vtbl,
    // d3d12.h, RegisterTrimNotificationCallback through ResolveQueryData,
    // then GetTextureLayoutCount through DeleteShaderCache.
    device15: [*const c_void; 11],
    device16: [*const c_void; 9],
    check: unsafe extern "system" fn(*mut c_void, D3D12_FEATURE, *mut c_void, u32, u32) -> HRESULT,
}
// SAFETY: the transparent COM wrapper and vtable prefix above match
// ID3D12Device16 through CheckFeatureSupport1 in the 1.620 header.
unsafe impl Interface for Device16 {
    type Vtable = Vtable;
    const IID: GUID = GUID::from_u128(0xb34a50dd_e102_428f_82a0_82294a27bbe6);
}

/// The feature must match the type and size of the supplied record.
pub(super) unsafe fn check<T>(device: &ID3D12Device, feature: D3D12_FEATURE, data: &mut T) -> bool {
    let size = size_of::<T>() as u32;
    let ptr = std::ptr::from_mut(data).cast();
    // SAFETY: callers supply the matching D3D12_FEATURE_DATA record.
    // Device16 first shipped in 1.620, the highest retail SDK we target.
    unsafe {
        if let Ok(d) = device.cast::<Device16>() {
            (d.vtable().check)(d.as_raw(), feature, ptr, size, 620).is_ok()
        } else {
            device.CheckFeatureSupport(feature, ptr, size).is_ok()
        }
    }
}

pub(super) fn ray_tier(device: &ID3D12Device) -> i32 {
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS5::default();
    let mut shader = D3D12_FEATURE_DATA_SHADER_MODEL {
        HighestShaderModel: D3D_SHADER_MODEL_6_5,
    };
    // SAFETY: both tags select the exact query record passed alongside.
    unsafe {
        if check(device, D3D12_FEATURE_D3D12_OPTIONS5, &mut options)
            && options.RaytracingTier.0 >= D3D12_RAYTRACING_TIER_1_1.0
            && check(device, D3D12_FEATURE_SHADER_MODEL, &mut shader)
            && shader.HighestShaderModel.0 >= D3D_SHADER_MODEL_6_5.0
            && device.cast::<ID3D12Device5>().is_ok()
        {
            options.RaytracingTier.0
        } else {
            0
        }
    }
}

/// SM 6.9 exposes the instruction even on devices where it does nothing.
/// windows 0.62 predates `D3D12_FEATURE_DATA_D3D12_OPTIONS22`.
pub(super) fn reorders_threads(device: &ID3D12Device) -> bool {
    #[repr(C)]
    #[derive(Default)]
    struct Options22 {
        actually_reorders: i32,
        byte_offset_views: i32,
        max_dispatch: u32,
        max_mesh_dispatch: u32,
    }
    const OPTIONS22: D3D12_FEATURE = D3D12_FEATURE(65);
    const SM_6_9: D3D_SHADER_MODEL = D3D_SHADER_MODEL(0x69);
    let mut options = Options22::default();
    let mut shader = D3D12_FEATURE_DATA_SHADER_MODEL {
        HighestShaderModel: SM_6_9,
    };
    // SAFETY: both tags select the exact query record passed alongside.
    unsafe {
        check(device, OPTIONS22, &mut options)
            && options.actually_reorders != 0
            && check(device, D3D12_FEATURE_SHADER_MODEL, &mut shader)
            && shader.HighestShaderModel.0 >= SM_6_9.0
    }
}
