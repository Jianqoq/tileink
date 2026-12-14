//! Fixed-format forward pass. A private color attachment makes imported
//! storage/transfer targets usable without requiring color attachment usage.
mod attachment;
use super::super::graphics::resident::{Copies, Pending};
mod pipeline;
use super::super::graphics::{PBR_SLOTS, Pass, WINDOW, WINDOW_BYTES};
use super::{Result, Vulkan, compute_memory::Arena, compute_texture::Image, upload::Upload};
use ash::vk;
use attachment::Attachment;
use std::rc::Rc;
const COLOR: vk::Format = vk::Format::R8G8B8A8_UNORM;
const DEPTH: vk::Format = vk::Format::D32_SFLOAT;

pub(crate) struct Geometry {
    staging: Pending<Arena>,
    arena: Arena,
    offset: u64,
}

pub(crate) struct Surface {
    samples: vk::SampleCountFlags,
    device: ash::Device,
    extent: vk::Extent2D,
    framebuffer: vk::Framebuffer,
    state: Rc<Pipeline>,
    color: Attachment,
    _depth: Attachment,
}
pub(crate) struct Pipeline {
    device: ash::Device,
    samples: vk::SampleCountFlags,
    render_pass: vk::RenderPass,
    descriptors: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    handle: vk::Pipeline,
}

fn compile(
    device: &ash::Device,
    properties: &vk::PhysicalDeviceProperties,
    key: super::super::graphics::SurfaceKey,
) -> Result<Pipeline> {
    let format = if key.hdr {
        vk::Format::R16G16B16A16_SFLOAT
    } else {
        COLOR
    };
    let program = key.program;
    let pbr = program != super::super::graphics::Program::Basic;
    let samples = vk::SampleCountFlags::from_raw(key.samples);

    let mut s = Pipeline {
        samples,
        device: device.clone(),
        render_pass: pipeline::render_pass(device, samples, format)?,
        descriptors: vk::DescriptorSetLayout::null(),
        layout: vk::PipelineLayout::null(),
        handle: vk::Pipeline::null(),
    };
    let mut bindings = (0..program.slots())
        .map(|index| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(index)
                .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT | vk::ShaderStageFlags::VERTEX)
        })
        .collect::<Vec<_>>();
    bindings.push(
        vk::DescriptorSetLayoutBinding::default()
            .binding(if pbr { PBR_SLOTS } else { 7 })
            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::VERTEX),
    );
    // SAFETY: The viewport owns the attachments and all partial handles.
    // Layout and constant size correspond to the two embedded shader stages.
    unsafe {
        s.descriptors = device.create_descriptor_set_layout(
            &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
            None,
        )?;
        s.layout = device.create_pipeline_layout(
            &vk::PipelineLayoutCreateInfo::default()
                .set_layouts(&[s.descriptors])
                .push_constant_ranges(&[vk::PushConstantRange::default()
                    .size(4)
                    .stage_flags(vk::ShaderStageFlags::VERTEX)]),
            None,
        )?;
    }
    s.handle = pipeline::create(&s, properties, key)?;
    Ok(s)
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
            vk::BufferUsageFlags::INDEX_BUFFER
                | vk::BufferUsageFlags::VERTEX_BUFFER
                | vk::BufferUsageFlags::TRANSFER_DST,
            vk::MemoryPropertyFlags::DEVICE_LOCAL,
        )?;
        let staging = Arena::new(
            &self.device,
            &self.memory,
            &[upload.len() as u64],
            vk::BufferUsageFlags::TRANSFER_SRC,
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        )?;
        staging.write(&upload)?;
        Ok(Geometry {
            arena,
            offset,
            staging: Pending::new(staging),
        })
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
    pub(in crate::native::runtime) fn graphics_compiler(
        &self,
    ) -> impl Fn(super::super::graphics::SurfaceKey) -> Result<Pipeline> + Send + use<> {
        let supported = self.graphics_supported();
        let device = self.device.clone();
        let properties = self.properties;
        move |key| {
            if !supported {
                return Err("Vulkan graphics unavailable".into());
            }
            compile(&device, &properties, key)
        }
    }
    pub(crate) fn graphics_surface(
        &self,
        key: super::super::graphics::SurfaceKey,
        cache: &super::super::graphics::Pipelines,
    ) -> Result<Surface> {
        let super::super::graphics::SurfaceKey {
            size, samples, hdr, ..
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
        let state = cache.get(key, || compile(device, &self.properties, key))?;
        let color = Attachment::new(self, size, format, false, samples)?;
        let depth = Attachment::new(self, size, DEPTH, true, samples)?;
        // SAFETY: Both views were created for this extent and sample count.
        // All owners survive until the framebuffer is released.
        let framebuffer = unsafe {
            device.create_framebuffer(
                &vk::FramebufferCreateInfo::default()
                    .render_pass(state.render_pass)
                    .attachments(&[color.view, depth.view])
                    .width(width)
                    .height(height)
                    .layers(1),
                None,
            )?
        };
        Ok(Surface {
            samples,
            device: device.clone(),
            extent: vk::Extent2D { width, height },
            state,
            framebuffer,
            color,
            _depth: depth,
        })
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: All submissions retain this surface until retirement.
        unsafe {
            self.device.destroy_framebuffer(self.framebuffer, None);
        }
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        // SAFETY: All surfaces and leases have released this pipeline. Null
        // handles are valid on partial creation failures.
        unsafe {
            self.device.destroy_pipeline(self.handle, None);
            self.device.destroy_pipeline_layout(self.layout, None);
            self.device
                .destroy_descriptor_set_layout(self.descriptors, None);
            self.device.destroy_render_pass(self.render_pass, None);
        }
    }
}

pub(super) struct Lease {
    _uploads: Copies<Arena>,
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
    accepted: Rc<std::cell::Cell<bool>>,
    instances: Option<(vk::Buffer, u64)>,
    image: impl Fn(usize) -> &'a Image,
) -> Result<Lease> {
    let s = &pass.surface;
    let count = u32::try_from(pass.runs().count().max(1))?;
    let sizes = [
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::SAMPLED_IMAGE,
            descriptor_count: count * pass.slots(),
        },
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::UNIFORM_BUFFER,
            descriptor_count: count,
        },
    ];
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
        .render_pass(s.state.render_pass)
        .render_area(vk::Rect2D::default().extent(s.extent))
        .clear_values(&clear);
    // SAFETY: Images are in GENERAL at entry. The frame holds all images,
    // geometry, pipeline and descriptor handles. Draw ranges are checked at upload.
    unsafe {
        let mut uploads = Copies::new(accepted);
        let mut copied = false;
        for draw in &pass.draws {
            let mesh = &draw.geometry;
            if let Some(staging) = uploads.stage(&mesh.staging) {
                device.cmd_copy_buffer(
                    cmd,
                    staging.buffers[0],
                    mesh.arena.buffers[0],
                    &[vk::BufferCopy::default().size(staging.capacities[0])],
                );
                copied = true;
            }
        }
        if copied {
            device.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::VERTEX_INPUT,
                vk::DependencyFlags::empty(),
                &[vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                    .dst_access_mask(
                        vk::AccessFlags::VERTEX_ATTRIBUTE_READ | vk::AccessFlags::INDEX_READ,
                    )],
                &[],
                &[],
            );
        }
        let lease = Lease {
            _uploads: uploads,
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
                .set_layouts(&vec![s.state.descriptors; count as usize]),
        )?;
        device.cmd_pipeline_barrier(
            cmd,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::PipelineStageFlags::FRAGMENT_SHADER | vk::PipelineStageFlags::VERTEX_SHADER,
            vk::DependencyFlags::empty(),
            &[vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
                .dst_access_mask(vk::AccessFlags::SHADER_READ)],
            &[],
            &[],
        );
        device.cmd_begin_render_pass(cmd, &begin, vk::SubpassContents::INLINE);
        device.cmd_set_viewport(
            cmd,
            0,
            &[vk::Viewport::default()
                .width(s.extent.width as f32)
                .height(s.extent.height as f32)
                .max_depth(1.)],
        );
        device.cmd_set_scissor(cmd, 0, &[vk::Rect2D::default().extent(s.extent)]);
        device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, s.state.handle);
        let mut first = 0u32;
        for (run, set) in pass.runs().zip(sets) {
            let mut descriptors = [vk::DescriptorImageInfo::default(); PBR_SLOTS as usize];
            for (slot, id) in pass.textures(&run).enumerate() {
                descriptors[slot] = vk::DescriptorImageInfo::default()
                    .image_view(image(id.index()).view)
                    .image_layout(vk::ImageLayout::GENERAL);
            }
            let binding = &descriptors[..pass.slots() as usize];
            let (buffer, offset) = instances.ok_or("missing instance upload")?;
            let range = [vk::DescriptorBufferInfo::default()
                .buffer(buffer)
                .offset(offset + u64::from(first / WINDOW as u32) * WINDOW_BYTES)
                .range(WINDOW_BYTES)];
            device.update_descriptor_sets(
                &[
                    vk::WriteDescriptorSet::default()
                        .dst_set(set)
                        .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                        .image_info(binding),
                    vk::WriteDescriptorSet::default()
                        .dst_set(set)
                        .dst_binding(if pass.lighting.is_some() {
                            PBR_SLOTS
                        } else {
                            7
                        })
                        .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                        .buffer_info(&range),
                ],
                &[],
            );
            device.cmd_bind_descriptor_sets(
                cmd,
                vk::PipelineBindPoint::GRAPHICS,
                s.state.layout,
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
                let count = draws[0]
                    .candidates
                    .as_ref()
                    .map_or(draws.len() as u32, |s| s.end - s.start);
                device.cmd_push_constants(
                    cmd,
                    s.state.layout,
                    vk::ShaderStageFlags::VERTEX,
                    0,
                    bytemuck::bytes_of(&(first % WINDOW as u32)),
                );
                if pass.indirect.is_some() {
                    device.cmd_draw_indexed_indirect(cmd, buffer, pass.args_offset(first), 1, 20);
                } else {
                    device.cmd_draw_indexed(cmd, draws[0].count, count, 0, 0, 0);
                }
                first += count;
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
