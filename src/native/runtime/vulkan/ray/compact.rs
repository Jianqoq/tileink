//! Size reports are only consumed from a frame whose fence has retired.
use super::*;
pub(super) struct Report {
    pool: vk::QueryPool,
    device: ash::Device,
    slots: Vec<usize>,
}
impl Drop for Report {
    fn drop(&mut self) {
        // SAFETY: the frame retains the pool through completion.
        unsafe {
            self.device.destroy_query_pool(self.pool, None);
        }
    }
}
impl Report {
    pub(super) fn new(device: &ash::Device, slots: &[usize]) -> Result<Option<Self>> {
        if slots.is_empty() {
            return Ok(None);
        }
        let info = vk::QueryPoolCreateInfo::default()
            .query_type(vk::QueryType::ACCELERATION_STRUCTURE_COMPACTED_SIZE_KHR)
            .query_count(slots.len() as u32);
        // SAFETY: enabled acceleration structure extension and nonempty range.
        let pool = unsafe { device.create_query_pool(&info, None)? };
        Ok(Some(Self {
            pool,
            device: device.clone(),
            slots: slots.to_vec(),
        }))
    }
}
impl Storage {
    pub(super) fn compact_commands(&self, device: &ash::Device, cmd: vk::CommandBuffer) {
        let copies = self.compact.borrow();
        if copies.is_empty() {
            return;
        }
        for (slot, src) in copies.iter() {
            let dst = &self.bottom[*slot].handle;
            let info = vk::CopyAccelerationStructureInfoKHR::default()
                .src(src.handle.handle)
                .dst(dst.handle)
                .mode(vk::CopyAccelerationStructureModeKHR::COMPACT);
            // SAFETY: immutable source and its own queried compact size.
            unsafe {
                dst.api.cmd_copy_acceleration_structure(cmd, &info);
            }
        }
        let barrier = vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::ACCELERATION_STRUCTURE_WRITE_KHR)
            .dst_access_mask(vk::AccessFlags::ACCELERATION_STRUCTURE_READ_KHR);
        let stage = vk::PipelineStageFlags::ACCELERATION_STRUCTURE_BUILD_KHR;
        // SAFETY: publish all destination BLAS before reading them in TLAS.
        unsafe {
            device.cmd_pipeline_barrier(
                cmd,
                stage,
                stage,
                vk::DependencyFlags::empty(),
                &[barrier],
                &[],
                &[],
            );
        }
    }
    pub(super) fn report_sizes(&self, device: &ash::Device, cmd: vk::CommandBuffer) {
        let report = self.report.borrow();
        let Some(r) = report.as_ref() else {
            return;
        };
        let handles: Vec<_> = r
            .slots
            .iter()
            .map(|&i| self.bottom[i].handle.handle)
            .collect();
        // SAFETY: a dedicated query per fresh BLAS after the build barriers.
        unsafe {
            device.cmd_reset_query_pool(cmd, r.pool, 0, handles.len() as u32);
            self.bottom[r.slots[0]]
                .handle
                .api
                .cmd_write_acceleration_structures_properties(
                    cmd,
                    &handles,
                    vk::QueryType::ACCELERATION_STRUCTURE_COMPACTED_SIZE_KHR,
                    r.pool,
                    0,
                );
        }
    }
    pub(in crate::native::runtime::vulkan) fn retire(&self) -> Result<()> {
        self.release_cluster_positions();
        self.compact.borrow_mut().clear();
        if let Some(r) = self.report.take() {
            let mut sizes = vec![0u64; r.slots.len()];
            // SAFETY: retire runs only after successful fence completion.
            unsafe {
                r.device.get_query_pool_results(
                    r.pool,
                    0,
                    &mut sizes,
                    vk::QueryResultFlags::TYPE_64,
                )?;
            }
            for (slot, n) in r.slots.iter().zip(sizes) {
                self.bottom[*slot].compact_size.set(Some(n));
            }
        }
        Ok(())
    }
}
