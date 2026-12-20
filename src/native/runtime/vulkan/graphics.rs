//! Fixed-format forward pass. A private color attachment makes imported
//! storage/transfer targets usable without requiring color attachment usage.
mod attachment;
mod descriptors;
use super::super::graphics::resident::{Copies, Pending};
mod pipeline;
use super::super::graphics::{PBR_SLOTS, Pass, Program, WINDOW, WINDOW_BYTES};
use super::{Result, Vulkan, compute_memory::Arena, compute_texture::Image, upload::Upload};
use ash::vk;
use attachment::Attachment;
use std::rc::Rc;
const COLOR: vk::Format = vk::Format::R8G8B8A8_UNORM;
const DEPTH: vk::Format = vk::Format::D32_SFLOAT;

pub(crate) struct Geometry {
    vertex: Rc<Storage>,
    index: Rc<Storage>,
    offset: u64,
    ray_input: bool,
}
impl Geometry {
    pub(in crate::native) fn account(&self, pool: &Rc<super::super::residency::Budget>) {
        for stream in [self.vertex.as_ref(), self.index.as_ref()] {
            stream.reservation.account(pool, stream.arena.capacities[0]);
        }
    }
    pub(in crate::native) fn profile_bytes(
        &self,
        seen: &mut std::collections::BTreeSet<usize>,
    ) -> u64 {
        [self.vertex.as_ref(), self.index.as_ref()]
            .into_iter()
            .filter(|s| seen.insert(std::ptr::from_ref(*s) as usize))
            .map(|s| s.arena.capacities[0])
            .sum()
    }
    pub(super) fn buffers(&self) -> [(&Arena, u64); 2] {
        [(&self.vertex.arena, 0), (&self.index.arena, self.offset)]
    }
    pub(super) fn stage<'a>(
        device: &ash::Device,
        cmd: vk::CommandBuffer,
        meshes: impl Iterator<Item = &'a Self>,
        uploads: &mut Copies<Arena>,
    ) -> u64 {
        let mut bytes = 0;
        // SAFETY: staged and resident allocations are retained by the recorded frame.
        unsafe {
            let mut copied = false;
            let mut ray_input = false;
            for mesh in meshes {
                ray_input |= mesh.ray_input;
                // A normal mesh aliases both streams. Pending consumes the upload once,
                // even when a page draws before the source mesh has ever been bound.
                for storage in [&mesh.vertex, &mesh.index] {
                    if let Some(staging) = uploads.stage(&storage.staging) {
                        bytes += staging.capacities[0];
                        device.cmd_copy_buffer(
                            cmd,
                            staging.buffers[0],
                            storage.arena.buffers[0],
                            &[vk::BufferCopy::default().size(staging.capacities[0])],
                        );
                        copied = true;
                    }
                }
            }
            if copied {
                device.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::VERTEX_INPUT
                        | if ray_input {
                            vk::PipelineStageFlags::ACCELERATION_STRUCTURE_BUILD_KHR
                                | vk::PipelineStageFlags::COMPUTE_SHADER
                        } else {
                            vk::PipelineStageFlags::empty()
                        },
                    vk::DependencyFlags::empty(),
                    &[vk::MemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                        .dst_access_mask(
                            vk::AccessFlags::VERTEX_ATTRIBUTE_READ
                                | vk::AccessFlags::INDEX_READ
                                | if ray_input {
                                    vk::AccessFlags::SHADER_READ
                                } else {
                                    vk::AccessFlags::empty()
                                },
                        )],
                    &[],
                    &[],
                );
            }
        }
        bytes
    }
}
struct Storage {
    reservation: super::super::residency::Reservation,
    staging: Pending<Arena>,
    arena: Arena,
}

pub(crate) struct Surface {
    pub(crate) slots: u32,
    samples: vk::SampleCountFlags,
    device: ash::Device,
    extent: vk::Extent2D,
    framebuffer: vk::Framebuffer,
    descriptors: descriptors::Cache,
    state: Rc<Pipeline>,
    color: Attachment,
    max_draws: u32,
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
    let pbr = program.is_surface();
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
            .stage_flags(
                if matches!(
                    program,
                    Program::Cutout | Program::CutoutExtended | Program::CutoutSequential
                ) {
                    vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT
                } else {
                    vk::ShaderStageFlags::VERTEX
                },
            ),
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
        let alignment = if self.enabled.ray_queries {
            (self.properties.limits.min_storage_buffer_offset_alignment as usize).max(4)
        } else {
            4
        };
        let offset = upload.push(indices, alignment)? as u64;
        let vertex = self.geometry_storage(&upload)?;
        Ok(Geometry {
            index: Rc::clone(&vertex),
            vertex,
            offset,
            ray_input: self.enabled.ray_queries,
        })
    }
    pub(in crate::native::runtime) fn upload_page_geometry(
        &self,
        vertices: &[u8],
        indices: &[u8],
    ) -> Result<Geometry> {
        self.indexed_geometry(self.geometry_stream(vertices)?, indices)
    }
    pub(crate) fn upload_indices(&self, source: &Geometry, indices: &[u8]) -> Result<Geometry> {
        self.indexed_geometry(Rc::clone(&source.vertex), indices)
    }
    fn geometry_stream(&self, bytes: &[u8]) -> Result<Rc<Storage>> {
        let mut upload = Upload::new();
        upload.push(bytes, 4)?;
        self.geometry_storage(&upload)
    }
    fn indexed_geometry(&self, vertex: Rc<Storage>, indices: &[u8]) -> Result<Geometry> {
        Ok(Geometry {
            vertex,
            index: self.geometry_stream(indices)?,
            offset: 0,
            ray_input: self.enabled.ray_queries,
        })
    }
    fn geometry_storage(&self, upload: &Upload<'_>) -> Result<Rc<Storage>> {
        let arena = Arena::new(
            &self.device,
            &self.memory,
            &[upload.len() as u64],
            vk::BufferUsageFlags::INDEX_BUFFER
                | vk::BufferUsageFlags::VERTEX_BUFFER
                | vk::BufferUsageFlags::TRANSFER_DST
                | if self.enabled.ray_queries {
                    vk::BufferUsageFlags::STORAGE_BUFFER
                        | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
                        | vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR
                } else {
                    vk::BufferUsageFlags::empty()
                },
            vk::MemoryPropertyFlags::DEVICE_LOCAL,
        )?;
        let staging = Arena::new(
            &self.device,
            &self.memory,
            &[upload.len() as u64],
            vk::BufferUsageFlags::TRANSFER_SRC,
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        )?;
        staging.write(upload)?;
        Ok(Rc::new(Storage {
            reservation: super::super::residency::Reservation::default(),
            arena,
            staging: Pending::new(staging),
        }))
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
        let views = [color.view, depth.view];
        // SAFETY: All views were created for this extent and sample count.
        // All owners survive until the framebuffer is released.
        let framebuffer = unsafe {
            device.create_framebuffer(
                &vk::FramebufferCreateInfo::default()
                    .render_pass(state.render_pass)
                    .attachments(&views)
                    .width(width)
                    .height(height)
                    .layers(1),
                None,
            )?
        };
        Ok(Surface {
            slots: key.program.slots(),
            samples,
            device: device.clone(),
            extent: vk::Extent2D { width, height },
            descriptors: descriptors::Cache::default(),
            state,
            framebuffer,
            color,
            max_draws: if self.enabled.multi_draw {
                self.properties.limits.max_draw_indirect_count.max(1)
            } else {
                1
            },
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
    page: Option<descriptors::Page>,
}

impl Lease {
    pub(super) fn retire(self) {
        if let Some(page) = self.page {
            self.pass.surface.descriptors.retire(page);
        }
    }
}

pub(super) fn record<'a>(
    device: &ash::Device,
    cmd: vk::CommandBuffer,
    pass: &Rc<Pass>,
    clusters: Option<vk::Buffer>,
    accepted: Rc<std::cell::Cell<bool>>,
    instances: [Option<(vk::Buffer, u64)>; 2],
    image: impl Fn(usize) -> &'a Image,
) -> Result<Lease> {
    let s = &pass.surface;
    let mut clear = [vk::ClearValue {
        color: vk::ClearColorValue { float32: [0.; 4] },
    }; 2];
    clear[1] = vk::ClearValue {
        depth_stencil: vk::ClearDepthStencilValue {
            depth: 1.,
            stencil: 0,
        },
    };
    let begin = vk::RenderPassBeginInfo::default()
        .framebuffer(s.framebuffer)
        .render_pass(s.state.render_pass)
        .render_area(vk::Rect2D::default().extent(s.extent))
        .clear_values(&clear);
    // SAFETY: Images are in GENERAL at entry. The frame holds all images,
    // geometry, pipeline and descriptor handles. Draw ranges are checked at upload.
    unsafe {
        let mut uploads = Copies::new(accepted);
        Geometry::stage(
            device,
            cmd,
            pass.draws.iter().map(|d| &*d.geometry),
            &mut uploads,
        );
        let lease = Lease {
            _uploads: uploads,
            pass: Rc::clone(pass),
            page: s
                .descriptors
                .acquire(s, pass.runs().count(), pass.slots())?,
        };
        let sets = lease.page.as_ref().map_or(&[][..], descriptors::Page::sets);
        // One draw dependency covers the shader inputs and GPU-produced
        // instance and meshlet commands, including writes in prior submissions.
        let mut stages =
            vk::PipelineStageFlags::FRAGMENT_SHADER | vk::PipelineStageFlags::VERTEX_SHADER;
        let mut access = vk::AccessFlags::SHADER_READ | vk::AccessFlags::UNIFORM_READ;
        if pass.indirect.is_some() || clusters.is_some() {
            stages |= vk::PipelineStageFlags::DRAW_INDIRECT;
            access |= vk::AccessFlags::INDIRECT_COMMAND_READ;
        }
        device.cmd_pipeline_barrier(
            cmd,
            vk::PipelineStageFlags::ALL_COMMANDS,
            stages,
            vk::DependencyFlags::empty(),
            &[vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
                .dst_access_mask(access)],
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
        let indirect_base = pass.args_offset(0);
        let mut linear = 0u32;
        // Consecutive virtual pages typically share one vertex stream.
        let mut bound_vertex = None;
        for (run, &set) in pass.runs().zip(sets) {
            let mut first = run.first_slot(linear);
            let mut descriptors = [vk::DescriptorImageInfo::default(); PBR_SLOTS as usize];
            for (slot, id) in pass.textures(&run).enumerate() {
                descriptors[slot] = vk::DescriptorImageInfo::default()
                    .image_view(image(id.index()).view)
                    .image_layout(vk::ImageLayout::GENERAL);
            }
            let binding = &descriptors[..pass.slots() as usize];
            let (buffer, offset) =
                instances[usize::from(!run.driven())].ok_or("missing instance upload")?;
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
                        .dst_binding(if pass.surface_inputs.is_some() {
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
                let vertex = Rc::as_ptr(&mesh.vertex);
                if bound_vertex != Some(vertex) {
                    device.cmd_bind_vertex_buffers(cmd, 0, &mesh.vertex.arena.buffers, &[0]);
                    bound_vertex = Some(vertex);
                }
                device.cmd_bind_index_buffer(
                    cmd,
                    mesh.index.arena.buffers[0],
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
                if let Some(range) = &draws[0].meshlets {
                    let args = clusters.ok_or("missing meshlet arguments")?;
                    let mut cursor = range.start;
                    while cursor < range.end {
                        let n = (range.end - cursor).min(s.max_draws);
                        device.cmd_draw_indexed_indirect(cmd, args, 20 * u64::from(cursor), n, 20);
                        cursor += n;
                    }
                } else if run.driven() {
                    device.cmd_draw_indexed_indirect(
                        cmd,
                        buffer,
                        indirect_base + u64::from(first) * 20,
                        1,
                        20,
                    );
                } else {
                    device.cmd_draw_indexed(cmd, draws[0].count, count, 0, 0, 0);
                }
                first += count;
                linear += draws.len() as u32;
            }
        }
        device.cmd_end_render_pass(cmd);
        let color = &s.color;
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
                color.image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                dst.image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                std::slice::from_ref(&area),
            );
        } else {
            let resolve = vk::ImageResolve::default()
                .src_subresource(layers)
                .dst_subresource(layers)
                .extent(area.extent);
            device.cmd_resolve_image(
                cmd,
                color.image,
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

// Two in-flight passes cannot share writable sets. Reuse the larger completed
// window for a different texture, and allocate nothing for a clear-only pass.
#[test]
#[ignore = "requires explicitly pinned physical GPU; run with --ignored"]
fn graphics_sets_follow_surface_and_fence_lifetimes() -> Result<()> {
    use crate::native::runtime::{
        compute::ComputeBatch,
        graphics::{Draw, Pipelines, Program, SurfaceKey},
        submissions::Ticket,
    };
    if crate::native::runtime::isolation::run(
        "native::runtime::vulkan::graphics::graphics_sets_follow_surface_and_fence_lifetimes",
    )? {
        return Ok(());
    }
    let mut device = Vulkan::new(&std::env::var("TILEINK_NATIVE_GPU")?)?;
    let messages = device.validation_messages();
    {
        let surface = Rc::new(device.graphics_surface(
            SurfaceKey {
                size: [8, 8],
                blend: false,
                samples: 1,
                program: Program::Basic,
                hdr: false,
            },
            &Pipelines::default(),
        )?);
        let geometry =
            Rc::new(device.upload_geometry(&[0; 96], bytemuck::cast_slice(&[0u32, 1, 2]))?);
        let batch = |n, value| -> Result<_> {
            let mut batch = ComputeBatch::new();
            let texture = batch.texture_rgba8([1; 2], vec![value; 4])?;
            let target = batch.texture_rgba8([8; 2], vec![0; 256])?;
            batch.graphics = Some(Rc::new(Pass {
                surface: Rc::clone(&surface),
                surface_inputs: None,
                indirect: None,
                meshlet_args: None,
                draws: std::iter::repeat_with(|| Draw {
                    geometry: Rc::clone(&geometry),
                    count: 3,
                    stream: None,
                    prior: None,
                    texture,
                    candidates: None,
                    meshlets: None,
                    constants: [[0.; 4]; 8],
                })
                .take(n)
                .collect(),
                target,
            }));
            Ok(batch)
        };
        let pool = |d: &Vulkan, t: &Ticket| {
            d.pending
                .get(t)
                .unwrap()
                .graphics
                .as_ref()
                .unwrap()
                .page
                .as_ref()
                .map_or(vk::DescriptorPool::null(), descriptors::Page::pool)
        };
        let a = device.submit_compute(&batch(1, 14)?)?;
        let b = device.submit_compute(&batch(WINDOW + 1, 27)?)?;
        let second = pool(&device, &b);
        assert_ne!(pool(&device, &a), second);
        device.readback_batch(&b)?;
        let c = device.submit_compute(&batch(1, 37)?)?;
        assert_eq!(pool(&device, &c), second);
        let clear = device.submit_compute(&batch(0, 0)?)?;
        assert_eq!(pool(&device, &clear), vk::DescriptorPool::null());
        for ticket in [a, c, clear] {
            device.readback_batch(&ticket)?;
        }
    }
    drop(device);
    assert!(messages.lock().unwrap().is_empty());
    Ok(())
}
