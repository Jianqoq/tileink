use super::super::{Result, compute::Texture};
use ash::vk;

#[allow(
    clippy::struct_field_names,
    reason = "The wrapper owns a native API handle named after its Vulkan or DX12 object kind"
)]
pub(crate) struct Image {
    device: std::rc::Rc<ash::Device>,
    pub image: vk::Image,
    memory: vk::DeviceMemory,
    pub(super) allocation_size: u64,
    tracking: Option<super::super::allocations::Lease>,
    host_owner: Option<std::rc::Rc<dyn std::any::Any>>,
    pub current_layout: std::cell::Cell<vk::ImageLayout>,
    pub final_layout: vk::ImageLayout,
    pub current_family: std::cell::Cell<u32>,
    pub view: vk::ImageView,
    extent: vk::Extent3D,
    layers: u32,
}
impl Image {
    pub fn import(
        device: &std::rc::Rc<ash::Device>,
        descriptor: crate::native::interop::vulkan::TextureDescriptor,
    ) -> Result<Self> {
        let allowed = |layout| {
            matches!(
                layout,
                vk::ImageLayout::GENERAL
                    | vk::ImageLayout::TRANSFER_SRC_OPTIMAL
                    | vk::ImageLayout::TRANSFER_DST_OPTIMAL
                    | vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL
                    | vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL
                    | vk::ImageLayout::PRESENT_SRC_KHR
            )
        };
        if descriptor.image == vk::Image::null()
            || !(allowed(descriptor.initial_layout)
                || descriptor.initial_layout == vk::ImageLayout::UNDEFINED)
            || !allowed(descriptor.final_layout)
            || (descriptor.initialized && descriptor.initial_layout == vk::ImageLayout::UNDEFINED)
        {
            return Err("invalid imported Vulkan image or layout".into());
        }
        let mut this = Self {
            device: std::rc::Rc::clone(device),
            image: descriptor.image,
            memory: vk::DeviceMemory::null(),
            allocation_size: 0,
            tracking: None,
            host_owner: Some(descriptor.owner),
            view: vk::ImageView::null(),
            layers: 1,
            extent: vk::Extent3D {
                width: descriptor.size[0],
                height: descriptor.size[1],
                depth: 1,
            },
            current_layout: std::cell::Cell::new(descriptor.initial_layout),
            final_layout: descriptor.final_layout,
            current_family: std::cell::Cell::new(vk::QUEUE_FAMILY_IGNORED),
        };
        // SAFETY: The caller retains the imported live image; the validated format and subresource range match this same-device view.
        this.view = unsafe {
            device.create_image_view(
                &vk::ImageViewCreateInfo::default()
                    .image(this.image)
                    .view_type(vk::ImageViewType::TYPE_2D)
                    .format(vk::Format::R8G8B8A8_UNORM)
                    .subresource_range(this.range()),
                None,
            )?
        };
        Ok(this)
    }
    pub fn new(
        device: &std::rc::Rc<ash::Device>,
        memory: &vk::PhysicalDeviceMemoryProperties,
        texture: &Texture,
    ) -> Result<Self> {
        Self::allocate(device, memory, texture, None)
    }
    pub(super) fn allocate(
        device: &std::rc::Rc<ash::Device>,
        memory: &vk::PhysicalDeviceMemoryProperties,
        texture: &Texture,
        blocks: Option<crate::scene3d::pbr::BlockFormat>,
    ) -> Result<Self> {
        let mut usage = vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST;
        let format = if let Some(f) = blocks {
            vk::Format::from_raw(f as i32)
        } else {
            usage |= vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::TRANSFER_SRC;
            match texture.format {
                crate::ShaderTextureFormat::Rgba8Unorm => vk::Format::R8G8B8A8_UNORM,
                crate::ShaderTextureFormat::R32Float => vk::Format::R32_SFLOAT,
                crate::ShaderTextureFormat::Rg16Float => vk::Format::R16G16_SFLOAT,
                crate::ShaderTextureFormat::Rgb10a2Unorm => vk::Format::A2B10G10R10_UNORM_PACK32,
                crate::ShaderTextureFormat::Rgba16Float => vk::Format::R16G16B16A16_SFLOAT,
                crate::ShaderTextureFormat::Rgba32Float => vk::Format::R32G32B32A32_SFLOAT,
            }
        };
        let mut this = Self {
            device: std::rc::Rc::clone(device),
            layers: texture.layers,
            image: vk::Image::null(),
            memory: vk::DeviceMemory::null(),
            allocation_size: 0,
            tracking: None,
            host_owner: None,
            current_layout: std::cell::Cell::new(vk::ImageLayout::UNDEFINED),
            final_layout: vk::ImageLayout::GENERAL,
            current_family: std::cell::Cell::new(vk::QUEUE_FAMILY_IGNORED),
            view: vk::ImageView::null(),
            extent: vk::Extent3D {
                width: texture.size[0],
                height: texture.size[1],
                depth: 1,
            },
        };
        // SAFETY: Checked extent, layers and usage determine the image, compatible memory and view; this owner retains all handles.
        unsafe {
            this.image = device.create_image(
                &vk::ImageCreateInfo::default()
                    .image_type(vk::ImageType::TYPE_2D)
                    .format(format)
                    .extent(this.extent)
                    .mip_levels(1)
                    .array_layers(texture.layers)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .tiling(vk::ImageTiling::OPTIMAL)
                    .usage(usage)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE),
                None,
            )?;
            let requirements = device.get_image_memory_requirements(this.image);
            this.allocation_size = requirements.size;
            let index = (0..memory.memory_type_count)
                .find(|i| {
                    requirements.memory_type_bits & (1 << i) != 0
                        && memory.memory_types[*i as usize]
                            .property_flags
                            .contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)
                })
                .ok_or("native Vulkan image memory unavailable")?;
            this.memory = device.allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(requirements.size)
                    .memory_type_index(index),
                None,
            )?;
            use crate::native::runtime::allocations::{self, AllocationKind as Kind};
            this.tracking = allocations::vk(
                device,
                requirements.size,
                Kind::Texture,
                true,
                [texture.size[0], texture.size[1], texture.layers],
                &[],
                &[],
            );
            device.bind_image_memory(this.image, this.memory, 0)?;
            this.view = device.create_image_view(
                &vk::ImageViewCreateInfo::default()
                    .image(this.image)
                    .view_type(if texture.array {
                        vk::ImageViewType::TYPE_2D_ARRAY
                    } else {
                        vk::ImageViewType::TYPE_2D
                    })
                    .format(format)
                    .subresource_range(this.range()),
                None,
            )?;
        }
        Ok(this)
    }
    fn range(&self) -> vk::ImageSubresourceRange {
        vk::ImageSubresourceRange::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .level_count(1)
            .layer_count(self.layers)
    }
    fn region(&self, offset: u64) -> vk::BufferImageCopy {
        vk::BufferImageCopy::default()
            .buffer_offset(offset)
            .image_subresource(
                vk::ImageSubresourceLayers::default()
                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                    .layer_count(self.layers),
            )
            .image_extent(self.extent)
    }
    pub(super) fn transition(
        &self,
        command: vk::CommandBuffer,
        before: vk::ImageLayout,
        after: vk::ImageLayout,
    ) {
        let access = |layout| match layout {
            vk::ImageLayout::UNDEFINED => (
                vk::PipelineStageFlags::TOP_OF_PIPE,
                vk::AccessFlags::empty(),
            ),
            vk::ImageLayout::TRANSFER_DST_OPTIMAL => (
                vk::PipelineStageFlags::TRANSFER,
                vk::AccessFlags::TRANSFER_WRITE,
            ),
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL => (
                vk::PipelineStageFlags::TRANSFER,
                vk::AccessFlags::TRANSFER_READ,
            ),
            vk::ImageLayout::PRESENT_SRC_KHR => (
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::AccessFlags::empty(),
            ),
            vk::ImageLayout::GENERAL
            | vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL
            | vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL => (
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
            ),
            _ => unreachable!("compute image layout"),
        };
        let (src_stage, src_access) = access(before);
        let (dst_stage, dst_access) = access(after);
        // SAFETY: The recording command belongs to this device; tracked layout/access state and the full owned subresource range define the barrier.
        unsafe {
            self.device.cmd_pipeline_barrier(
                command,
                src_stage,
                dst_stage,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[vk::ImageMemoryBarrier::default()
                    .image(self.image)
                    .subresource_range(self.range())
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .old_layout(before)
                    .new_layout(after)
                    .src_access_mask(src_access)
                    .dst_access_mask(dst_access)],
            );
        }
    }
    pub fn upload(&self, command: vk::CommandBuffer, buffer: vk::Buffer, offset: u64) {
        self.transition(
            command,
            self.current_layout.get(),
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
        );
        // SAFETY: Validated upload footprints bound source buffer and image subresources; transition establishes TRANSFER_DST_OPTIMAL before the copy.
        unsafe {
            self.device.cmd_copy_buffer_to_image(
                command,
                buffer,
                self.image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[self.region(offset)],
            );
        }
        // Keep sampled/storage descriptors in GENERAL across compute passes.
        self.transition(
            command,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            vk::ImageLayout::GENERAL,
        );
    }
    pub fn readback(&self, command: vk::CommandBuffer, buffer: vk::Buffer, offset: u64) {
        self.transition(
            command,
            vk::ImageLayout::GENERAL,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
        );
        // SAFETY: The validated readback buffer fits the owned image range; transition establishes TRANSFER_SRC_OPTIMAL before the copy.
        unsafe {
            self.device.cmd_copy_image_to_buffer(
                command,
                self.image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                buffer,
                &[self.region(offset)],
            );
        }
    }
}
impl Drop for Image {
    fn drop(&mut self) {
        // SAFETY: Pending frames retain this owner until completion; imported images retain their host owner and only locally allocated memory is freed here.
        unsafe {
            self.device.destroy_image_view(self.view, None);
            if self.host_owner.is_none() {
                self.device.destroy_image(self.image, None);
                self.device.free_memory(self.memory, None);
            }
        }
    }
}

impl Image {
    pub(super) fn copy_to(
        &self,
        command: vk::CommandBuffer,
        destination: &Self,
        copy: &crate::native::runtime::compute::TextureCopy,
    ) {
        self.transition(
            command,
            vk::ImageLayout::GENERAL,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
        );
        destination.transition(
            command,
            vk::ImageLayout::GENERAL,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
        );
        let layers = |base_array_layer| {
            vk::ImageSubresourceLayers::default()
                .aspect_mask(vk::ImageAspectFlags::COLOR)
                .base_array_layer(base_array_layer)
                .layer_count(copy.extent[2])
        };
        // SAFETY: Batch validation bounds both image ranges and extents; both owned images have been transitioned to their declared transfer layouts.
        unsafe {
            self.device.cmd_copy_image(
                command,
                self.image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                destination.image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[vk::ImageCopy::default()
                    .src_subresource(layers(copy.source_origin[2]))
                    .dst_subresource(layers(copy.destination_origin[2]))
                    .src_offset(vk::Offset3D {
                        x: copy.source_origin[0] as i32,
                        y: copy.source_origin[1] as i32,
                        z: 0,
                    })
                    .dst_offset(vk::Offset3D {
                        x: copy.destination_origin[0] as i32,
                        y: copy.destination_origin[1] as i32,
                        z: 0,
                    })
                    .extent(vk::Extent3D {
                        width: copy.extent[0],
                        height: copy.extent[1],
                        depth: 1,
                    })],
            );
        }
        self.transition(
            command,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            vk::ImageLayout::GENERAL,
        );
        destination.transition(
            command,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            vk::ImageLayout::GENERAL,
        );
    }
}

impl Image {
    fn compute_scope(family: u32) -> crate::native::interop::vulkan::ImageState {
        crate::native::interop::vulkan::ImageState {
            layout: vk::ImageLayout::GENERAL,
            stages: vk::PipelineStageFlags::ALL_COMMANDS,
            access: vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
            queue_family: family,
        }
    }
    pub(super) fn acquire(
        &self,
        command: vk::CommandBuffer,
        mut before: crate::native::interop::vulkan::ImageState,
        family: u32,
    ) {
        let mut after = Self::compute_scope(family);
        if before.queue_family != vk::QUEUE_FAMILY_IGNORED && before.queue_family != family {
            before.stages = vk::PipelineStageFlags::TOP_OF_PIPE;
            before.access = vk::AccessFlags::empty();
        } else {
            before.queue_family = vk::QUEUE_FAMILY_IGNORED;
            after.queue_family = vk::QUEUE_FAMILY_IGNORED;
        }
        self.external_barrier(command, before, after);
    }
    pub(super) fn release(
        &self,
        command: vk::CommandBuffer,
        mut after: crate::native::interop::vulkan::ImageState,
        family: u32,
    ) {
        let mut before = Self::compute_scope(family);
        if after.queue_family != vk::QUEUE_FAMILY_IGNORED && after.queue_family != family {
            after.stages = vk::PipelineStageFlags::BOTTOM_OF_PIPE;
            after.access = vk::AccessFlags::empty();
        } else {
            before.queue_family = vk::QUEUE_FAMILY_IGNORED;
            after.queue_family = vk::QUEUE_FAMILY_IGNORED;
        }
        self.external_barrier(command, before, after);
    }
    fn external_barrier(
        &self,
        command: vk::CommandBuffer,
        before: crate::native::interop::vulkan::ImageState,
        after: crate::native::interop::vulkan::ImageState,
    ) {
        // SAFETY: The caller supplies the actual host and compute queue/layout states; the retained image range matches the ownership barrier.
        unsafe {
            self.device.cmd_pipeline_barrier(
                command,
                before.stages,
                after.stages,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[vk::ImageMemoryBarrier::default()
                    .image(self.image)
                    .subresource_range(self.range())
                    .old_layout(before.layout)
                    .new_layout(after.layout)
                    .src_access_mask(before.access)
                    .dst_access_mask(after.access)
                    .src_queue_family_index(before.queue_family)
                    .dst_queue_family_index(after.queue_family)],
            );
        }
    }
}
