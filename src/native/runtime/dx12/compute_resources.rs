use super::{buffer, compute_texture};
use crate::native::runtime::{
    Result,
    compute::{ComputeBatch, Resource, uniforms::Uniforms},
};
use windows::Win32::Graphics::Direct3D12::*;

/// Owns uploads and their resource views until the enclosing submission retires.
pub(super) struct Resources {
    handles: Vec<Option<ID3D12Resource>>,
    pub(super) instances: u64,
    staging: Vec<super::buffer_cache::Buffer>,
    storage: Vec<super::buffer_cache::Buffer>,
    upload_offsets: Vec<Option<u64>>,
}

impl Resources {
    #[allow(
        clippy::expect_used,
        reason = "Packed uniform offsets refer to the nonempty uniform arena created before recording"
    )]
    pub fn record(
        device: &ID3D12Device,
        frame: &mut super::compute::Frame,
        batch: &ComputeBatch,
        staging: &mut super::buffer_cache::Pool,
        storage: &mut super::buffer_cache::Pool,
        pool: &mut super::texture_cache::Pool,
        streams: &mut super::staging::Streams,
    ) -> Result<Self> {
        let list = &frame.list;
        let textures = &mut frame.textures;
        let mut uniforms = Uniforms::new(
            batch,
            D3D12_CONSTANT_BUFFER_DATA_PLACEMENT_ALIGNMENT as usize,
        )?;
        let mut stream_index = None;
        if let Some(i) = super::super::compute::uniforms::read_stream(batch)
            && let Some(stream) = streams.prepare(device, batch.resources()[i].bytes())
        {
            stream_index = Some(i);
            frame.stream = Some(stream);
            uniforms.offsets[i] = Some(0);
        }
        // Empty / persistent-texture-only batches must not evict the previous
        // frame's upload cache: their next real draw can reuse it unchanged.
        let mut uploads = usize::from(!uniforms.bytes.is_empty())
            + usize::from(batch.graphics.as_ref().is_some_and(|p| p.needs_upload()));
        let mut stores = 0;
        for (input, offset) in batch.resources().iter().zip(&uniforms.offsets) {
            if offset.is_none() {
                uploads += usize::from(!input.bytes().is_empty());
                stores += usize::from(matches!(input, Resource::Buffer(_) | Resource::Scratch(_)));
            }
        }
        let has_uploads = uploads != 0;
        let has_storage = stores != 0;
        let mut cached = if has_uploads {
            staging.acquire_uploads(uploads)
        } else {
            Vec::new().into()
        };
        let mut cached_storage = if has_storage {
            storage.acquire(stores)
        } else {
            Vec::new().into()
        };
        // SAFETY: Batch validation bounds each upload and binding; frame ownership retains same-device buffers and texture resources through completion.
        unsafe {
            let uniform = if uniforms.bytes.is_empty() {
                None
            } else {
                Some(super::staging::prepare(
                    device,
                    &uniforms.bytes,
                    &mut cached,
                )?)
            };
            let mut this = Self {
                handles: Vec::new(),
                instances: 0,
                staging: uniform.iter().cloned().collect(),
                storage: Vec::new(),
                upload_offsets: uniforms.offsets,
            };
            if let Some(pass) = &batch.graphics
                && pass.needs_upload()
            {
                let data = pass.instances()?;
                let bytes = bytemuck::cast_slice(&data);
                let upload = super::staging::prepare(device, bytes, &mut cached)?;
                this.instances = upload.resource.GetGPUVirtualAddress();
                this.staging.push(upload);
            }
            for (index, input) in batch.resources().iter().enumerate() {
                if Some(index) == stream_index
                    && let Some(stream) = &frame.stream
                {
                    this.handles.push(Some(stream.resource.clone()));
                    continue;
                }
                if this.upload_offset(index).is_some() {
                    // Uniforms only assigns offsets into its nonempty arena.
                    let uniform = uniform.as_ref().expect("packed uniform arena");
                    this.handles.push(Some(uniform.resource.clone()));
                    continue;
                }
                if matches!(input, Resource::Sampler(_) | Resource::TextureTable(_)) {
                    this.handles.push(None);
                    continue;
                }
                if let Resource::Acceleration(map) = input {
                    this.handles.push(Some(map.native.top.clone()));
                    continue;
                }
                if let Resource::PersistentBuffer(input) = input {
                    let crate::native::runtime::buffer::Allocation::Dx12(resource) =
                        &input.buffer.state.allocation;
                    if !input.bytes.is_empty() {
                        let upload = super::staging::prepare(device, &input.bytes, &mut cached)?;
                        buffer::transition(
                            list,
                            resource,
                            D3D12_RESOURCE_STATE_COMMON,
                            D3D12_RESOURCE_STATE_COPY_DEST,
                        );
                        for &[source, destination, size] in &input.copies {
                            list.CopyBufferRegion(
                                resource,
                                destination,
                                &upload.resource,
                                source,
                                size,
                            );
                        }
                        this.staging.push(upload);
                    }
                    this.handles.push(Some(resource.clone()));
                    continue;
                }
                if let Resource::Texture(input) = input {
                    if let Some(texture) = &input.persistent
                        && input.bytes.is_empty()
                    {
                        let crate::native::runtime::texture::Allocation::Dx12(texture) =
                            &texture.state.allocation;
                        this.handles.push(Some(texture.resource.clone()));
                        continue;
                    }
                    let (texture, upload) =
                        compute_texture::upload(device, list, input, &mut cached, pool, textures)?;
                    this.handles.push(Some(texture));
                    this.staging.push(upload);
                    continue;
                }
                let size = input
                    .byte_len()
                    .div_ceil(D3D12_CONSTANT_BUFFER_DATA_PLACEMENT_ALIGNMENT as usize)
                    * D3D12_CONSTANT_BUFFER_DATA_PLACEMENT_ALIGNMENT as usize;
                let resource = super::storage::prepare(device, size, &mut cached_storage)?;
                if !input.bytes().is_empty() {
                    let upload = super::staging::prepare(device, input.bytes(), &mut cached)?;
                    buffer::transition(
                        list,
                        &resource.resource,
                        D3D12_RESOURCE_STATE_COMMON,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                    );
                    list.CopyBufferRegion(
                        &resource.resource,
                        0,
                        &upload.resource,
                        0,
                        input.bytes().len() as u64,
                    );
                    this.staging.push(upload);
                }
                this.handles.push(Some(resource.resource.clone()));
                this.storage.push(resource);
            }
            if has_uploads {
                staging.release_unused(cached);
            }
            if has_storage {
                storage.release_unused(cached_storage);
            }
            Ok(this)
        }
    }
    #[allow(
        clippy::expect_used,
        reason = "Validated buffer/image bindings refer to materialized resources, never sampler/table slots"
    )]
    pub fn get(&self, index: usize) -> &ID3D12Resource {
        self.handles[index]
            .as_ref()
            .expect("materialized compute resource")
    }
    pub fn upload_offset(&self, index: usize) -> Option<u64> {
        self.upload_offsets[index]
    }
    pub fn into_owners(
        self,
    ) -> (
        Vec<ID3D12Resource>,
        Vec<super::buffer_cache::Buffer>,
        Vec<super::buffer_cache::Buffer>,
    ) {
        (
            self.handles.into_iter().flatten().collect(),
            self.staging,
            self.storage,
        )
    }
}
