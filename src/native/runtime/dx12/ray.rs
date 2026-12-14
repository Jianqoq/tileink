//! DXR 1.1 inline queries. Build all mesh BLAS and the instance TLAS in
//! queue order with explicit UAV barriers before reuse of the scratch range.
use super::{Dx12, Result, buffer};
use crate::native::runtime::ray::Build;
use windows::{
    Win32::Graphics::{Direct3D12::*, Dxgi::Common::DXGI_FORMAT_R32G32B32_FLOAT},
    core::Interface,
};
type Inputs = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS;
type Geometry = D3D12_RAYTRACING_GEOMETRY_DESC;
pub(crate) struct Storage {
    pub(super) top: ID3D12Resource,
    bottom: Vec<ID3D12Resource>,
    _vertices: Option<ID3D12Resource>,
    // A clone holds only the previous TLAS allocation, avoiding a chain of old frames.
    source: Option<ID3D12Resource>,
    instances: ID3D12Resource,
    geometry: Vec<Geometry>,
    count: u32,
    scratch: ID3D12Resource,
}
const fn blas(g: &Geometry) -> Inputs {
    Inputs {
        Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
        Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_TRACE,
        NumDescs: 1,
        DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
        Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { pGeometryDescs: g },
    }
}
fn tlas(buf: &ID3D12Resource, n: u32) -> Inputs {
    // SAFETY: the instance allocation remains live until queue retirement.
    let addr = unsafe { buf.GetGPUVirtualAddress() };
    Inputs {
        Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL,
        Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_TRACE
            | D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_ALLOW_UPDATE,
        NumDescs: n,
        DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
        Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 {
            InstanceDescs: addr,
        },
    }
}
impl Dx12 {
    pub(in crate::native::runtime) fn ray_queries(&self) -> bool {
        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS5::default();
        let mut shader = D3D12_FEATURE_DATA_SHADER_MODEL {
            HighestShaderModel: D3D_SHADER_MODEL_6_5,
        };
        let d = &self.gpu.device;
        // SAFETY: the feature tags match both output buffers.
        unsafe {
            d.CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS5,
                (&raw mut options).cast(),
                size_of_val(&options) as u32,
            )
            .is_ok()
                && options.RaytracingTier.0 >= D3D12_RAYTRACING_TIER_1_1.0
                && d.CheckFeatureSupport(
                    D3D12_FEATURE_SHADER_MODEL,
                    (&raw mut shader).cast(),
                    size_of_val(&shader) as u32,
                )
                .is_ok()
                && shader.HighestShaderModel.0 >= D3D_SHADER_MODEL_6_5.0
                && d.cast::<ID3D12Device5>().is_ok()
        }
    }
    pub(in crate::native::runtime) fn acceleration(&self, data: &Build) -> Result<Storage> {
        let device = &self.gpu.device;
        let dxr: ID3D12Device5 = device.cast()?;
        let upload = |bytes: &[u8]| {
            buffer::create(
                device,
                bytes.len(),
                D3D12_HEAP_TYPE_UPLOAD,
                D3D12_RESOURCE_STATE_GENERIC_READ,
                D3D12_RESOURCE_FLAG_NONE,
                Some(bytes),
            )
        };
        let allocate = |size: u64, state| {
            buffer::create(
                device,
                usize::try_from(size)?,
                D3D12_HEAP_TYPE_DEFAULT,
                state,
                D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                None,
            )
        };
        let mut max_scratch = 0;
        let mut target = |input: &Inputs| -> Result<_> {
            let mut info = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
            // SAFETY: input refers to one live geometry or the packed instances below.
            unsafe { dxr.GetRaytracingAccelerationStructurePrebuildInfo(input, &raw mut info) };
            max_scratch = max_scratch
                .max(info.ScratchDataSizeInBytes)
                .max(info.UpdateScratchDataSizeInBytes);
            allocate(
                info.ResultDataMaxSizeInBytes,
                D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE,
            )
        };
        let prior = data.reuse.as_ref().map(|a| &*a.native);
        let mut geometry = Vec::new();
        let (vertices, bottom) = if let Some(old) = prior {
            (None, old.bottom.clone())
        } else {
            let vertices = upload(bytemuck::cast_slice(&data.vertices))?;
            let mut bottom = Vec::new();
            // SAFETY: one immutable position triplet per vertex. All ranges
            // are checked against data.vertices before allocating the structure.
            let base = unsafe { vertices.GetGPUVirtualAddress() };
            for range in &data.meshes {
                let g = Geometry {
                    Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES,
                    Flags: D3D12_RAYTRACING_GEOMETRY_FLAG_OPAQUE,
                    Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 {
                        Triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
                            VertexFormat: DXGI_FORMAT_R32G32B32_FLOAT,
                            VertexCount: range.end - range.start,
                            VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
                                StartAddress: base + 12 * u64::from(range.start),
                                StrideInBytes: 12,
                            },
                            ..Default::default()
                        },
                    },
                };
                bottom.push(target(&blas(&g))?);
                geometry.push(g);
            }
            (Some(vertices), bottom)
        };
        let packed = data
            .instances
            .iter()
            .enumerate()
            .map(|(i, p)| {
                // SAFETY: bottom owns the referenced BLAS through completion.
                let addr = unsafe { bottom[p.mesh].GetGPUVirtualAddress() };
                p.packed(i, addr)
            })
            .collect::<Vec<_>>();
        let count = packed.len() as u32;
        let instances = upload(bytemuck::cast_slice(&packed))?;
        let top = target(&tlas(&instances, count))?;
        let scratch = allocate(max_scratch, D3D12_RESOURCE_STATE_COMMON)?;
        Ok(Storage {
            top,
            bottom,
            _vertices: vertices,
            source: prior.filter(|s| s.count == count).map(|s| s.top.clone()),
            instances,
            geometry,
            count,
            scratch,
        })
    }
}
impl Storage {
    pub(super) fn record(&self, list: &ID3D12GraphicsCommandList) -> Result<()> {
        let dxr: ID3D12GraphicsCommandList4 = list.cast()?;
        // Default buffers start in COMMON even when a different creation
        // state is requested. Make the scratch UAV dependency explicit.
        buffer::transition(
            list,
            &self.scratch,
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        );
        let build = |mut inputs: Inputs, out: &ID3D12Resource, source: Option<&ID3D12Resource>| {
            if source.is_some() {
                inputs.Flags |= D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PERFORM_UPDATE;
            }
            // SAFETY: every address is owned by the retained Storage object.
            // Geometry references point into its immutable geometry vector.
            unsafe {
                dxr.BuildRaytracingAccelerationStructure(
                    &D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                        DestAccelerationStructureData: out.GetGPUVirtualAddress(),
                        Inputs: inputs,
                        SourceAccelerationStructureData: source
                            .map_or(0, |s| s.GetGPUVirtualAddress()),
                        ScratchAccelerationStructureData: self.scratch.GetGPUVirtualAddress(),
                    },
                    None,
                );
            }
            buffer::uav_barrier(list, out);
        };
        for (g, out) in self.geometry.iter().zip(&self.bottom) {
            build(blas(g), out, None);
            buffer::uav_barrier(list, &self.scratch);
        }
        build(
            tlas(&self.instances, self.count),
            &self.top,
            self.source.as_ref(),
        );
        Ok(())
    }
}
