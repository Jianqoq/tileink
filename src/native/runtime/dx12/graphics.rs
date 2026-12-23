//! The attachment pair stays private to this viewport. Copying its resolved
//! color keeps imported UAV-only destinations legal and leaves 2D allocations unchanged.
mod pipeline;
use super::super::graphics::{Pass, WINDOW, WINDOW_BYTES};
use super::super::graphics::{mesh, resident::Copies};
use super::{Dx12, Result, buffer, compute_resources::Resources};
use std::rc::Rc;
use windows::Win32::Graphics::{
    Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, Direct3D12::*, Dxgi::Common::*,
};

pub(crate) type Geometry = mesh::Buffers<ID3D12Resource>;
pub(crate) type GeometryPool = mesh::Pool<ID3D12Resource>;
pub(crate) type Transfer = mesh::Transfer<ID3D12Resource>;
pub(crate) type Filled = mesh::Filled<ID3D12Resource>;
pub(crate) type UploadCache = super::super::graphics::resident::Reuse<ID3D12Resource>;

impl Geometry {
    pub(super) fn stage(
        &self,
        list: &ID3D12GraphicsCommandList,
        uploads: &mut Copies<ID3D12Resource>,
    ) -> u64 {
        let mut bytes = 0;
        for page in self.pages() {
            if let Some(src) = uploads.stage(&page.staging) {
                let used = page.used();
                bytes += used;
                // SAFETY: the first consumer freezes the populated prefix.
                // The lease holds source and destination until retirement.
                unsafe {
                    list.CopyBufferRegion(&page.buffer, 0, src, 0, used);
                }
                buffer::transition(
                    list,
                    &page.buffer,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER
                        | D3D12_RESOURCE_STATE_INDEX_BUFFER
                        | D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                );
            }
        }
        bytes
    }
}

pub(crate) struct Surface {
    pub(crate) slots: u32,
    extended: bool,
    format: DXGI_FORMAT,
    multisampled: bool,
    size: [u32; 2],
    color: ID3D12Resource,
    _depth: ID3D12Resource,
    rtv: ID3D12DescriptorHeap,
    dsv: ID3D12DescriptorHeap,
    state: Rc<Pipeline>,
}
pub(crate) struct Pipeline {
    idle: std::cell::RefCell<Vec<(u32, ID3D12DescriptorHeap)>>,
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
    indexed: ID3D12CommandSignature,
}
pub(super) struct Lease {
    _uploads: Copies<ID3D12Resource>,
    pass: Rc<Pass>,
    views: ID3D12DescriptorHeap,
    capacity: u32,
}
impl Drop for Lease {
    fn drop(&mut self) {
        // Only the last frame clone may recycle its shader-visible descriptors.
        let mut idle = self.pass.surface.state.idle.borrow_mut();
        if idle.len() < 8 {
            idle.push((self.capacity, self.views.clone()));
        }
    }
}

fn heap(
    device: &ID3D12Device,
    kind: D3D12_DESCRIPTOR_HEAP_TYPE,
    count: u32,
) -> Result<ID3D12DescriptorHeap> {
    let desc = D3D12_DESCRIPTOR_HEAP_DESC {
        Type: kind,
        NumDescriptors: count,
        Flags: if kind == D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV {
            D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE
        } else {
            D3D12_DESCRIPTOR_HEAP_FLAG_NONE
        },
        NodeMask: 0,
    };
    // SAFETY: Descriptor count is nonzero and shader visibility is restricted to SRV heaps.
    Ok(unsafe { device.CreateDescriptorHeap(&raw const desc)? })
}
fn attachment(
    device: &ID3D12Device,
    size: [u32; 2],
    depth: bool,
    samples: u32,
    color_format: DXGI_FORMAT,
) -> Result<ID3D12Resource> {
    let (format, flags, state) = if depth {
        (
            DXGI_FORMAT_D32_FLOAT,
            D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
            D3D12_RESOURCE_STATE_DEPTH_WRITE,
        )
    } else {
        (
            color_format,
            D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            D3D12_RESOURCE_STATE_RENDER_TARGET,
        )
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(size[0]),
        Height: size[1],
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: samples,
            Quality: 0,
        },
        Flags: flags,
        ..Default::default()
    };
    let props = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        CreationNodeMask: 1,
        VisibleNodeMask: 1,
        ..Default::default()
    };
    let mut resource = None;
    // Match the first operations of every pass so the driver can use fast
    // attachment clears and the validation layer sees the exact clear format.
    let clear = D3D12_CLEAR_VALUE {
        Format: format,
        Anonymous: if depth {
            D3D12_CLEAR_VALUE_0 {
                DepthStencil: D3D12_DEPTH_STENCIL_VALUE {
                    Depth: 1.,
                    Stencil: 0,
                },
            }
        } else {
            D3D12_CLEAR_VALUE_0 { Color: [0.; 4] }
        },
    };
    // SAFETY: The caller has validated the target extent and these are fixed single-sample formats.
    unsafe {
        device.CreateCommittedResource(
            &raw const props,
            D3D12_HEAP_FLAG_NONE,
            &raw const desc,
            state,
            Some(&raw const clear),
            &raw mut resource,
        )?;
    }
    use crate::native::runtime::allocations::{self, AllocationKind as Kind};
    let resource = resource.ok_or("DX12 Attachment creation returned no resource")?;
    allocations::dx(
        device,
        &resource,
        &desc,
        D3D12_HEAP_TYPE_DEFAULT,
        Kind::Attachment,
    );
    Ok(resource)
}
fn compile(
    device: &ID3D12Device,
    identity: &[u8],
    messages: &super::validation::Validation,
    key: super::super::graphics::SurfaceKey,
) -> Result<Pipeline> {
    let format = if key.hdr {
        DXGI_FORMAT_R16G16B16A16_FLOAT
    } else {
        DXGI_FORMAT_R8G8B8A8_UNORM
    };

    let (root, pipeline) = pipeline::create(device, key, identity, messages, format)?;
    let argument = D3D12_INDIRECT_ARGUMENT_DESC {
        Type: D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED,
        ..Default::default()
    };
    let desc = D3D12_COMMAND_SIGNATURE_DESC {
        ByteStride: 20,
        NumArgumentDescs: 1,
        pArgumentDescs: &raw const argument,
        NodeMask: 0,
    };
    let mut signature = None;
    // SAFETY: The single argument consumes the five words written by
    // visibility.hlsl, with no root arguments or embedded pointers.
    unsafe {
        device.CreateCommandSignature(&raw const desc, None, &raw mut signature)?;
    }
    Ok(Pipeline {
        indexed: signature.ok_or("missing indexed command signature")?,
        root,
        pso: pipeline,
        idle: std::cell::RefCell::default(),
    })
}
impl mesh::TransferDevice for Dx12 {
    type Buffer = ID3D12Resource;

    fn alignment(&self) -> usize {
        D3D12_RAW_UAV_SRV_BYTE_ALIGNMENT as usize
    }

    fn host(&self, bytes: usize) -> Result<Self::Buffer> {
        buffer::create(
            &self.gpu.device,
            bytes,
            D3D12_HEAP_TYPE_UPLOAD,
            D3D12_RESOURCE_STATE_GENERIC_READ,
            D3D12_RESOURCE_FLAG_NONE,
            None,
        )
    }
    fn local(&self, bytes: usize) -> Result<Self::Buffer> {
        buffer::create(
            &self.gpu.device,
            bytes,
            D3D12_HEAP_TYPE_DEFAULT,
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_FLAG_NONE,
            None,
        )
    }

    fn write_host(staging: &Self::Buffer, offset: usize, data: &mesh::Payload<'_>) -> Result<()> {
        let end = offset
            .checked_add(data.len)
            .ok_or("geometry upload overflow")?;
        // SAFETY: The upload heap has a live device resource for this call.
        if end as u64 > unsafe { staging.GetDesc() }.Width {
            return Err("geometry upload outside staging page".into());
        }
        let range = D3D12_RANGE {
            Begin: offset,
            End: end,
        };
        // SAFETY: only a pending upload heap is mapped. The allocator checked
        // the entire destination range and the list cannot consume it yet.
        unsafe {
            let mut pointer = std::ptr::null_mut();
            staging.Map(0, Some(&D3D12_RANGE::default()), Some(&raw mut pointer))?;
            data.copy_to(pointer.cast::<u8>().add(offset));
            staging.Unmap(0, Some(&raw const range));
        }
        Ok(())
    }
}
impl Dx12 {
    pub(crate) fn supports_samples(&self, samples: u32) -> bool {
        let device = &self.gpu.device;
        [
            DXGI_FORMAT_R8G8B8A8_UNORM,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
            DXGI_FORMAT_D32_FLOAT,
        ]
        .into_iter()
        .all(|format| {
            let mut query = D3D12_FEATURE_DATA_MULTISAMPLE_QUALITY_LEVELS {
                Format: format,
                SampleCount: samples,
                ..Default::default()
            };
            // SAFETY: The feature selects this exact query layout and size.
            let ok = unsafe {
                super::features::check(device, D3D12_FEATURE_MULTISAMPLE_QUALITY_LEVELS, &mut query)
            };
            ok && query.NumQualityLevels > 0
        })
    }
    pub(in crate::native::runtime) fn graphics_compiler(
        &self,
    ) -> impl Fn(super::super::graphics::SurfaceKey) -> Result<Pipeline> + Send + use<> {
        let device = self.gpu.device.clone();
        let identity = self.gpu.cache_identity.clone();
        let messages = self.gpu.messages.clone();
        move |key| compile(&device, &identity, &messages, key)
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
            DXGI_FORMAT_R16G16B16A16_FLOAT
        } else {
            DXGI_FORMAT_R8G8B8A8_UNORM
        };
        let device = &self.gpu.device;
        if samples > 1 && !self.supports_samples(samples) {
            return Err(format!("unsupported {samples}x viewport MSAA").into());
        }
        let state = cache.get(key, || {
            compile(device, &self.gpu.cache_identity, &self.gpu.messages, key)
        })?;
        let color = attachment(device, size, false, samples, format)?;
        let depth = attachment(device, size, true, samples, format)?;
        let rtv = heap(device, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1)?;
        let dsv = heap(device, D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 1)?;
        // SAFETY: The view formats are implicit in the two compatible resources.
        unsafe {
            device.CreateRenderTargetView(&color, None, rtv.GetCPUDescriptorHandleForHeapStart());
            device.CreateDepthStencilView(&depth, None, dsv.GetCPUDescriptorHandleForHeapStart());
        }
        Ok(Surface {
            slots: key.program.slots(),
            extended: matches!(
                key.program,
                super::super::graphics::Program::VisibilityExtended
                    | super::super::graphics::Program::CutoutExtended
            ),
            format,
            multisampled: samples > 1,
            size,
            color,
            _depth: depth,
            rtv,
            dsv,
            state,
        })
    }
}

pub(super) fn record(
    device: &ID3D12Device,
    list: &ID3D12GraphicsCommandList,
    gpu: &Resources,
    states: &mut [D3D12_RESOURCE_STATES],
    pass: &Rc<Pass>,
    accepted: Rc<std::cell::Cell<bool>>,
) -> Result<Rc<Lease>> {
    let mut uploads = Copies::new(accepted);
    for draw in &pass.draws {
        let mesh = &draw.geometry;
        mesh.stage(list, &mut uploads);
    }
    let surface = &pass.surface;
    let [width, height] = surface.size;
    let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    let required = u32::try_from(pass.runs().count().max(1) * pass.slots() as usize)?;
    let (capacity, views) = {
        let mut idle = surface.state.idle.borrow_mut();
        if let Some(index) = idle.iter().position(|(size, _)| *size >= required) {
            idle.swap_remove(index)
        } else {
            if idle.len() >= 8 {
                idle.pop();
            }
            (required, heap(device, kind, required)?)
        }
    };
    let mut transition = |i: usize, next| {
        if states[i] != next {
            buffer::transition(list, gpu.get(i), states[i], next);
            states[i] = next;
        }
    };
    // SAFETY: The submission retains all buffers, attachments and per-frame
    // descriptors. Instance ranges partition the validated upload in order.
    unsafe {
        list.SetGraphicsRootSignature(&surface.state.root);
        list.SetPipelineState(&surface.state.pso);
        list.SetDescriptorHeaps(&[Some(views.clone())]);
        let rtv = surface.rtv.GetCPUDescriptorHandleForHeapStart();
        let dsv = surface.dsv.GetCPUDescriptorHandleForHeapStart();
        list.OMSetRenderTargets(1, Some(&raw const rtv), true, Some(&raw const dsv));
        list.ClearRenderTargetView(rtv, &[0.; 4], None);
        list.ClearDepthStencilView(dsv, D3D12_CLEAR_FLAG_DEPTH, 1., 0, None);
        list.RSSetViewports(&[D3D12_VIEWPORT {
            Width: width as f32,
            Height: height as f32,
            MaxDepth: 1.,
            ..Default::default()
        }]);
        list.RSSetScissorRects(&[windows::Win32::Foundation::RECT {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        }]);
        list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        let stride = device.GetDescriptorHandleIncrementSize(kind);
        let mut cpu = views.GetCPUDescriptorHandleForHeapStart();
        let mut handle = views.GetGPUDescriptorHandleForHeapStart();
        let indirect = pass.indirect.map(|id| {
            transition(
                id.index(),
                D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT
                    | D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER,
            );
            gpu.get(id.index())
        });
        let clusters = pass.meshlet_args.map(|id| {
            transition(id.index(), D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT);
            gpu.get(id.index())
        });
        let indirect_base = pass.args_offset(0);
        let mut linear = 0u32;
        // Consecutive virtual pages typically share one vertex stream.
        let mut bound_vertex = None;
        for run in pass.runs() {
            let mut first = run.first_slot(linear);
            let args = indirect.filter(|_| run.driven());
            let instances = args.map_or(gpu.instances, |b| b.GetGPUVirtualAddress());
            list.SetGraphicsRootDescriptorTable(0, handle);
            list.SetGraphicsRootConstantBufferView(
                1,
                instances + u64::from(first / WINDOW as u32) * WINDOW_BYTES,
            );
            for (slot, resource) in pass.textures(&run).enumerate() {
                let texture = resource.index();
                transition(
                    texture,
                    if slot >= 4 || slot == 0 || pass.surface_inputs.is_none() {
                        D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE
                            | D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE
                    } else {
                        D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE
                    },
                );
                device.CreateShaderResourceView(gpu.get(texture), None, cpu);
                cpu.ptr += stride as usize;
                handle.ptr += u64::from(stride);
            }
            for draws in run.meshes() {
                let draw = &draws[0];
                let mesh = &draw.geometry;
                let vertex = mesh.vertex.key();
                if bound_vertex != Some(vertex) {
                    list.IASetVertexBuffers(
                        0,
                        Some(&[D3D12_VERTEX_BUFFER_VIEW {
                            BufferLocation: mesh.vertex.page.buffer.GetGPUVirtualAddress()
                                + mesh.vertex.offset,
                            SizeInBytes: mesh.vertex.len,
                            StrideInBytes: if surface.extended || pass.surface_inputs.is_some() {
                                88
                            } else {
                                32
                            },
                        }]),
                    );
                    bound_vertex = Some(vertex);
                }
                list.IASetIndexBuffer(Some(&D3D12_INDEX_BUFFER_VIEW {
                    BufferLocation: mesh.index.page.buffer.GetGPUVirtualAddress()
                        + mesh.index.offset,
                    SizeInBytes: mesh.index.len,
                    Format: DXGI_FORMAT_R32_UINT,
                }));
                let count = draw
                    .candidates
                    .as_ref()
                    .map_or(draws.len() as u32, |s| s.end - s.start);
                list.SetGraphicsRoot32BitConstant(2, first % WINDOW as u32, 0);
                if let Some(range) = &draw.meshlets {
                    list.ExecuteIndirect(
                        &surface.state.indexed,
                        range.end - range.start,
                        clusters.ok_or("missing meshlet arguments")?,
                        u64::from(range.start) * 20,
                        None,
                        0,
                    );
                } else if let Some(args) = args {
                    list.ExecuteIndirect(
                        &surface.state.indexed,
                        1,
                        args,
                        indirect_base + u64::from(first) * 20,
                        None,
                        0,
                    );
                } else {
                    list.DrawIndexedInstanced(draw.count, count, 0, 0, 0);
                }
                first += count;
                linear += draws.len() as u32;
            }
        }
        let color = &surface.color;
        let target = pass.target.index();
        let (source, destination) = if surface.multisampled {
            (
                D3D12_RESOURCE_STATE_RESOLVE_SOURCE,
                D3D12_RESOURCE_STATE_RESOLVE_DEST,
            )
        } else {
            (
                D3D12_RESOURCE_STATE_COPY_SOURCE,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )
        };
        transition(target, destination);
        buffer::transition(list, color, D3D12_RESOURCE_STATE_RENDER_TARGET, source);
        if surface.multisampled {
            list.ResolveSubresource(gpu.get(target), 0, color, 0, surface.format);
        } else {
            list.CopyResource(gpu.get(target), color);
        }
        buffer::transition(list, color, source, D3D12_RESOURCE_STATE_RENDER_TARGET);
    }
    Ok(Rc::new(Lease {
        _uploads: uploads,
        pass: Rc::clone(pass),
        views,
        capacity,
    }))
}
