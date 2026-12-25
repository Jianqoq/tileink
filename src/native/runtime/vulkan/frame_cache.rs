use super::{compute_memory::Arena, staging::Staging, *};

mod commands;
pub(super) mod images;
pub(super) use commands::Commands;

#[derive(Default)]
pub(super) struct Cache {
    pub(super) images: images::Images,
    pub(super) statistics: super::statistics::Pools,
    pub(super) queries: super::timing::Queries,
    pub(super) readbacks: super::compute_memory::readback::Pool,
    pub(super) samplers: super::compute_sampler::Cache,
    pub staging: Vec<Staging>,
    storage: Vec<Arena>,
    pub(super) commands: Vec<Commands>,
}

// Bulk uploads and initial spatial sorting can leave very large temporary
// buffers in a slot that only needs counters during animation. Wait for
// repeated underuse so alternating large/small passes retain their arena.
fn trim_storage(uses: &mut u8, cached: &[u64], request: &[u64]) -> bool {
    const MIN_WASTE: u64 = 8 * 1024 * 1024;
    let bytes = cached.iter().sum::<u64>();
    let needed = request.iter().sum::<u64>();
    if bytes.saturating_sub(needed) < MIN_WASTE || needed > bytes / 4 {
        *uses = 0;
        return false;
    }
    *uses += 1;
    *uses >= 3
}

impl Cache {
    pub(super) fn acquire_commands(
        &mut self,
        device: &ash::Device,
        family: u32,
        passes: &[super::super::compute::Pass],
        pipelines: &BTreeMap<String, compute_pipeline::Pipeline>,
    ) -> Result<Commands> {
        // Empty batches can reuse command storage without hiding a descriptor pool
        // needed by the next draw. All candidates have completed their fence wait.
        let matched = self
            .commands
            .iter()
            .rposition(|c| c.compatible(passes, pipelines));
        let preferred = matched
            .or_else(|| {
                self.commands.iter().rposition(|commands| {
                    (commands.descriptors == vk::DescriptorPool::null()) == passes.is_empty()
                })
            })
            .or_else(|| self.commands.len().checked_sub(1));
        let cached = preferred.map(|index| self.commands.swap_remove(index));
        let replay = matched.is_none() && passes.iter().any(|p| pipelines[p.key()].replay_trace);
        Commands::prepare(device, family, passes, cached, matched.is_some(), replay)
    }

    pub(super) fn acquire_storage(
        &mut self,
        device: &ash::Device,
        memory: &vk::PhysicalDeviceMemoryProperties,
        sizes: &[u64],
    ) -> Result<Arena> {
        // An empty batch must not consume and discard a useful completed arena.
        let mut cached = if sizes.is_empty() {
            None
        } else {
            self.storage.pop()
        };
        if let Some(arena) = &mut cached
            && trim_storage(&mut arena.small_uses, &arena.capacities, sizes)
        {
            cached = None;
        }
        let cached = match cached {
            Some(arena)
                if arena.capacities.len() >= sizes.len()
                    && arena
                        .capacities
                        .iter()
                        .zip(sizes)
                        .all(|(capacity, size)| capacity >= size) =>
            {
                return Ok(arena);
            }
            cached => cached,
        };
        let capacities = sizes
            .iter()
            .enumerate()
            .map(|(index, size)| {
                let required = size
                    .checked_next_power_of_two()
                    .ok_or("Vulkan storage capacity overflow")?;
                Ok(cached
                    .as_ref()
                    .and_then(|arena| arena.capacities.get(index))
                    .copied()
                    .unwrap_or(0)
                    .max(required))
            })
            .collect::<Result<Vec<_>>>()?;
        Arena::new(
            device,
            memory,
            &capacities,
            vk::BufferUsageFlags::STORAGE_BUFFER
                | vk::BufferUsageFlags::INDIRECT_BUFFER
                | vk::BufferUsageFlags::UNIFORM_BUFFER
                | vk::BufferUsageFlags::TRANSFER_SRC
                | vk::BufferUsageFlags::TRANSFER_DST,
            vk::MemoryPropertyFlags::DEVICE_LOCAL,
        )
    }

    /// Called only after a successful fence wait. Unknown or rejected submissions
    /// never return their owners here. Retain every retired slot for pipeline refill.
    pub(super) fn retire_storage(&mut self, arena: Arena) {
        if !arena.buffers.is_empty() {
            self.storage.push(arena);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::trim_storage;
    #[test]
    fn sustained_underuse_releases_bulk_storage_only() {
        let mut uses = 0;
        for _ in 0..8 {
            assert!(!trim_storage(&mut uses, &[64 << 20], &[4]));
            assert!(!trim_storage(&mut uses, &[64 << 20], &[24 << 20]));
            assert!(!trim_storage(&mut uses, &[1024], &[16]));
        }
        for expected in [false, false, true] {
            assert_eq!(
                trim_storage(&mut uses, &[64 << 20, 2048], &[16, 2048]),
                expected
            );
        }
    }
}
