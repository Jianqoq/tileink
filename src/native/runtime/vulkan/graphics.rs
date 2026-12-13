//! Fixed-format forward pass. A private color attachment makes imported
//! storage/transfer targets usable without requiring color attachment usage.
mod attachment;
mod pipeline;
use super::super::graphics::Pass;
use super::{Result, Vulkan, compute_memory::Arena, compute_texture::Image, upload::Upload};
use ash::vk;
use attachment::Attachment;
use std::rc::Rc;
const COLOR: vk::Format = vk::Format::R8G8B8A8_UNORM;
const DEPTH: vk::Format = vk::Format::D32_SFLOAT;
const STAGES: vk::ShaderStageFlags = vk::ShaderStageFlags::ALL_GRAPHICS;

pub(crate) struct Geometry {
    arena: Arena,
    offset: u64,
}

pub(crate) struct Surface {
    samples: vk::SampleCountFlags,
    device: ash::Device,
    extent: vk::Extent2D,
    render_pass: vk::RenderPass,
    framebuffer: vk::Framebuffer,
    descriptors: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
    color: Attachment,
    depth: Attachment,
}

impl Vulkan {
    pub(crate) fn upload_geometry(&self, vertices: &[u8], indices: &[u8]) -> Result<Geometry> {
        let mut upload = Upload::new();
        upload.push(vertices, 4)?;
        let offset = upload.push(indices, 4)? as u64;
        let arena = Arena::new(
            &self.device,
            &self.memory,
            &[upload.len() as u64],
            vk::BufferUsageFlags::INDEX_BUFFER | vk::BufferUsageFlags::VERTEX_BUFFER,
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        )?;
        arena.write(&upload)?;
        Ok(Geometry { arena, offset })
    }

    pub(crate) fn supports_samples(&self, samples: u32) -> bool {
        let color = vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC;
        self.graphics_supported()
            && [
                (COLOR, color),
                (vk::Format::R16G16B16A16_SFLOAT, color),
                (DEPTH, vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT),
            ]
            .into_iter()
            .all(|(format, usage)| {
                // SAFETY: Same device, tiling and usage as Attachment::new.
                unsafe {
                    self.instance.get_physical_device_image_format_properties(
                        self.physical,
                        format,
                        vk::ImageType::TYPE_2D,
                        vk::ImageTiling::OPTIMAL,
                        usage,
                        vk::ImageCreateFlags::empty(),
                    )
                }
                .is_ok_and(|p| {
                    p.sample_counts
                        .contains(vk::SampleCountFlags::from_raw(samples))
                })
            })
    }
    pub(crate) fn graphics_surface(
        &self,
        key: super::super::graphics::SurfaceKey,
    ) -> Result<Surface> {
        let super::super::graphics::SurfaceKey {
            size,
            blend,
            samples,
            pbr,
            hdr,
        } = key;
        let format = if hdr {
            vk::Format::R16G16B16A16_SFLOAT
        } else {
            COLOR
        };
        if samples > 1 && !self.supports_samples(samples) {
            return Err(format!("unsupported {samples}x viewport MSAA").into());
        }
        let samples = vk::SampleCountFlags::from_raw(samples);
        if !self.graphics_supported() {
            return Err(
                "Vulkan graphics queue or required RGBA8/D32 attachment formats unavailable".into(),
            );
        }
        let device = &self.device;
        let [width, height] = size;
        let mut s = Surface {
            samples,
            device: device.clone(),
            extent: vk::Extent2D { width, height },
            render_pass: vk::RenderPass::null(),
            framebuffer: vk::Framebuffer::null(),
            descriptors: vk::DescriptorSetLayout::null(),
            layout: vk::PipelineLayout::null(),
            pipeline: vk::Pipeline::null(),
            color: Attachment::new(self, size, format, false, samples)?,
            depth: Attachment::new(self, size, DEPTH, true, samples)?,
        };
        s.render_pass = pipeline::render_pass(device, samples, format)?;
        let bindings = (0..if pbr { 7 } else { 1 })
            .map(|index| {
                vk::DescriptorSetLayoutBinding::default()
                    .binding(index)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::FRAGMENT)
            })
            .collect::<Vec<_>>();
        // SAFETY: The viewport owns the attachments and all partial handles.
        // Layout and constant size correspond to the two embedded shader stages.
        unsafe {
            s.framebuffer = device.create_framebuffer(
                &vk::FramebufferCreateInfo::default()
                    .render_pass(s.render_pass)
                    .attachments(&[s.color.view, s.depth.view])
                    .width(width)
                    .height(height)
                    .layers(1),
                None,
            )?;
            s.descriptors = device.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                None,
            )?;
            let ranges = [vk::PushConstantRange::default()
                .size(128)
                .stage_flags(STAGES)];
            s.layout = device.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default()
                    .set_layouts(&[s.descriptors])
                    .push_constant_ranges(&ranges),
                None,
            )?;
        }
        s.pipeline = pipeline::create(&s, blend, pbr)?;
        Ok(s)
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: Leases retain this surface until the queue is done. Null handles
        // are valid on error paths, and attachment views drop after the framebuffer.
        unsafe {
            self.device.destroy_pipeline(self.pipeline, None);
            self.device.destroy_pipeline_layout(self.layout, None);
            self.device
                .destroy_descriptor_set_layout(self.descriptors, None);
            self.device.destroy_framebuffer(self.framebuffer, None);
            self.device.destroy_render_pass(self.render_pass, None);
        }
    }
}

pub(super) struct Lease {
    pass: Rc<Pass>,
    pool: vk::DescriptorPool,
}

impl Drop for Lease {
    fn drop(&mut self) {
        // SAFETY: Only the retired frame references sets allocated from this pool.
        unsafe {
            self.pass
                .surface
                .device
                .destroy_descriptor_pool(self.pool, None);
        }
    }
}

pub(super) fn record<'a>(
    device: &ash::Device,
    cmd: vk::CommandBuffer,
    pass: &Rc<Pass>,
    image: impl Fn(usize) -> &'a Image,
) -> Result<Lease> {
    let s = &pass.surface;
    let count = u32::try_from(pass.runs().count().max(1))?;
    let sizes = [vk::DescriptorPoolSize {
        ty: vk::DescriptorType::SAMPLED_IMAGE,
        descriptor_count: count * pass.slots(),
    }];
    let clear = [
        vk::ClearValue {
            color: vk::ClearColorValue { float32: [0.; 4] },
        },
        vk::ClearValue {
            depth_stencil: vk::ClearDepthStencilValue {
                depth: 1.,
                stencil: 0,
            },
        },
    ];
    let begin = vk::RenderPassBeginInfo::default()
        .framebuffer(s.framebuffer)
        .render_pass(s.render_pass)
        .render_area(vk::Rect2D::default().extent(s.extent))
        .clear_values(&clear);
    // SAFETY: Images are in GENERAL at entry. The frame holds all images,
    // geometry, pipeline and descriptor handles. Draw ranges are checked at upload.
    unsafe {
        let lease = Lease {
            pass: Rc::clone(pass),
            pool: device.create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default()
                    .max_sets(count)
                    .pool_sizes(&sizes),
                None,
            )?,
        };
        let sets = device.allocate_descriptor_sets(
            &vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(lease.pool)
                .set_layouts(&vec![s.descriptors; count as usize]),
        )?;
        device.cmd_pipeline_barrier(
            cmd,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::PipelineStageFlags::FRAGMENT_SHADER,
            vk::DependencyFlags::empty(),
            &[vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
                .dst_access_mask(vk::AccessFlags::SHADER_READ)],
            &[],
            &[],
        );
        device.cmd_begin_render_pass(cmd, &begin, vk::SubpassContents::INLINE);
        device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, s.pipeline);
        for (run, set) in pass.runs().zip(sets) {
            let mut descriptors = [vk::DescriptorImageInfo::default(); 7];
            for (slot, id) in pass.textures(run.texture).enumerate() {
                descriptors[slot] = vk::DescriptorImageInfo::default()
                    .image_view(image(id.index()).view)
                    .image_layout(vk::ImageLayout::GENERAL);
            }
            let binding = &descriptors[..pass.slots() as usize];
            device.update_descriptor_sets(
                &[vk::WriteDescriptorSet::default()
                    .dst_set(set)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .image_info(binding)],
                &[],
            );
            device.cmd_bind_descriptor_sets(
                cmd,
                vk::PipelineBindPoint::GRAPHICS,
                s.layout,
                0,
                &[set],
                &[],
            );
            for draws in run.meshes() {
                let mesh = &draws[0].geometry;
                device.cmd_bind_vertex_buffers(cmd, 0, &mesh.arena.buffers, &[0]);
                device.cmd_bind_index_buffer(
                    cmd,
                    mesh.arena.buffers[0],
                    mesh.offset,
                    vk::IndexType::UINT32,
                );
                for draw in draws {
                    device.cmd_push_constants(
                        cmd,
                        s.layout,
                        STAGES,
                        0,
                        bytemuck::bytes_of(&draw.constants),
                    );
                    device.cmd_draw_indexed(cmd, draw.count, 1, 0, 0, 0);
                }
            }
        }
        device.cmd_end_render_pass(cmd);
        let dst = image(pass.target.index());
        dst.transition(
            cmd,
            vk::ImageLayout::GENERAL,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
        );
        let layers = vk::ImageSubresourceLayers::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .layer_count(1);
        let area = vk::ImageCopy::default()
            .src_subresource(layers)
            .dst_subresource(layers)
            .extent(vk::Extent3D {
                width: s.extent.width,
                height: s.extent.height,
                depth: 1,
            });
        if s.samples == vk::SampleCountFlags::TYPE_1 {
            device.cmd_copy_image(
                cmd,
                s.color.image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                dst.image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[area],
            );
        } else {
            let resolve = vk::ImageResolve::default()
                .src_subresource(layers)
                .dst_subresource(layers)
                .extent(area.extent);
            device.cmd_resolve_image(
                cmd,
                s.color.image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                dst.image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[resolve],
            );
        }
        dst.transition(
            cmd,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            vk::ImageLayout::GENERAL,
        );
        Ok(lease)
    }
}
