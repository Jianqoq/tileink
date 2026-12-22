//! Completed-frame upload storage. In-flight frames retain exclusive ownership.
use super::{compute_memory::Arena, upload::Upload};
use ash::vk;

pub(super) struct Staging {
    pub arena: Arena,
    capacity: usize,
    pub direct: bool,
}

fn host() -> vk::MemoryPropertyFlags {
    vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT
}
fn local() -> vk::MemoryPropertyFlags {
    host() | vk::MemoryPropertyFlags::DEVICE_LOCAL
}

// Do not reserve the small secondary host-visible heap on adapters that
// expose only a limited window into VRAM. The actual buffer must also have
// compatible memoryTypeBits, checked in Arena::new.
fn visible_device_heap(memory: &vk::PhysicalDeviceMemoryProperties) -> bool {
    let largest = memory.memory_heaps[..memory.memory_heap_count as usize]
        .iter()
        .filter(|h| h.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL))
        .map(|h| h.size)
        .max();
    let mut found = false;
    for t in &memory.memory_types[..memory.memory_type_count as usize] {
        if t.property_flags.contains(local()) {
            if Some(memory.memory_heaps[t.heap_index as usize].size) != largest {
                return false;
            }
            found = true;
        }
    }
    found
}

impl Staging {
    pub fn prepare(
        device: &ash::Device,
        memory: &vk::PhysicalDeviceMemoryProperties,
        upload: &Upload<'_>,
        cached: &mut Vec<Self>,
        stream: bool,
    ) -> super::Result<Self> {
        if stream
            && visible_device_heap(memory)
            && let Ok(storage) = Self::write(device, memory, upload, cached, true)
        {
            return Ok(storage);
        }
        // Keep the copy path for unsupported, out-of-budget or unmappable heaps.
        Self::write(device, memory, upload, cached, false)
    }

    fn write(
        device: &ash::Device,
        memory: &vk::PhysicalDeviceMemoryProperties,
        upload: &Upload<'_>,
        cached: &mut Vec<Self>,
        direct: bool,
    ) -> super::Result<Self> {
        // Each class reuses the smallest fitting retired slot, or grows an
        // undersized one. A tiny uniform pass must not consume a stream.
        let reusable = cached
            .iter()
            .enumerate()
            .filter(|(_, staging)| staging.direct == direct)
            .min_by_key(|(_, staging)| (staging.capacity < upload.len(), staging.capacity))
            .map(|(index, _)| index);
        let storage = match reusable.map(|index| cached.swap_remove(index)) {
            Some(storage) if storage.capacity >= upload.len() => storage,
            _ => {
                let capacity = upload
                    .len()
                    .checked_next_power_of_two()
                    .ok_or("native Vulkan staging capacity overflow")?;
                let mut usage =
                    vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::UNIFORM_BUFFER;
                if direct {
                    usage |= vk::BufferUsageFlags::STORAGE_BUFFER;
                }
                Self {
                    arena: Arena::new(
                        device,
                        memory,
                        &[capacity as u64],
                        usage,
                        if direct { local() } else { host() },
                    )?,
                    capacity,
                    direct,
                }
            }
        };
        storage.arena.write(upload)?;
        Ok(storage)
    }
}

#[test]
fn visible_device_heap_requires_coherent_access_to_the_full_local_heap() {
    let mut memory = vk::PhysicalDeviceMemoryProperties {
        memory_heap_count: 2,
        memory_type_count: 1,
        ..Default::default()
    };
    for (idx, bytes) in [8_u64 << 30, 256 << 20].into_iter().enumerate() {
        memory.memory_heaps[idx] = vk::MemoryHeap {
            size: bytes,
            flags: vk::MemoryHeapFlags::DEVICE_LOCAL,
        };
    }
    assert!(!visible_device_heap(&memory));
    memory.memory_types[0].property_flags = host();
    assert!(!visible_device_heap(&memory));
    memory.memory_types[0].property_flags = local();
    memory.memory_types[0].heap_index = 1;
    assert!(!visible_device_heap(&memory));
    memory.memory_types[0].heap_index = 0;
    assert!(visible_device_heap(&memory));
}
