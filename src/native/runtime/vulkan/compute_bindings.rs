//! Vulkan descriptor writes are kept separate from command recording and transfers.
use super::*;
use crate::native::runtime::compute::Pass;

impl Frame {
    #[allow(
        clippy::expect_used,
        reason = "Batch reflection validates every external binding; internal bindings have a planned upload arena"
    )]
    pub(super) fn write_bindings(
        &self,
        batch: &ComputeBatch,
        pass: &Pass,
        set: vk::DescriptorSet,
        grid_offset: u64,
        retained_geometry: bool,
        partial_geometry: bool,
    ) -> Result<()> {
        let device = &self.device;
        let gpu = &self.resources;
        // SAFETY: Validated reflection and resource indices determine same-device descriptor writes; backing arrays and resource owners remain live.
        unsafe {
            for binding in pass.artifact().bindings {
                let id = if binding.internal {
                    None
                } else {
                    Some(
                        pass.bindings
                            .iter()
                            .find(|(b, _)| b.slot == binding.slot)
                            .expect("Validated bindings and upload planning provide this reflected resource")
                            .1,
                    )
                };
                if binding.kind == BindingKind::Read && binding.count > 1 {
                    let id = id.ok_or("missing geometry table")?;
                    let GpuResource::Acceleration(map) = &gpu[id.index()] else {
                        return Err("invalid geometry table".into());
                    };
                    if map.meshes.is_empty() {
                        return Err("empty geometry table".into());
                    }
                    if retained_geometry {
                        continue;
                    }
                    // Only the three views of each resident mesh can be indexed.
                    // Do not upload thousands of dummy descriptors for spare slots.
                    let count = if partial_geometry {
                        3 * map.meshes.len()
                    } else {
                        binding.count as usize
                    };
                    let views: Vec<_> = (0..count)
                        .map(|i| {
                            let index = (i / 3).min(map.meshes.len() - 1);
                            let mesh = &map.meshes[index];
                            let (arena, offset, len) = if i % 3 == 2
                                && let Some(p) = &map.poses[index]
                            {
                                (p.buffer(), 0, p.buffer().capacities[0])
                            } else {
                                let (buffer, start, bytes) = mesh.view(i % 3 == 1);
                                (buffer, start, u64::from(bytes))
                            };
                            vk::DescriptorBufferInfo::default()
                                .buffer(arena.buffers[0])
                                .offset(offset)
                                .range(len)
                        })
                        .collect();
                    device.update_descriptor_sets(
                        &[vk::WriteDescriptorSet::default()
                            .dst_set(set)
                            .dst_binding(binding.slot)
                            .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                            .buffer_info(&views)],
                        &[],
                    );
                    continue;
                }
                if binding.kind == BindingKind::Acceleration {
                    let id = id.ok_or("missing acceleration structure")?;
                    let GpuResource::Acceleration(map) = &gpu[id.index()] else {
                        return Err("invalid acceleration structure".into());
                    };
                    if let Some(ops) = map.ops() {
                        ops.bind(device, set, binding.slot);
                        continue;
                    }
                    let handles = [map.top().ok_or("missing top level")?];
                    let mut descriptor = vk::WriteDescriptorSetAccelerationStructureKHR::default()
                        .acceleration_structures(&handles);
                    let write = vk::WriteDescriptorSet::default()
                        .dst_set(set)
                        .dst_binding(binding.slot)
                        .descriptor_count(1)
                        .descriptor_type(vk::DescriptorType::ACCELERATION_STRUCTURE_KHR)
                        .push_next(&mut descriptor);
                    device.update_descriptor_sets(&[write], &[]);
                    continue;
                }
                if binding.kind == BindingKind::TextureTable {
                    let id = id.expect(
                        "Validated bindings and upload planning provide this reflected resource",
                    );
                    let Resource::TextureTable(images) = &batch.resources()[id.index()] else {
                        unreachable!("validated table")
                    };
                    let views: Vec<_> = images
                        .iter()
                        .map(|id| {
                            let GpuResource::Image(image) = &gpu[id.index()] else {
                                unreachable!("validated table image")
                            };
                            vk::DescriptorImageInfo::default()
                                .image_view(image.view)
                                .image_layout(vk::ImageLayout::GENERAL)
                        })
                        .collect();
                    device.update_descriptor_sets(
                        &[vk::WriteDescriptorSet::default()
                            .dst_set(set)
                            .dst_binding(binding.slot)
                            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                            .image_info(&views)],
                        &[],
                    );
                    continue;
                }
                if binding.kind == BindingKind::Sampler {
                    let id = id.expect(
                        "Validated bindings and upload planning provide this reflected resource",
                    );
                    let GpuResource::Sampler(sampler) = &gpu[id.index()] else {
                        unreachable!("validated sampler")
                    };
                    device.update_descriptor_sets(
                        &[vk::WriteDescriptorSet::default()
                            .dst_set(set)
                            .dst_binding(binding.slot)
                            .descriptor_type(vk::DescriptorType::SAMPLER)
                            .image_info(&[
                                vk::DescriptorImageInfo::default().sampler(sampler.handle)
                            ])],
                        &[],
                    );
                    continue;
                }
                if matches!(
                    binding.kind,
                    BindingKind::Texture
                        | BindingKind::TextureWrite
                        | BindingKind::TextureReadWrite
                        | BindingKind::TextureArray
                ) {
                    let id = id.expect(
                        "Validated bindings and upload planning provide this reflected resource",
                    );
                    let GpuResource::Image(image) = &gpu[id.index()] else {
                        unreachable!("validated image binding")
                    };
                    device.update_descriptor_sets(
                        &[vk::WriteDescriptorSet::default()
                            .dst_set(set)
                            .dst_binding(binding.slot)
                            .descriptor_type(descriptor(binding.kind))
                            .image_info(&[vk::DescriptorImageInfo::default()
                                .image_view(image.view)
                                .image_layout(vk::ImageLayout::GENERAL)])],
                        &[],
                    );
                    continue;
                }
                let (buffer, offset, range) = if binding.internal {
                    (
                        self.upload.as_ref().expect("Validated bindings and upload planning provide this reflected resource").arena.buffers[0],
                        grid_offset,
                        u64::from(binding.size),
                    )
                } else {
                    let id = id.expect(
                        "Validated bindings and upload planning provide this reflected resource",
                    );
                    (
                        gpu[id.index()].buffer(),
                        self.upload_offsets[id.index()].unwrap_or(0),
                        if binding.kind == BindingKind::Uniform {
                            u64::from(binding.size)
                        } else {
                            batch.size(id)? as u64
                        },
                    )
                };
                device.update_descriptor_sets(
                    &[vk::WriteDescriptorSet::default()
                        .dst_set(set)
                        .dst_binding(binding.slot)
                        .descriptor_type(descriptor(binding.kind))
                        .buffer_info(&[vk::DescriptorBufferInfo {
                            buffer,
                            offset,
                            range,
                        }])],
                    &[],
                );
            }
        }
        Ok(())
    }
}
