use super::*;
pub(super) struct Attachment {
    device: ash::Device,
    pub image: vk::Image,
    pub view: vk::ImageView,
    memory: vk::DeviceMemory,
    tracking: Option<crate::native::runtime::allocations::Lease>,
}

impl Attachment {
    pub fn new(
        gpu: &Vulkan,
        size: [u32; 2],
        format: vk::Format,
        depth: bool,
        samples: vk::SampleCountFlags,
    ) -> Result<Self> {
        let device = &gpu.device;
        let (aspect, usage) = if depth {
            (
                vk::ImageAspectFlags::DEPTH,
                vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
            )
        } else {
            (
                vk::ImageAspectFlags::COLOR,
                vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC,
            )
        };
        let mut this = Self {
            device: device.clone(),
            image: vk::Image::null(),
            view: vk::ImageView::null(),
            memory: vk::DeviceMemory::null(),
            tracking: None,
        };
        let info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(format)
            .extent(vk::Extent3D {
                width: size[0],
                height: size[1],
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(samples)
            .usage(usage)
            .tiling(vk::ImageTiling::OPTIMAL);
        // SAFETY: Only the requested single-mip aspect is used. Each successful
        // allocation is immediately owned, including on partial construction.
        unsafe {
            this.image = device.create_image(&info, None)?;
            let req = device.get_image_memory_requirements(this.image);
            let index = (0..gpu.memory.memory_type_count)
                .find(|&i| {
                    req.memory_type_bits & (1 << i) != 0
                        && gpu.memory.memory_types[i as usize]
                            .property_flags
                            .contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)
                })
                .ok_or("no device-local attachment memory")?;
            this.memory = device.allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(req.size)
                    .memory_type_index(index),
                None,
            )?;
            use crate::native::runtime::allocations::{self, AllocationKind as Kind};
            this.tracking = allocations::vk(
                device,
                req.size,
                Kind::Attachment,
                true,
                [size[0], size[1], 1],
                &[],
                &[],
            );
            device.bind_image_memory(this.image, this.memory, 0)?;
            let range = vk::ImageSubresourceRange::default()
                .level_count(1)
                .layer_count(1)
                .aspect_mask(aspect);
            this.view = device.create_image_view(
                &vk::ImageViewCreateInfo::default()
                    .image(this.image)
                    .view_type(vk::ImageViewType::TYPE_2D)
                    .format(format)
                    .subresource_range(range),
                None,
            )?;
        }
        Ok(this)
    }
}
impl Drop for Attachment {
    fn drop(&mut self) {
        // SAFETY: Every referencing framebuffer and queue lease is retired first.
        unsafe {
            self.device.destroy_image_view(self.view, None);
            self.device.destroy_image(self.image, None);
            self.device.free_memory(self.memory, None);
        }
    }
}
