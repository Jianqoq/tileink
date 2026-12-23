//! A submission owns three memory blocks, not one allocation per logical buffer.
use super::super::Result;
use ash::vk;

pub struct Arena {
    pub(super) capacities: Vec<u64>,
    pub(super) small_uses: u8,
    device: ash::Device,
    pub buffers: Vec<vk::Buffer>,
    memory: vk::DeviceMemory,
    tracking: Option<super::super::allocations::Lease>,
}
impl Arena {
    pub fn new(
        device: &ash::Device,
        properties: &vk::PhysicalDeviceMemoryProperties,
        sizes: &[u64],
        usage: vk::BufferUsageFlags,
        flags: vk::MemoryPropertyFlags,
    ) -> Result<Self> {
        let mut this = Self {
            capacities: sizes.to_vec(),
            small_uses: 0,
            device: device.clone(),
            buffers: Vec::new(),
            memory: vk::DeviceMemory::null(),
            tracking: None,
        };
        if sizes.is_empty() {
            return Ok(this);
        }
        // SAFETY: Checked sizes, offsets and memory-type compatibility determine allocations; this owner retains all buffers and bound memory.
        unsafe {
            let mut offsets = Vec::new();
            let mut total = 0u64;
            let mut bits = u32::MAX;
            for &size in sizes {
                let buffer = device.create_buffer(
                    &vk::BufferCreateInfo::default()
                        .size(size)
                        .usage(usage)
                        .sharing_mode(vk::SharingMode::EXCLUSIVE),
                    None,
                )?;
                this.buffers.push(buffer);
                let requirements = device.get_buffer_memory_requirements(buffer);
                bits &= requirements.memory_type_bits;
                total = align(total, requirements.alignment)?;
                offsets.push(total);
                total = total
                    .checked_add(requirements.size)
                    .ok_or("native Vulkan arena size overflow")?;
            }
            // CPU reads of a large image on write-combined upload memory
            // are very slow. Prefer cached memory only on readback arenas,
            // retaining the coherent fallback when no cached type fits.
            let readback = usage == vk::BufferUsageFlags::TRANSFER_DST
                && flags.contains(vk::MemoryPropertyFlags::HOST_VISIBLE);
            let index = (0..properties.memory_type_count)
                .filter(|i| {
                    bits & (1 << i) != 0
                        && properties.memory_types[*i as usize]
                            .property_flags
                            .contains(flags)
                })
                .min_by_key(|&i| {
                    readback
                        && !properties.memory_types[i as usize]
                            .property_flags
                            .contains(vk::MemoryPropertyFlags::HOST_CACHED)
                })
                .ok_or("native Vulkan memory type unavailable")?;
            let mut address = vk::MemoryAllocateFlagsInfo::default()
                .flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
            let mut allocation = vk::MemoryAllocateInfo::default()
                .allocation_size(total)
                .memory_type_index(index);
            if usage.contains(vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS) {
                allocation = allocation.push_next(&mut address);
            }
            this.memory = device.allocate_memory(&allocation, None)?;
            use crate::native::runtime::allocations::{self, AllocationKind as Kind};
            let heap = properties.memory_types[index as usize].heap_index as usize;
            let local = properties.memory_heaps[heap]
                .flags
                .contains(vk::MemoryHeapFlags::DEVICE_LOCAL);
            let kind = if usage.contains(vk::BufferUsageFlags::ACCELERATION_STRUCTURE_STORAGE_KHR) {
                Kind::Acceleration
            } else if flags.contains(vk::MemoryPropertyFlags::HOST_VISIBLE) {
                if usage.contains(vk::BufferUsageFlags::TRANSFER_DST) {
                    Kind::Readback
                } else {
                    Kind::Upload
                }
            } else {
                Kind::Buffer
            };
            this.tracking = allocations::vk(device, total, kind, local, [0; 3], &offsets, sizes);
            for (&buffer, &offset) in this.buffers.iter().zip(&offsets) {
                device.bind_buffer_memory(buffer, this.memory, offset)?;
            }
        }
        Ok(this)
    }
    /// Staging arenas contain exactly one host-coherent buffer at memory offset zero.
    pub(super) fn write_geometry(
        &self,
        offset: usize,
        data: &super::super::graphics::mesh::Payload<'_>,
    ) -> Result<()> {
        let end = offset
            .checked_add(data.len)
            .ok_or("geometry upload overflow")? as u64;
        if self.capacities.len() != 1 || end > self.capacities[0] {
            return Err("geometry upload outside staging page".into());
        }
        // SAFETY: one host-coherent buffer at offset zero. Map its populated
        // prefix so the mapping itself meets the device alignment requirement.
        unsafe {
            let pointer =
                self.device
                    .map_memory(self.memory, 0, end, vk::MemoryMapFlags::empty())?;
            data.copy_to(pointer.cast::<u8>().add(offset));
            self.device.unmap_memory(self.memory);
        }
        Ok(())
    }
    pub(super) fn write(&self, upload: &super::upload::Upload<'_>) -> Result<()> {
        // SAFETY: The host-coherent allocation contains the upload length; mapping owns the destination range until the copy is complete.
        unsafe {
            let pointer = self.device.map_memory(
                self.memory,
                0,
                upload.len() as u64,
                vk::MemoryMapFlags::empty(),
            )?;
            upload.copy_to(pointer.cast());
            self.device.unmap_memory(self.memory);
        }
        Ok(())
    }
}

pub(super) mod readback;
impl Drop for Arena {
    fn drop(&mut self) {
        // SAFETY: No pending frame references this owner; buffers are destroyed before their exclusively owned bound memory is freed.
        unsafe {
            for buffer in self.buffers.drain(..) {
                self.device.destroy_buffer(buffer, None);
            }
            self.device.free_memory(self.memory, None);
        }
    }
}
pub fn align(value: u64, alignment: u64) -> Result<u64> {
    let mask = alignment
        .checked_sub(1)
        .filter(|_| alignment.is_power_of_two())
        .ok_or("invalid native buffer alignment")?;
    Ok(value
        .checked_add(mask)
        .ok_or("native buffer alignment overflow")?
        & !mask)
}
#[test]
fn arena_alignment_checks_overflow() {
    assert_eq!(align(257, 256).unwrap(), 512);
    assert!(align(u64::MAX, 256).is_err());
    assert!(align(1, 0).is_err());
    assert!(align(1, 3).is_err());
}
