//! One device-local allocation and view per transient image. A completed
//! upload is eligible for reuse only when every layer will be overwritten.
use super::super::{Result, compute_texture::Image};
use crate::native::runtime::compute::Texture;
use ash::vk;
use std::{collections::VecDeque, rc::Rc};

#[derive(PartialEq)]
struct Key {
    size: [u32; 2],
    layers: u32,
    array: bool,
    format: crate::ShaderTextureFormat,
}

pub(in crate::native::runtime::vulkan) struct Lease {
    key: Key,
    pub image: Rc<Image>,
}

#[derive(Default)]
pub(in crate::native::runtime::vulkan) struct Images {
    device: Option<Rc<ash::Device>>,
    idle: VecDeque<Lease>,
    bytes: u64,
}

impl Images {
    pub fn acquire(
        &mut self,
        device: &ash::Device,
        memory: &vk::PhysicalDeviceMemoryProperties,
        texture: &Texture,
    ) -> Result<Lease> {
        debug_assert!(texture.persistent.is_none());
        let key = Key {
            size: texture.size,
            layers: texture.layers,
            array: texture.array,
            format: texture.format,
        };
        if let Some(i) = self.idle.iter().rposition(|entry| entry.key == key)
            && let Some(entry) = self.idle.remove(i)
        {
            self.bytes -= entry.image.allocation_size;
            // The old contents are dead, even if readback left the last use
            // in TRANSFER_SRC_OPTIMAL. The upload covers the entire range.
            entry.image.current_layout.set(vk::ImageLayout::UNDEFINED);
            return Ok(entry);
        }
        let shared = self.device.get_or_insert_with(|| Rc::new(device.clone()));
        Ok(Lease {
            key,
            image: Rc::new(Image::new(shared, memory, texture)?),
        })
    }

    pub fn retire(&mut self, leases: Vec<Lease>) {
        const LIMIT: u64 = 64 * 1024 * 1024;
        for lease in leases {
            let bytes = lease.image.allocation_size;
            if bytes > LIMIT {
                continue;
            }
            while self.idle.len() >= 128 || self.bytes + bytes > LIMIT {
                if let Some(old) = self.idle.pop_front() {
                    self.bytes -= old.image.allocation_size;
                }
            }
            self.bytes += bytes;
            self.idle.push_back(lease);
        }
    }
}
