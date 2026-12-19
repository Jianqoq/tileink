use super::{Object, Result};
use objc2_metal::*;
use std::ptr::NonNull;

pub(super) fn buffer(
    device: &ProtocolDevice,
    size: usize,
    options: MTLResourceOptions,
) -> Result<Object<dyn MTLBuffer>> {
    if size == 0 || size > device.maxBufferLength() {
        return Err("Metal buffer size exceeds device limit".into());
    }
    device
        .newBufferWithLength_options(
            size,
            options | MTLResourceOptions::HazardTrackingModeTracked,
        )
        .ok_or_else(|| "Metal buffer allocation failed".into())
}
type ProtocolDevice = objc2::runtime::ProtocolObject<dyn MTLDevice>;
pub(super) fn upload(device: &ProtocolDevice, bytes: &[u8]) -> Result<Object<dyn MTLBuffer>> {
    if bytes.is_empty() || bytes.len() > device.maxBufferLength() {
        return Err("Metal upload exceeds device limit".into());
    }
    // SAFETY: the input slice is initialized and copied synchronously by Metal.
    unsafe {
        device.newBufferWithBytes_length_options(
            NonNull::from(bytes).cast(),
            bytes.len(),
            MTLResourceOptions::StorageModeShared,
        )
    }
    .ok_or_else(|| "Metal staging allocation failed".into())
}
pub(super) fn texture(
    device: &ProtocolDevice,
    size: [u32; 2],
    layers: u32,
    array: bool,
) -> Result<Object<dyn MTLTexture>> {
    texture_format(
        device,
        size,
        layers,
        array,
        crate::ShaderTextureFormat::Rgba8Unorm,
        None,
    )
}
fn compressed(format: crate::scene3d::pbr::BlockFormat) -> MTLPixelFormat {
    use crate::scene3d::pbr::BlockFormat as F;
    match format {
        F::Bc1Rgb | F::Bc1Rgba => MTLPixelFormat::BC1_RGBA,
        F::Bc2 => MTLPixelFormat::BC2_RGBA,
        F::Bc3 => MTLPixelFormat::BC3_RGBA,
        F::Bc4 => MTLPixelFormat::BC4_RUnorm,
        F::Bc4Signed => MTLPixelFormat::BC4_RSnorm,
        F::Bc5 => MTLPixelFormat::BC5_RGUnorm,
        F::Bc5Signed => MTLPixelFormat::BC5_RGSnorm,
        F::Bc6h => MTLPixelFormat::BC6H_RGBUfloat,
        F::Bc6hSigned => MTLPixelFormat::BC6H_RGBFloat,
        F::Bc7 => MTLPixelFormat::BC7_RGBAUnorm,
        F::Etc2Rgb => MTLPixelFormat::ETC2_RGB8,
        F::Etc2RgbA1 => MTLPixelFormat::ETC2_RGB8A1,
        F::Etc2Rgba => MTLPixelFormat::EAC_RGBA8,
        F::EacR => MTLPixelFormat::EAC_R11Unorm,
        F::EacRSigned => MTLPixelFormat::EAC_R11Snorm,
        F::EacRg => MTLPixelFormat::EAC_RG11Unorm,
        F::EacRgSigned => MTLPixelFormat::EAC_RG11Snorm,
        F::Astc4x4 => MTLPixelFormat::ASTC_4x4_LDR,
        F::Astc5x4 => MTLPixelFormat::ASTC_5x4_LDR,
        F::Astc5x5 => MTLPixelFormat::ASTC_5x5_LDR,
        F::Astc6x5 => MTLPixelFormat::ASTC_6x5_LDR,
        F::Astc6x6 => MTLPixelFormat::ASTC_6x6_LDR,
        F::Astc8x5 => MTLPixelFormat::ASTC_8x5_LDR,
        F::Astc8x6 => MTLPixelFormat::ASTC_8x6_LDR,
        F::Astc8x8 => MTLPixelFormat::ASTC_8x8_LDR,
        F::Astc10x5 => MTLPixelFormat::ASTC_10x5_LDR,
        F::Astc10x6 => MTLPixelFormat::ASTC_10x6_LDR,
        F::Astc10x8 => MTLPixelFormat::ASTC_10x8_LDR,
        F::Astc10x10 => MTLPixelFormat::ASTC_10x10_LDR,
        F::Astc12x10 => MTLPixelFormat::ASTC_12x10_LDR,
        F::Astc12x12 => MTLPixelFormat::ASTC_12x12_LDR,
    }
}
pub(super) fn texture_format(
    device: &ProtocolDevice,
    size: [u32; 2],
    layers: u32,
    array: bool,
    format: crate::ShaderTextureFormat,
    blocks: Option<crate::scene3d::pbr::BlockFormat>,
) -> Result<Object<dyn MTLTexture>> {
    if size.contains(&0)
        || size.iter().any(|&n| n > 16384)
        || layers == 0
        || layers > 2048
        || (!array && layers != 1)
    {
        return Err("Metal texture dimensions exceed supported limits".into());
    }
    let descriptor = MTLTextureDescriptor::new();
    descriptor.setTextureType(if array {
        MTLTextureType::Type2DArray
    } else {
        MTLTextureType::Type2D
    });
    descriptor.setPixelFormat(if let Some(blocks) = blocks {
        compressed(blocks)
    } else {
        match format {
            crate::ShaderTextureFormat::Rgba8Unorm => MTLPixelFormat::RGBA8Unorm,
            crate::ShaderTextureFormat::R32Float => MTLPixelFormat::R32Float,
            crate::ShaderTextureFormat::Rg16Float => MTLPixelFormat::RG16Float,
            crate::ShaderTextureFormat::Rgb10a2Unorm => MTLPixelFormat::RGB10A2Unorm,
            crate::ShaderTextureFormat::Rgba16Float => MTLPixelFormat::RGBA16Float,
            crate::ShaderTextureFormat::Rgba32Float => MTLPixelFormat::RGBA32Float,
        }
    });
    // SAFETY: dimensions were checked against the supported Metal family limits.
    unsafe {
        descriptor.setWidth(size[0] as usize);
        descriptor.setHeight(size[1] as usize);
        descriptor.setArrayLength(layers as usize);
    }
    descriptor.setStorageMode(MTLStorageMode::Private);
    descriptor.setUsage(if blocks.is_some() {
        MTLTextureUsage::ShaderRead
    } else {
        MTLTextureUsage::ShaderRead | MTLTextureUsage::ShaderWrite | MTLTextureUsage::RenderTarget
    });
    device
        .newTextureWithDescriptor(&descriptor)
        .ok_or_else(|| "Metal texture allocation failed".into())
}
pub(super) const fn size(value: [u32; 3]) -> MTLSize {
    MTLSize {
        width: value[0] as usize,
        height: value[1] as usize,
        depth: value[2] as usize,
    }
}
pub(super) const fn origin(value: [u32; 2]) -> MTLOrigin {
    MTLOrigin {
        x: value[0] as usize,
        y: value[1] as usize,
        z: 0,
    }
}
