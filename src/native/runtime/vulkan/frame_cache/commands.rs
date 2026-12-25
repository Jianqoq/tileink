use super::super::*;
use crate::native::{runtime::compute::Pass, shaders::BindingKind};

mod trace;
struct BoundSet {
    pipeline: std::sync::Weak<compute_pipeline::Handles>,
    set: vk::DescriptorSet,
    geometry: std::rc::Weak<()>,
    trace: Option<Box<trace::Recording>>,
}

/// Moves from a frame into its context cache only after a successful fence wait.
/// Pool reset and fence reset must never race an in-flight command buffer.
pub(crate) struct Commands {
    device: ash::Device,
    pool: vk::CommandPool,
    pub descriptors: vk::DescriptorPool,
    pub fence: vk::Fence,
    join: vk::Semaphore,
    pub command: vk::CommandBuffer,
    counts: [u32; 7],
    sets: u32,
    late_bindings: bool,
    bound: Vec<Option<BoundSet>>,
}

impl Commands {
    pub(super) fn prepare(
        device: &ash::Device,
        family: u32,
        passes: &[Pass],
        cached: Option<Self>,
        reuse: bool,
        replay: bool,
    ) -> Result<Self> {
        let mut this = if let Some(cached) = cached {
            // SAFETY: Only completed slots enter the free cache; this owner exclusively resets their command pool and fence.
            unsafe {
                device.reset_command_pool(cached.pool, vk::CommandPoolResetFlags::empty())?;
                device.reset_fences(&[cached.fence])?;
            }
            cached
        } else {
            Self::new(device, family)?
        };
        if !reuse && !passes.is_empty() {
            this.bound.clear();
            this.prepare_descriptors(passes, replay)?;
            if replay
                || passes.iter().any(|p| {
                    p.bindings
                        .iter()
                        .any(|(b, _)| b.kind == BindingKind::Read && b.count > 1)
                })
            {
                this.bound.resize_with(passes.len(), || None);
            }
        }
        Ok(this)
    }

    pub(super) fn compatible(
        &self,
        passes: &[Pass],
        pipelines: &BTreeMap<String, compute_pipeline::Pipeline>,
    ) -> bool {
        !self.bound.is_empty()
            && self.bound.len() == passes.len()
            && self.bound.iter().zip(passes).all(|(old, p)| {
                old.as_ref().is_some_and(|slot| {
                    pipelines.get(p.key()).is_some_and(|pipeline| {
                        std::ptr::eq(slot.pipeline.as_ptr(), std::sync::Arc::as_ptr(pipeline))
                    })
                })
            })
    }

    // One pass index owns one set in a command slot. Only the geometry array
    // can outlive its submission. All other bindings must be rewritten.
    pub(in crate::native::runtime::vulkan) fn descriptor_set(
        &mut self,
        index: usize,
        pipeline: &compute_pipeline::Pipeline,
        geometry: Option<&std::rc::Rc<()>>,
    ) -> Result<(vk::DescriptorSet, bool)> {
        let tag = geometry.map(std::rc::Rc::downgrade).unwrap_or_default();
        if let Some(Some(slot)) = self.bound.get_mut(index) {
            let retained = geometry.is_some() && slot.geometry.ptr_eq(&tag);
            slot.geometry = tag;
            return Ok((slot.set, retained));
        }
        // SAFETY: The pool belongs to this retired command slot. Its layout
        // and descriptor limits were checked before recording.
        let set = unsafe {
            self.device.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(self.descriptors)
                    .set_layouts(&[pipeline.bindings]),
            )?[0]
        };
        if let Some(entry) = self.bound.get_mut(index) {
            *entry = Some(BoundSet {
                pipeline: std::sync::Arc::downgrade(pipeline),
                set,
                geometry: tag,
                trace: None,
            });
        }
        Ok((set, false))
    }

    // Reuse is local to this fence-retired slot. compatible() already checked
    // the pipeline identity, and descriptor_set() rewrites this same set.
    pub(in crate::native::runtime::vulkan) fn replay_trace(
        &mut self,
        index: usize,
        family: u32,
        pipeline: &compute_pipeline::Pipeline,
        grid: [u32; 3],
    ) -> Result<()> {
        let slot = self.bound[index].as_mut().ok_or("missing trace bindings")?;
        let trace = trace::Recording::prepare(
            &mut slot.trace,
            &self.device,
            family,
            pipeline,
            slot.set,
            grid,
        )?;
        // SAFETY: The slot owns both command buffers. Each pass has one
        // dispatch. The next pass rebinds all state after execute_commands.
        unsafe {
            self.device.cmd_execute_commands(self.command, &[trace]);
        }
        Ok(())
    }

    /// This command slot and the binary semaphore are recycled only when
    /// the main queue fence confirms the wait consumed the signal.
    pub(crate) fn join(&mut self) -> Result<vk::Semaphore> {
        if self.join == vk::Semaphore::null() {
            // SAFETY: This slot owns the new semaphore and its live device.
            self.join = unsafe {
                self.device
                    .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)?
            };
        }
        Ok(self.join)
    }
    fn new(device: &ash::Device, family: u32) -> Result<Self> {
        let mut this = Self {
            device: device.clone(),
            pool: vk::CommandPool::null(),
            descriptors: vk::DescriptorPool::null(),
            fence: vk::Fence::null(),
            join: vk::Semaphore::null(),
            command: vk::CommandBuffer::null(),
            counts: [0; 7],
            sets: 0,
            late_bindings: false,
            bound: vec![],
        };
        // SAFETY: The live device and compute queue family define owned command-pool, fence and command-buffer allocations.
        unsafe {
            this.pool = device.create_command_pool(
                &vk::CommandPoolCreateInfo::default().queue_family_index(family),
                None,
            )?;
            this.fence = device.create_fence(&vk::FenceCreateInfo::default(), None)?;
            this.command = device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(this.pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )?[0];
        }
        Ok(this)
    }

    fn prepare_descriptors(&mut self, passes: &[Pass], replay: bool) -> Result<()> {
        let mut counts = [0u32; 7];
        for pass in passes {
            for binding in pass.artifact().bindings {
                let index = match binding.kind {
                    BindingKind::Uniform => 0,
                    BindingKind::Read | BindingKind::Write => 1,
                    BindingKind::Texture
                    | BindingKind::TextureArray
                    | BindingKind::TextureTable => 2,
                    BindingKind::TextureWrite | BindingKind::TextureReadWrite => 3,
                    BindingKind::Sampler => 4,
                    BindingKind::Acceleration => {
                        if pass.partition_key.is_some() {
                            6
                        } else {
                            5
                        }
                    }
                };
                counts[index] = counts[index]
                    .checked_add(binding.count)
                    .ok_or("native Vulkan descriptor count overflow")?;
            }
        }
        let sets = u32::try_from(passes.len())?;
        if self.descriptors != vk::DescriptorPool::null()
            && self.late_bindings == replay
            && sets <= self.sets
            && counts
                .iter()
                .zip(self.counts)
                .all(|(needed, capacity)| *needed <= capacity)
        {
            // SAFETY: The acquired slot is retired; no pending command uses its exclusively owned descriptor pool.
            unsafe {
                self.device.reset_descriptor_pool(
                    self.descriptors,
                    vk::DescriptorPoolResetFlags::empty(),
                )?;
            }
            return Ok(());
        }
        if sets == 0 {
            return Ok(());
        }
        let sets = retained_capacity(self.sets, sets)?;
        for (count, previous) in counts.iter_mut().zip(self.counts) {
            *count = retained_capacity(previous, *count)?;
        }
        let sizes: Vec<_> = [
            vk::DescriptorType::UNIFORM_BUFFER,
            vk::DescriptorType::STORAGE_BUFFER,
            vk::DescriptorType::SAMPLED_IMAGE,
            vk::DescriptorType::STORAGE_IMAGE,
            vk::DescriptorType::SAMPLER,
            vk::DescriptorType::ACCELERATION_STRUCTURE_KHR,
            super::super::ray::partition::TYPE,
        ]
        .into_iter()
        .zip(counts)
        .filter(|(_, count)| *count != 0)
        .map(|(ty, descriptor_count)| vk::DescriptorPoolSize {
            ty,
            descriptor_count,
        })
        .collect();
        // SAFETY: Checked descriptor counts and set capacity determine a pool owned by this command slot.
        unsafe {
            let pool = self.device.create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default()
                    .flags(if replay {
                        vk::DescriptorPoolCreateFlags::UPDATE_AFTER_BIND
                    } else {
                        vk::DescriptorPoolCreateFlags::empty()
                    })
                    .max_sets(sets)
                    .pool_sizes(&sizes),
                None,
            )?;
            self.device.destroy_descriptor_pool(self.descriptors, None);
            self.descriptors = pool;
        }
        self.counts = counts;
        self.sets = sets;
        self.late_bindings = replay;
        Ok(())
    }

    #[cfg(test)]
    pub(in crate::native::runtime::vulkan) const fn handles(
        &self,
    ) -> (vk::CommandPool, vk::DescriptorPool, vk::Fence) {
        (self.pool, self.descriptors, self.fence)
    }
}

impl Drop for Commands {
    fn drop(&mut self) {
        // SAFETY: This slot is retired or unsubmitted; it exclusively owns the descriptor pool, command pool and fence being destroyed.
        unsafe {
            self.device.destroy_descriptor_pool(self.descriptors, None);
            self.device.destroy_command_pool(self.pool, None);
            self.device.destroy_fence(self.fence, None);
            self.device.destroy_semaphore(self.join, None);
        }
    }
}

// Capacity growth must preserve every descriptor class when demand alternates.
fn retained_capacity(previous: u32, needed: u32) -> Result<u32> {
    if needed <= previous {
        return Ok(previous);
    }
    needed
        .checked_next_power_of_two()
        .ok_or_else(|| "native Vulkan descriptor capacity overflow".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alternating_descriptor_demand_preserves_high_water_capacity() -> Result<()> {
        let mut capacities = [0; 3];
        // Set count, storage buffers, sampled images change independently.
        for needed in [[40, 80, 0], [1, 1, 20], [40, 80, 0], [1, 1, 20]] {
            for (capacity, needed) in capacities.iter_mut().zip(needed) {
                *capacity = retained_capacity(*capacity, needed)?;
            }
        }
        assert_eq!(capacities, [64, 128, 32]);
        assert!(retained_capacity(0, u32::MAX).is_err());
        Ok(())
    }
}
