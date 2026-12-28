//! One command buffer retains GPU intermediates across every pass in a batch.
#[path = "compute_bindings.rs"]
mod bindings;
#[path = "compute_dependencies.rs"]
mod dependencies;
use super::super::compute::Resource;
use super::compute_texture::Image;
enum GpuResource {
    Acceleration(std::rc::Rc<super::ray::Storage>),
    TextureTable,
    Buffer(vk::Buffer),
    Sampler(std::rc::Rc<super::compute_sampler::Sampler>),
    Image(std::rc::Rc<Image>),
}
impl GpuResource {
    fn buffer(&self) -> vk::Buffer {
        match self {
            Self::Buffer(buffer) => *buffer,
            Self::Image(_) | Self::Sampler(_) | Self::TextureTable | Self::Acceleration(_) => {
                unreachable!("validated buffer binding")
            }
        }
    }
}
use super::super::{Result, compute::ComputeBatch};
use super::{
    compute_memory::Arena,
    compute_pipeline::{Pipeline, descriptor},
};
use crate::native::shaders::BindingKind;
use ash::vk;
use std::collections::BTreeMap;

pub struct Frame {
    pipelines: Vec<Pipeline>,
    _reconstruction: Box<[std::rc::Rc<super::super::reconstruction::Session>]>,
    timer: Option<std::rc::Rc<super::timing::Timer>>,
    profile: Option<std::rc::Rc<super::super::profile::Capture>>,
    mesh_copies: super::super::graphics::resident::Copies<Arena>,
    pub(super) graphics: Option<super::graphics::Lease>,
    pub synchronization: Option<crate::native::interop::vulkan::TargetSynchronization>,
    device: ash::Device,
    pub(super) commands: super::frame_cache::Commands,
    pub(super) gpu: Option<Arena>,
    persistent_buffers: Vec<std::rc::Rc<Arena>>,
    resources: Vec<GpuResource>,
    pub(super) images: Vec<super::frame_cache::images::Lease>,
    pub(super) upload: Option<super::staging::Staging>,
    pub(super) readback: Option<super::compute_memory::readback::Readback>,
    outputs: Vec<(usize, usize)>,
    readback_size: usize,
    upload_offsets: Vec<Option<u64>>,
}
impl Frame {
    pub(super) fn retire_rays(&self) -> Result<()> {
        for r in &self.resources {
            if let GpuResource::Acceleration(s) = r {
                s.retire()?;
            }
        }
        Ok(())
    }
    #[cfg(test)]
    pub(super) fn image_identity(&self, index: usize) -> std::rc::Weak<Image> {
        let GpuResource::Image(image) = &self.resources[index] else {
            panic!("expected an image")
        };
        std::rc::Rc::downgrade(image)
    }
    #[cfg(test)]
    pub(super) fn sampler_identities(&self) -> Vec<usize> {
        self.resources
            .iter()
            .filter_map(|resource| {
                if let GpuResource::Sampler(sampler) = resource {
                    Some(std::rc::Rc::as_ptr(sampler) as usize)
                } else {
                    None
                }
            })
            .collect()
    }
    #[cfg(test)]
    pub(super) const fn command_handles(&self) -> (vk::CommandPool, vk::DescriptorPool, vk::Fence) {
        self.commands.handles()
    }
    #[cfg(test)]
    pub(super) fn storage_buffers(&self) -> &[vk::Buffer] {
        &self.gpu.as_ref().unwrap().buffers
    }
    #[allow(
        clippy::expect_used,
        reason = "Storage and upload planning precede recording and use the same resource iteration order"
    )]
    pub fn record(
        device: &ash::Device,
        memory: &vk::PhysicalDeviceMemoryProperties,
        properties: &vk::PhysicalDeviceProperties,
        family: u32,
        batch: &ComputeBatch,
        pipelines: &mut BTreeMap<String, Pipeline>,
        frame_cache: &mut super::frame_cache::Cache,
    ) -> Result<Self> {
        super::limits::resources(batch, &properties.limits)?;
        let limits = &properties.limits;
        // Include ray generation on both sides of dependencies, including
        // reuse across frames, AS updates, transfers and indirect consumers.
        let mut shaders = vk::PipelineStageFlags::COMPUTE_SHADER;
        if batch.passes().iter().any(|p| {
            p.native_source.as_ref().is_some_and(|s| {
                s.execution == super::super::program_shader::KernelExecution::RayGeneration
            })
        }) {
            shaders |= vk::PipelineStageFlags::RAY_TRACING_SHADER_KHR;
        }
        let synchronization = match &batch.synchronization {
            Some((id, crate::native::interop::Synchronization::Vulkan(sync))) => Some((*id, sync)),
            None => None,
            #[cfg(feature = "dx12")]
            _ => return Err("DX12 synchronization requires a DX12 context".into()),
        };

        let mut this = Self {
            pipelines: Vec::with_capacity(batch.passes().len()),
            timer: batch.timer.get().cloned(),
            profile: batch.profile.get().cloned(),
            _reconstruction: batch
                .reconstructions
                .iter()
                .map(|p| std::rc::Rc::clone(&p.session))
                .collect(),
            synchronization: synchronization.map(|(_, sync)| sync.clone()),
            device: device.clone(),
            commands: frame_cache.acquire_commands(device, family, batch.passes(), pipelines)?,
            mesh_copies: super::super::graphics::resident::Copies::new(batch.acceptance()),
            graphics: None,
            gpu: None,
            persistent_buffers: Vec::new(),
            resources: Vec::new(),
            images: Vec::new(),
            upload: None,
            readback: None,
            outputs: Vec::new(),
            readback_size: 0,
            upload_offsets: Vec::new(),
        };
        let uniforms = crate::native::runtime::compute::uniforms::Uniforms::new(
            batch,
            usize::try_from(limits.min_uniform_buffer_offset_alignment.max(4))?,
        )?;
        this.upload_offsets = uniforms.offsets;
        let mut upload = super::upload::Upload::new();
        upload.push(&uniforms.bytes, 1)?;
        let mut source_offsets = Vec::new();
        let mut grids = Vec::new();
        for (index, buffer) in batch.resources().iter().enumerate() {
            if let Some(offset) = this.upload_offsets[index] {
                source_offsets.push(offset);
                continue;
            }
            source_offsets.push(upload.push(buffer.bytes(), buffer.transfer_alignment())? as u64);
        }
        let grid_bytes: Vec<[u8; 16]> = batch
            .passes()
            .iter()
            .map(|pass| {
                bytemuck::cast([
                    pass.grid[0].to_le(),
                    pass.grid[1].to_le(),
                    pass.grid[2].to_le(),
                    0u32,
                ])
            })
            .collect();
        for bytes in &grid_bytes {
            grids.push(upload.push(
                bytes,
                usize::try_from(limits.min_uniform_buffer_offset_alignment.max(4))?,
            )? as u64);
        }
        for id in batch.outputs() {
            let size = batch.size(*id)?;
            this.readback_size = this
                .readback_size
                .checked_next_multiple_of(batch.resources()[id.index()].transfer_alignment())
                .ok_or("native readback alignment overflow")?;
            this.outputs.push((this.readback_size, size));
            this.readback_size = this
                .readback_size
                .checked_add(size)
                .ok_or("native readback size overflow")?;
        }
        // Append once to the existing frame staging allocation. It cannot
        // re-enter the cache until the fence for this frame has retired.
        let data;
        let instances = if let Some(pass) = &batch.graphics
            && pass.needs_upload()
        {
            data = pass.instances()?;
            Some(upload.push(
                bytemuck::cast_slice(&data),
                limits.min_uniform_buffer_offset_alignment.max(16) as usize,
            )? as u64)
        } else {
            None
        };
        if upload.len() != 0 {
            use super::super::compute::uniforms::{MAX_STREAM, read_stream};
            // The packed buffer already contains constants and grid data.
            // Bind only an aligned, bounded storage range, never the padding.
            let stream = if upload.len() <= MAX_STREAM {
                read_stream(batch).filter(|&i| {
                    source_offsets[i]
                        .is_multiple_of(limits.min_storage_buffer_offset_alignment.max(1))
                })
            } else {
                None
            };
            let staging = super::staging::Staging::prepare(
                device,
                memory,
                &upload,
                &mut frame_cache.staging,
                stream.is_some(),
            )?;
            if staging.direct
                && let Some(i) = stream
            {
                this.upload_offsets[i] = Some(source_offsets[i]);
            }
            this.upload = Some(staging);
        }
        this.gpu = Some(
            frame_cache.acquire_storage(
                device,
                memory,
                &batch
                    .resources()
                    .iter()
                    .enumerate()
                    .filter_map(|(index, b)| {
                        if this.upload_offsets[index].is_some() {
                            return None;
                        }
                        matches!(b, Resource::Buffer(_) | Resource::Scratch(_))
                            .then(|| b.byte_len() as u64)
                    })
                    .collect::<Vec<_>>(),
            )?,
        );
        let mut buffers = this
            .gpu
            .as_ref()
            .expect("Resource planning allocates each buffer and nonempty upload before recording")
            .buffers
            .iter();
        for (index, resource) in batch.resources().iter().enumerate() {
            this.resources.push(match resource {
                Resource::TextureTable(_) => GpuResource::TextureTable,
                Resource::Acceleration(map) => GpuResource::Acceleration(std::rc::Rc::clone(&map.native)),
                Resource::PersistentBuffer(upload) => {
                    let crate::native::runtime::buffer::Allocation::Vulkan(allocation) =
                        &upload.buffer.state.allocation;
                    this.persistent_buffers.push(std::rc::Rc::clone(allocation));
                    GpuResource::Buffer(allocation.buffers[0])
                }
                Resource::Buffer(_) | Resource::Scratch(_) => {
                    GpuResource::Buffer(if this.upload_offsets[index].is_some() {
                        this.upload.as_ref().expect("Resource planning allocates each buffer and nonempty upload before recording").arena.buffers[0]
                    } else {
                        *buffers.next().expect("Resource planning allocates each buffer and nonempty upload before recording")
                    })
                }
                Resource::Sampler(filter) => {
                    GpuResource::Sampler(frame_cache.samplers.get(device, *filter)?)
                }
                Resource::Texture(texture) => {
                    if let Some(texture) = &texture.persistent {
                        let crate::native::runtime::texture::Allocation::Vulkan(image) =
                            &texture.state.allocation;
                        this.resources
                            .push(GpuResource::Image(std::rc::Rc::clone(image)));
                        continue;
                    }
                    let lease = frame_cache.images.acquire(device, memory, texture)?;
                    let image = std::rc::Rc::clone(&lease.image);
                    this.images.push(lease);
                    GpuResource::Image(image)
                }
            });
        }
        if this.readback_size != 0 {
            this.readback = Some(frame_cache.readbacks.acquire(
                device,
                memory,
                this.readback_size,
            )?);
        }
        // SAFETY: The acquired command slot is retired and exclusively owned; validated resources and descriptors remain frame-owned through submission.
        unsafe {
            let command = this.commands.command;
            // A retired slot is reset and recorded again before its next submit;
            // the driver need not preserve this recording for repeated execution.
            device.begin_command_buffer(
                command,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
            let gpu = &this.resources;
            if let Some(timer) = &this.timer {
                timer.begin(command)?;
            }
            let profile = this.profile.as_ref();
            if let Some(s) = profile {
                s.setup.begin(command)?;
            }
            // Queue order alone does not make previous shader writes/reads visible
            // to range transfers in the next batch. Cover both write and reuse hazards.
            barrier(
                device,
                command,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::PipelineStageFlags::TRANSFER | shaders,
                vk::AccessFlags::MEMORY_WRITE | vk::AccessFlags::MEMORY_READ,
                vk::AccessFlags::TRANSFER_WRITE
                    | vk::AccessFlags::TRANSFER_READ
                    | vk::AccessFlags::SHADER_READ
                    | vk::AccessFlags::SHADER_WRITE,
            );

            for (i, buffer) in batch.resources().iter().enumerate() {
                if let Resource::Acceleration(map) = buffer {
                    if !map.built.get() {
                        let bytes = super::graphics::Geometry::stage(
                            device,
                            command,
                            map.native.meshes.iter().map(AsRef::as_ref),
                            &mut this.mesh_copies,
                            shaders,
                        );
                        if let Some(p) = profile {
                            p.setup.copied_mesh_bytes(bytes);
                        }
                    }
                    continue;
                }
                if this.upload_offsets[i].is_some()
                    || matches!(
                        buffer,
                        Resource::Scratch(_) | Resource::Sampler(_) | Resource::TextureTable(_)
                    )
                {
                    continue;
                }
                if let Resource::PersistentBuffer(input) = buffer {
                    if !input.copies.is_empty() {
                        let copies: Vec<_> = input
                            .copies
                            .iter()
                            .map(|&[source, destination, size]| vk::BufferCopy {
                                src_offset: source_offsets[i] + source,
                                dst_offset: destination,
                                size,
                            })
                            .collect();
                        device.cmd_copy_buffer(
                            command,
                            this.upload.as_ref().expect("Resource planning allocates each buffer and nonempty upload before recording").arena.buffers[0],
                            gpu[i].buffer(),
                            &copies,
                        );
                    }
                    continue;
                }
                if let GpuResource::Image(image) = &gpu[i] {
                    if let Resource::Texture(texture) = buffer
                        && texture.persistent.is_some()
                        && texture.bytes.is_empty()
                    {
                        if let Some((_, sync)) = synchronization.filter(|(id, _)| id.index() == i) {
                            image.acquire(command, sync.incoming, family);
                        } else {
                            if image.current_family.get() != vk::QUEUE_FAMILY_IGNORED
                                && image.current_family.get() != family
                            {
                                return Err(
                                    "external Vulkan ownership requires an explicit target use"
                                        .into(),
                                );
                            }
                            // The batch dependency above already covers GENERAL
                            // reads and writes by transfers and compute. Draws
                            // and reconstruction have their own dependencies.
                            // Keep real layout changes and external ownership.
                            let layout = image.current_layout.get();
                            if layout != vk::ImageLayout::GENERAL {
                                image.transition(command, layout, vk::ImageLayout::GENERAL);
                            }
                        }
                        continue;
                    }
                    image.upload(
                        command,
                        this.upload.as_ref().expect("Resource planning allocates each buffer and nonempty upload before recording").arena.buffers[0],
                        source_offsets[i],
                    );
                    continue;
                }
                device.cmd_copy_buffer(
                    command,
                    this.upload.as_ref().expect("Resource planning allocates each buffer and nonempty upload before recording").arena.buffers[0],
                    gpu[i].buffer(),
                    &[vk::BufferCopy {
                        src_offset: source_offsets[i],
                        dst_offset: 0,
                        size: buffer.bytes().len() as u64,
                    }],
                );
            }
            barrier(
                device,
                command,
                vk::PipelineStageFlags::TRANSFER,
                shaders,
                vk::AccessFlags::TRANSFER_WRITE,
                vk::AccessFlags::SHADER_READ
                    | vk::AccessFlags::SHADER_WRITE
                    | vk::AccessFlags::UNIFORM_READ,
            );

            let mut dependencies = dependencies::Dependencies::new(batch.resources().len());
            if let Some(s) = profile {
                s.setup.end(command)?;
            }
            for (step, operation) in batch.commands().iter().enumerate() {
                let sample = profile.map(|p| &p.commands[step]);
                if !matches!(
                    operation,
                    crate::native::runtime::compute::Command::Dispatch(_)
                ) && let Some(s) = sample
                {
                    s.begin(command)?;
                }

                let index = match operation {
                    crate::native::runtime::compute::Command::Dispatch(index) => *index,
                    crate::native::runtime::compute::Command::BuildScene(id, input, positions) => {
                        debug_assert!(input.iter().chain(positions).all(|r| r.index() < gpu.len()));
                        let Resource::Acceleration(map) = &batch.resources()[id.index()] else {
                            return Err("invalid build".into());
                        };
                        map.native.record(
                            device,
                            command,
                            shaders,
                            sample.and_then(|s| s.build.as_deref()),
                        )?;
                        if let Some(s) = sample {
                            s.end(command)?;
                        }
                        continue;
                    }
                    crate::native::runtime::compute::Command::Reconstruct(index) => {
                        use ash::vk::Handle;
                        let pass = batch
                            .reconstructions
                            .get(*index)
                            .ok_or("missing reconstruction")?;
                        let mut handles =
                            [0; 2 * super::super::reconstruction::RTXPT_FORMATS.len()];
                        for (i, id) in pass.images.iter().enumerate() {
                            let GpuResource::Image(image) = &gpu[id.index()] else {
                                unreachable!("validated reconstruction image")
                            };
                            handles[i] = image.image.as_raw();
                            handles[i + pass.images.len()] = image.view.as_raw();
                        }
                        let synchronize = || {
                            barrier(
                                device,
                                command,
                                vk::PipelineStageFlags::ALL_COMMANDS,
                                vk::PipelineStageFlags::ALL_COMMANDS,
                                vk::AccessFlags::MEMORY_WRITE,
                                vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                            );
                        };
                        synchronize();
                        pass.record(command.as_raw() as usize, &handles)?;
                        synchronize();
                        if let Some(s) = sample {
                            s.end(command)?;
                        }
                        continue;
                    }
                    crate::native::runtime::compute::Command::CopyTexture(copy) => {
                        let GpuResource::Image(source) = &gpu[copy.source.index()] else {
                            unreachable!("validated copy image")
                        };
                        let GpuResource::Image(destination) = &gpu[copy.destination.index()] else {
                            unreachable!("validated copy image")
                        };
                        source.copy_to(command, destination, copy);
                        if let Some(s) = sample {
                            s.end(command)?;
                        }
                        continue;
                    }
                };
                let pass = &batch.passes()[index];
                if batch.skip_initialization(pass) {
                    continue;
                }
                let edge = dependencies.dispatch(pass, batch.resources());
                if edge.wait {
                    if let Some(s) = sample {
                        s.before_barriers(command, 1)?;
                    }
                    let mut source = shaders;
                    let mut target = source;
                    let mut reads = vk::AccessFlags::SHADER_READ
                        | vk::AccessFlags::SHADER_WRITE
                        | vk::AccessFlags::UNIFORM_READ;
                    if edge.after_indirect {
                        source |= vk::PipelineStageFlags::DRAW_INDIRECT;
                    }
                    if pass.dispatch_args.is_some() {
                        target |= vk::PipelineStageFlags::DRAW_INDIRECT;
                        reads |= vk::AccessFlags::INDIRECT_COMMAND_READ;
                    }
                    barrier(
                        device,
                        command,
                        source,
                        target,
                        vk::AccessFlags::SHADER_WRITE,
                        reads,
                    );
                    if let Some(s) = sample {
                        s.after_barriers(command)?;
                    }
                }
                let pipeline = crate::native::runtime::compute::retain_pipeline(
                    &mut this.pipelines,
                    pipelines,
                    pass.key(),
                );
                let mut tables = pass
                    .bindings
                    .iter()
                    .filter(|(b, _)| b.kind == BindingKind::Read && b.count > 1);
                let geometry = match (tables.next(), tables.next()) {
                    (Some((_, id)), None) => match &this.resources[id.index()] {
                        GpuResource::Acceleration(map) => Some(&map.geometry_tag),
                        _ => None,
                    },
                    _ => None,
                };
                let (set, retained) = this.commands.descriptor_set(index, pipeline, geometry)?;
                this.write_bindings(
                    batch,
                    pass,
                    set,
                    grids[index],
                    retained,
                    pipeline.partial_geometry,
                )?;
                // Query instrumentation stays inline: secondary buffers do
                // not inherit pipeline-statistics queries on these devices.
                if pipeline.replay_trace && sample.is_none() && pass.dispatch_args.is_none() {
                    this.commands
                        .replay_trace(index, family, pipeline, pass.grid)?;
                    continue;
                }
                pipeline.bind(command, set);
                if let Some(s) = sample {
                    s.begin(command)?;
                }
                if let Some(trace) = pipeline.ray_generation() {
                    if pass.dispatch_args.is_some() {
                        return Err("indirect ray launches are not supported".into());
                    }
                    trace.dispatch(command, pass.grid)?;
                } else if let Some((id, offset)) = pass.dispatch_args {
                    device.cmd_dispatch_indirect(command, gpu[id.index()].buffer(), offset);
                } else {
                    device.cmd_dispatch(command, pass.grid[0], pass.grid[1], pass.grid[2]);
                }
                if let Some(s) = sample {
                    s.end(command)?;
                }
            }
            if let Some(pass) = &batch.graphics {
                if let Some(s) = profile.and_then(|p| p.graphics.as_ref()) {
                    s.begin(command)?;
                }
                let storage = pass.indirect.map(|id| (gpu[id.index()].buffer(), 0));
                let clusters = pass.meshlet_args.map(|id| gpu[id.index()].buffer());
                this.graphics = Some(super::graphics::record(
                    device,
                    command,
                    pass,
                    clusters,
                    batch.acceptance(),
                    [
                        storage,
                        instances.map(|offset| {
                            (
                                this.upload
                                    .as_ref()
                                    .expect("staged instances")
                                    .arena
                                    .buffers[0],
                                offset,
                            )
                        }),
                    ],
                    |id| match &gpu[id] {
                        GpuResource::Image(image) => image,
                        _ => unreachable!("validated graphics texture"),
                    },
                )?);
                if let Some(s) = profile.and_then(|p| p.graphics.as_ref()) {
                    s.end(command)?;
                }
            }
            if let Some(s) = profile {
                s.finish.begin(command)?;
            }
            if let Some(readback) = &this.readback {
                barrier(
                    device,
                    command,
                    vk::PipelineStageFlags::TRANSFER | shaders,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::AccessFlags::TRANSFER_WRITE | vk::AccessFlags::SHADER_WRITE,
                    vk::AccessFlags::TRANSFER_READ,
                );
                for (id, (offset, size)) in batch.outputs().iter().zip(&this.outputs) {
                    if let GpuResource::Image(image) = &gpu[id.index()] {
                        image.readback(command, readback.buffer(), *offset as u64);
                        if matches!(&batch.resources()[id.index()], Resource::Texture(texture) if texture.persistent.is_some())
                        {
                            image.transition(
                                command,
                                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                                vk::ImageLayout::GENERAL,
                            );
                        }
                        continue;
                    }
                    device.cmd_copy_buffer(
                        command,
                        gpu[id.index()].buffer(),
                        readback.buffer(),
                        &[vk::BufferCopy {
                            src_offset: 0,
                            dst_offset: *offset as u64,
                            size: *size as u64,
                        }],
                    );
                }
                barrier(
                    device,
                    command,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::HOST,
                    vk::AccessFlags::TRANSFER_WRITE,
                    vk::AccessFlags::HOST_READ,
                );
            }
            // Restore the host's declared layout before its next queue operation.
            for (index, resource) in batch.resources().iter().enumerate() {
                if matches!(resource, Resource::Texture(texture) if texture.persistent.is_some())
                    && let GpuResource::Image(image) = &gpu[index]
                {
                    if let Some((_, sync)) = synchronization.filter(|(id, _)| id.index() == index) {
                        image.release(command, sync.outgoing, family);
                    } else if image.final_layout != vk::ImageLayout::GENERAL {
                        image.transition(command, vk::ImageLayout::GENERAL, image.final_layout);
                    }
                }
            }
            if let Some(s) = profile {
                s.finish.end(command)?;
            }
            if let Some(timer) = &this.timer {
                timer.end(command)?;
                if let Some(id) = batch.clock_output {
                    barrier(
                        device,
                        command,
                        shaders,
                        vk::PipelineStageFlags::TRANSFER,
                        vk::AccessFlags::SHADER_READ,
                        vk::AccessFlags::TRANSFER_WRITE,
                    );
                    timer.resolve(command, gpu[id.index()].buffer())?;
                    barrier(
                        device,
                        command,
                        vk::PipelineStageFlags::TRANSFER,
                        shaders,
                        vk::AccessFlags::TRANSFER_WRITE,
                        vk::AccessFlags::SHADER_READ,
                    );
                }
            }
            device.end_command_buffer(command)?;
        }
        Ok(this)
    }
    pub fn readback(&self) -> Result<Vec<Vec<u8>>> {
        let Some(buffer) = &self.readback else {
            return Ok(Vec::new());
        };
        self.outputs
            .iter()
            .map(|&(offset, size)| buffer.copy(offset, size))
            .collect()
    }
}
unsafe fn barrier(
    device: &ash::Device,
    command: vk::CommandBuffer,
    src: vk::PipelineStageFlags,
    dst: vk::PipelineStageFlags,
    read: vk::AccessFlags,
    write: vk::AccessFlags,
) {
    // SAFETY: The caller supplies the live recording command and stage/access masks describing prior and following resource use.
    unsafe {
        device.cmd_pipeline_barrier(
            command,
            src,
            dst,
            vk::DependencyFlags::empty(),
            &[vk::MemoryBarrier::default()
                .src_access_mask(read)
                .dst_access_mask(write)],
            &[],
            &[],
        );
    }
}
