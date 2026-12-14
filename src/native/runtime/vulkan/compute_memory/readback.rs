//! Host-coherent readback buffers remain mapped across frames.
//! The fence, not the mapping, determines when CPU reads are valid.
use super::{Arena, Result};
use ash::vk;
use std::{collections::VecDeque, ptr::NonNull};

pub(in crate::native::runtime::vulkan) struct Readback {
    arena: Arena,
    mapped: NonNull<u8>,
}
impl Readback {
    fn capacity(&self) -> u64 {
        self.arena.capacities[0]
    }
    pub fn buffer(&self) -> vk::Buffer {
        self.arena.buffers[0]
    }

    /// Copy just the requested output. Alignment gaps and spare capacity
    /// may still contain bytes from the previous use of this allocation.
    pub fn copy(&self, offset: usize, size: usize) -> Result<Vec<u8>> {
        if offset
            .checked_add(size)
            .is_none_or(|end| end as u64 > self.capacity())
        {
            return Err("Vulkan readback range exceeds capacity".into());
        }
        // SAFETY: The queue has signaled its fence, the arena is coherent
        // and the checked range is inside its live mapping.
        Ok(unsafe { std::slice::from_raw_parts(self.mapped.as_ptr().add(offset), size) }.to_vec())
    }
}
impl Drop for Readback {
    fn drop(&mut self) {
        // SAFETY: Exactly one successful map per arena. The arena field
        // destroys its buffer and frees the memory after this unmap.
        unsafe {
            self.arena.device.unmap_memory(self.arena.memory);
        }
    }
}

#[derive(Default)]
pub(in crate::native::runtime::vulkan) struct Pool {
    idle: VecDeque<Readback>,
    bytes: u64,
}
impl Pool {
    pub fn acquire(
        &mut self,
        device: &ash::Device,
        memory: &vk::PhysicalDeviceMemoryProperties,
        size: usize,
    ) -> Result<Readback> {
        let size = u64::try_from(size)?;
        if let Some((i, _)) = self
            .idle
            .iter()
            .enumerate()
            .filter(|(_, r)| r.capacity() >= size)
            .min_by_key(|(_, r)| r.capacity())
            && let Some(r) = self.idle.remove(i)
        {
            self.bytes -= r.capacity();
            return Ok(r);
        }
        let arena = Arena::new(
            device,
            memory,
            &[size],
            vk::BufferUsageFlags::TRANSFER_DST,
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        )?;
        // SAFETY: One host-visible buffer bound at offset zero spans size
        // bytes. This owner keeps its allocation mapped until Drop.
        let ptr = unsafe { device.map_memory(arena.memory, 0, size, vk::MemoryMapFlags::empty())? };
        let mapped = NonNull::new(ptr.cast::<u8>()).ok_or("null Vulkan readback mapping")?;
        Ok(Readback { arena, mapped })
    }
    pub fn retire(&mut self, r: Readback) {
        const LIMIT: u64 = 32 * 1024 * 1024;
        if r.capacity() > LIMIT {
            return;
        }
        while self.idle.len() >= 64 || self.bytes + r.capacity() > LIMIT {
            if let Some(old) = self.idle.pop_front() {
                self.bytes -= old.capacity();
            }
        }
        self.bytes += r.capacity();
        self.idle.push_back(r);
    }
}
