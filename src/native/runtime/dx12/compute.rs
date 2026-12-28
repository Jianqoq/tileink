use super::super::compute::Resource;
use super::compute_texture::{self, Readback};
use super::{
    Result, buffer,
    compute_pipeline::{Pipeline, Program},
};
use crate::native::runtime::compute::ComputeBatch;
use windows::Win32::Graphics::Direct3D12::*;
#[derive(Clone)]
pub struct Frame {
    pub(super) secondary: bool,
    _reconstruction: Box<[std::rc::Rc<super::super::reconstruction::Session>]>,
    timer: Option<std::rc::Rc<super::timing::Timer>>,
    profile: Option<std::rc::Rc<super::super::profile::Capture>>,
    graphics: Option<std::rc::Rc<super::graphics::Lease>>,
    pub synchronization: Option<crate::native::interop::dx12::TargetSynchronization>,
    pub list: ID3D12GraphicsCommandList,
    allocator: ID3D12CommandAllocator,
    buffers: Vec<ID3D12Resource>,
    pub(super) textures: Vec<super::texture_cache::Image>,
    mesh_copies: Vec<std::rc::Rc<super::super::graphics::resident::Copies<ID3D12Resource>>>,
    pub(super) rays: Vec<std::rc::Rc<super::ray::Storage>>,
    pub(super) uploads: Vec<super::buffer_cache::Buffer>,
    pub(super) stream: Option<super::staging::Stream>,
    pub(super) storage: Vec<super::buffer_cache::Buffer>,
    pub(super) tables: Option<super::compute_tables::Tables>,
    dispatch_signature: Option<ID3D12CommandSignature>,
    pipelines: Vec<Pipeline>,
    pub(super) readbacks: Vec<Readback>,
}
impl Frame {
    pub(super) fn command_owners(&self) -> super::command_cache::Commands {
        super::command_cache::Commands {
            list: self.list.clone(),
            allocator: self.allocator.clone(),
        }
    }
    #[cfg(test)]
    pub(super) fn descriptor_heaps(&self) -> Vec<ID3D12DescriptorHeap> {
        self.tables.as_ref().unwrap().heaps()
    }
    #[allow(
        clippy::expect_used,
        reason = "Batch validation establishes persistent synchronized targets before command recording"
    )]
    pub(super) fn record(
        owners: &mut super::GpuOwners,
        batch: &ComputeBatch,
        secondary: bool,
    ) -> Result<Self> {
        let device = &owners.device;
        let pipelines = &owners.compute_pipelines;
        let synchronization = match &batch.synchronization {
            Some((id, crate::native::interop::Synchronization::Dx12(sync))) => Some((*id, sync)),
            None => None,
            #[cfg(feature = "vulkan")]
            _ => return Err("Vulkan synchronization requires a Vulkan context".into()),
        };
        if let Some((id, sync)) = synchronization {
            let Resource::Texture(texture) = &batch.resources()[id.index()] else {
                unreachable!("target image")
            };
            let texture = texture.persistent.as_ref().expect("registered target");
            match &texture.state.allocation {
                crate::native::runtime::texture::Allocation::Dx12(allocation) => {
                    super::synchronization::validate(device, &allocation.resource, sync)?;
                }
                #[cfg(feature = "vulkan")]
                _ => return Err("non-DX12 target synchronization".into()),
            }
        }
        // SAFETY: The batch has validated resources and bindings; recording owns same-device allocators, lists and resources until retirement.
        unsafe {
            let (pool, kind) = if secondary {
                (
                    &mut owners.compute_commands,
                    D3D12_COMMAND_LIST_TYPE_COMPUTE,
                )
            } else {
                (&mut owners.commands, D3D12_COMMAND_LIST_TYPE_DIRECT)
            };
            let super::command_cache::Commands { allocator, list } =
                super::command_cache::Commands::acquire(device, pool, kind)?;
            let mut frame = Self {
                secondary,
                timer: batch.timer.get().cloned(),
                profile: batch.profile.get().cloned(),
                _reconstruction: batch
                    .reconstructions
                    .iter()
                    .map(|p| std::rc::Rc::clone(&p.session))
                    .collect(),
                graphics: None,
                synchronization: synchronization.map(|(_, sync)| sync.clone()),
                list,
                allocator,
                buffers: Vec::new(),
                textures: Vec::new(),
                mesh_copies: vec![],
                rays: Vec::new(),
                uploads: Vec::new(),
                stream: None,
                storage: Vec::new(),
                tables: None,
                dispatch_signature: None,
                pipelines: Vec::new(),
                readbacks: Vec::new(),
            };
            if let Some(timer) = &frame.timer {
                timer.begin(&frame.list);
            }
            let profile = frame.profile.as_ref();
            if let Some(s) = profile {
                s.setup.begin(&frame.list)?;
            }
            for resource in batch.resources() {
                if let Resource::Acceleration(map) = resource {
                    if !map.built.get() {
                        let mut copies =
                            super::super::graphics::resident::Copies::new(batch.acceptance());
                        for mesh in &map.native.meshes {
                            let bytes = mesh.stage(&frame.list, &mut copies);
                            if let Some(p) = profile {
                                p.setup.copied_mesh_bytes(bytes);
                            }
                        }
                        frame.mesh_copies.push(std::rc::Rc::new(copies));
                        map.native.stage_cluster_poses(&frame.list);
                    }
                    frame.rays.push(std::rc::Rc::clone(&map.native));
                }
            }
            let gpu = super::compute_resources::Resources::record(
                device,
                &mut frame,
                batch,
                &mut owners.staging,
                &mut owners.storage,
                &mut owners.textures,
                &mut owners.streams,
            )?;
            let profile = frame.profile.as_ref();
            let mut states = vec![D3D12_RESOURCE_STATE_COPY_DEST; batch.resources().len()];
            for (index, resource) in batch.resources().iter().enumerate() {
                if let Resource::Texture(texture) = resource
                    && texture.bytes.is_empty()
                    && let Some(texture) = &texture.persistent
                {
                    match &texture.state.allocation {
                        crate::native::runtime::texture::Allocation::Dx12(allocation) => {
                            states[index] = allocation.state.get();
                        }
                        #[cfg(feature = "vulkan")]
                        _ => unreachable!("validated DX12 allocation"),
                    }
                }
            }
            for (index, resource) in batch.resources().iter().enumerate() {
                if matches!(resource, Resource::Scratch(_))
                    || matches!(resource, Resource::PersistentBuffer(upload) if upload.bytes.is_empty())
                {
                    states[index] = D3D12_RESOURCE_STATE_COMMON;
                }
            }
            if let Some((id, sync)) = synchronization {
                states[id.index()] = sync.incoming;
            }
            let mut tables = super::compute_tables::Tables::new(
                device,
                &frame.list,
                batch.passes(),
                &mut owners.tables,
            )?;
            let mut required_states =
                super::compute_bindings::RequiredStates::new(batch.resources().len());
            let mut barriers = buffer::Barriers::default();
            if let Some(s) = profile {
                s.setup.end(&frame.list)?;
            }
            for (step, command) in batch.commands().iter().enumerate() {
                let sample = profile.map(|p| &p.commands[step]);
                if !matches!(
                    command,
                    crate::native::runtime::compute::Command::Dispatch(_)
                ) && let Some(s) = sample
                {
                    s.begin(&frame.list)?;
                }

                let (pass_index, pass) = match command {
                    crate::native::runtime::compute::Command::Dispatch(index) => {
                        (*index, &batch.passes()[*index])
                    }
                    crate::native::runtime::compute::Command::BuildScene(id, input, positions) => {
                        let Resource::Acceleration(map) = &batch.resources()[id.index()] else {
                            return Err("invalid build".into());
                        };
                        for id in input.iter().chain(positions) {
                            let i = id.index();
                            let next = if input.as_ref() != Some(id) {
                                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE
                                    | D3D12_RESOURCE_STATE_COPY_SOURCE
                            } else if map.partition.is_some() {
                                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE
                                    | D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT
                            } else {
                                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE
                            };
                            if states[i] != next {
                                buffer::transition(&frame.list, gpu.get(i), states[i], next);
                                states[i] = next;
                            }
                        }
                        map.native
                            .record(&frame.list, sample.and_then(|s| s.build.as_deref()))?;
                        if let Some(s) = sample {
                            s.end(&frame.list)?;
                        }
                        continue;
                    }
                    crate::native::runtime::compute::Command::Reconstruct(index) => {
                        use windows::core::Interface;
                        let pass = batch
                            .reconstructions
                            .get(*index)
                            .ok_or("missing reconstruction")?;
                        let mut handles = [0u64; super::super::reconstruction::RTXPT_FORMATS.len()];
                        for (key, id) in pass.images.iter().enumerate() {
                            let i = id.index();
                            let tex = gpu.get(i);
                            // The NRD bridge borrows all guides in UAV state and
                            // restores them on return. Other SDKs take SRVs.
                            let state = if pass.is_denoiser() || key + 1 == pass.images.len() {
                                D3D12_RESOURCE_STATE_UNORDERED_ACCESS
                            } else {
                                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE
                            };
                            if states[i] != state {
                                buffer::transition(&frame.list, tex, states[i], state);
                                states[i] = state;
                            } else if state == D3D12_RESOURCE_STATE_UNORDERED_ACCESS {
                                buffer::uav_barrier(&frame.list, tex);
                            }
                            handles[key] = tex.as_raw() as u64;
                        }
                        pass.record(frame.list.as_raw() as usize, &handles)?;
                        tables.invalidate_binding();
                        if let Some(s) = sample {
                            s.end(&frame.list)?;
                        }
                        continue;
                    }
                    crate::native::runtime::compute::Command::CopyTexture(copy) => {
                        for (id, state) in [
                            (copy.source.index(), D3D12_RESOURCE_STATE_COPY_SOURCE),
                            (copy.destination.index(), D3D12_RESOURCE_STATE_COPY_DEST),
                        ] {
                            if states[id] != state {
                                buffer::transition(&frame.list, gpu.get(id), states[id], state);
                                states[id] = state;
                            }
                        }
                        super::compute_copy::record(
                            &frame.list,
                            gpu.get(copy.source.index()),
                            gpu.get(copy.destination.index()),
                            copy,
                        );
                        if let Some(s) = sample {
                            s.end(&frame.list)?;
                        }
                        continue;
                    }
                };
                if batch.skip_initialization(pass) {
                    continue;
                }
                let pipeline = crate::native::runtime::compute::retain_pipeline(
                    &mut frame.pipelines,
                    pipelines,
                    pass.key(),
                );
                frame.list.SetComputeRootSignature(&pipeline.signature);
                if let Program::Compute(state) = &pipeline.program {
                    frame.list.SetPipelineState(state);
                }
                required_states.collect(pass, batch.resources());
                for (id, state) in required_states.iter() {
                    // Upload constants are read-only. A streamed buffer promotes from
                    // COMMON on its sole SRV read and decays when the list completes.
                    if gpu.upload_offset(id).is_some() {
                        continue;
                    }
                    barriers.require(gpu.get(id), &mut states[id], state);
                }
                if let Some((id, _)) = pass.dispatch_args {
                    barriers.require(
                        gpu.get(id.index()),
                        &mut states[id.index()],
                        D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT,
                    );
                }
                if let Some(s) = sample {
                    s.before_barriers(&frame.list, barriers.len())?;
                }
                barriers.flush(&frame.list);
                if let Some(s) = sample {
                    s.after_barriers(&frame.list)?;
                }
                tables.write(
                    device,
                    &frame.list,
                    (pass_index, pass),
                    batch.resources(),
                    &gpu,
                    pipeline,
                )?;
                if let Some(root) = pipeline.grid {
                    let grid = [pass.grid[0], pass.grid[1], pass.grid[2], 0];
                    frame
                        .list
                        .SetComputeRoot32BitConstants(root, 4, grid.as_ptr().cast(), 0);
                }
                if let Some(s) = sample {
                    s.begin(&frame.list)?;
                }
                if let Program::RayGeneration(rays) = &pipeline.program {
                    if pass.dispatch_args.is_some() {
                        return Err("ray generation requires a direct grid".into());
                    }
                    rays.launch(&frame.list, pass.grid)?;
                } else if let Some((id, offset)) = pass.dispatch_args {
                    let i = id.index();
                    if frame.dispatch_signature.is_none() {
                        let arg = D3D12_INDIRECT_ARGUMENT_DESC {
                            Type: D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH,
                            ..Default::default()
                        };
                        let desc = D3D12_COMMAND_SIGNATURE_DESC {
                            ByteStride: 12,
                            NumArgumentDescs: 1,
                            pArgumentDescs: &raw const arg,
                            NodeMask: 0,
                        };
                        device.CreateCommandSignature(
                            &raw const desc,
                            None,
                            &raw mut frame.dispatch_signature,
                        )?;
                    }
                    frame.list.ExecuteIndirect(
                        frame
                            .dispatch_signature
                            .as_ref()
                            .ok_or("missing dispatch signature")?,
                        1,
                        gpu.get(i),
                        offset,
                        None,
                        0,
                    );
                } else {
                    frame
                        .list
                        .Dispatch(pass.grid[0], pass.grid[1], pass.grid[2]);
                }
                if let Some(s) = sample {
                    s.end(&frame.list)?;
                }
            }
            frame.tables = Some(tables);
            if let Some(pass) = &batch.graphics {
                if let Some(s) = profile.and_then(|p| p.graphics.as_ref()) {
                    s.begin(&frame.list)?;
                }
                frame.graphics = Some(super::graphics::record(
                    device,
                    &frame.list,
                    &gpu,
                    &mut states,
                    pass,
                    batch.acceptance(),
                )?);
                if let Some(s) = profile.and_then(|p| p.graphics.as_ref()) {
                    s.end(&frame.list)?;
                }
            }
            if let Some(s) = profile {
                s.finish.begin(&frame.list)?;
            }
            for id in batch.outputs() {
                let id = id.index();
                let size = batch.resources()[id].byte_len();
                if states[id] != D3D12_RESOURCE_STATE_COPY_SOURCE {
                    buffer::transition(
                        &frame.list,
                        gpu.get(id),
                        states[id],
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                    );
                    states[id] = D3D12_RESOURCE_STATE_COPY_SOURCE;
                }
                if matches!(batch.resources()[id], Resource::Texture(_)) {
                    frame.readbacks.push(compute_texture::readback(
                        device,
                        &frame.list,
                        gpu.get(id),
                        &mut owners.readbacks,
                    )?);
                    continue;
                }
                let readback = owners.readbacks.acquire(device, size)?;
                frame
                    .list
                    .CopyBufferRegion(&readback, 0, gpu.get(id), 0, size as u64);
                frame.readbacks.push(Readback::buffer(readback, size));
            }
            // Return imported images to the host's declared state, and owned
            // storage to its queue-sharing state, including after readback/copies.
            for (id, resource) in batch.resources().iter().enumerate() {
                let final_state = match resource {
                    Resource::Texture(texture) if texture.persistent.is_some() => {
                        match &texture
                            .persistent
                            .as_ref()
                            .expect("Synchronized targets are registered persistent textures")
                            .state
                            .allocation
                        {
                            crate::native::runtime::texture::Allocation::Dx12(allocation) => {
                                Some(allocation.final_state)
                            }
                            #[cfg(feature = "vulkan")]
                            _ => unreachable!("validated DX12 allocation"),
                        }
                    }
                    // The next lease starts with an unconditional full upload.
                    Resource::Texture(_) => Some(D3D12_RESOURCE_STATE_COPY_DEST),
                    Resource::PersistentBuffer(_) => Some(D3D12_RESOURCE_STATE_COMMON),
                    _ => None,
                };
                let final_state = synchronization
                    .filter(|(target, _)| target.index() == id)
                    .map(|(_, sync)| sync.outgoing)
                    .or(final_state);
                if let Some(final_state) = final_state
                    && states[id] != final_state
                {
                    buffer::transition(&frame.list, gpu.get(id), states[id], final_state);
                }
            }
            if let Some(s) = profile {
                s.finish.end(&frame.list)?;
            }
            if let Some(timer) = &frame.timer {
                timer.end(&frame.list);
                if let Some(id) = batch.clock_output {
                    let dst = gpu.get(id.index());
                    buffer::transition(
                        &frame.list,
                        dst,
                        D3D12_RESOURCE_STATE_COMMON,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                    );
                    timer.resolve(&frame.list, dst);
                    buffer::transition(
                        &frame.list,
                        dst,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        D3D12_RESOURCE_STATE_COMMON,
                    );
                }
            }
            if let Some(p) = profile {
                p.resolve(&frame.list);
            }
            (frame.buffers, frame.uploads, frame.storage) = gpu.into_owners();
            frame.list.Close()?;

            Ok(frame)
        }
    }
    pub fn readback(&self) -> Result<Vec<Vec<u8>>> {
        self.readbacks.iter().map(Readback::read).collect()
    }
}
