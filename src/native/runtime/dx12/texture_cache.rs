//! Transient uncompressed images have one mip, one sample, and UAV support.
//! Exact shape and format therefore determine the complete resource descriptor.
//! Only full uploads reach this pool. Imported and persistent images stay external.
use super::{
    Result,
    compute_texture::{self, TextureLayout},
};
use crate::native::runtime::compute::Texture;
use windows::Win32::Graphics::Direct3D12::*;

#[derive(Clone, Copy, PartialEq)]
struct Key {
    size: [u32; 2],
    layers: u32,
    format: crate::ShaderTextureFormat,
}

#[derive(Clone)]
pub(super) struct Image {
    pub(super) resource: ID3D12Resource,
    pub(super) layout: TextureLayout,
    key: Key,
    bytes: u64,
}

#[derive(Clone, Default)]
pub(super) struct Pool {
    idle: std::collections::VecDeque<Image>,
    bytes: u64,
}

impl Pool {
    pub(super) fn acquire(&mut self, device: &ID3D12Device, input: &Texture) -> Result<Image> {
        let key = Key {
            size: input.size,
            layers: input.layers,
            format: input.format,
        };
        if let Some(i) = self.idle.iter().rposition(|image| image.key == key)
            && let Some(image) = self.idle.remove(i)
        {
            self.bytes -= image.bytes;
            return Ok(image);
        }
        let resource = compute_texture::allocate(
            device,
            key.size,
            key.layers,
            key.format,
            None,
            D3D12_RESOURCE_STATE_COPY_DEST,
        )?;
        // SAFETY: This immutable descriptor comes from the same live device.
        let (desc, bytes) = unsafe {
            let desc = resource.GetDesc();
            (
                desc,
                device.GetResourceAllocationInfo(0, &[desc]).SizeInBytes,
            )
        };
        Ok(Image {
            resource,
            layout: TextureLayout::new(device, &desc)?,
            key,
            bytes,
        })
    }
    pub(super) fn retire(&mut self, image: Image) {
        // Charge actual device allocations, including alignment of tiny tables.
        const LIMIT: u64 = 64 * 1024 * 1024;
        if image.bytes > LIMIT {
            return;
        }
        while self.idle.len() >= 128 || self.bytes + image.bytes > LIMIT {
            if let Some(old) = self.idle.pop_front() {
                self.bytes -= old.bytes;
            }
        }
        self.bytes += image.bytes;
        self.idle.push_back(image);
    }
}
