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
    geometry: Vec<(usize, Geometry, bool, Option<ID3D12Resource>)>,
    poses: Vec<ID3D12Resource>,
    count: u32,
    scratch: ID3D12Resource,
}
fn blas(g: &Geometry, animated: bool) -> Inputs {
    let mut inputs = Inputs {
        Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
        Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_TRACE,
        NumDescs: 1,
        DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
        Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { pGeometryDescs: g },
    };
    if animated {
        inputs.Flags |= D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_ALLOW_UPDATE;
    }
    inputs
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
        let mut poses = Vec::new();
        let vertices = if data.vertices.is_empty() {
            None
        } else {
            Some(upload(bytemuck::cast_slice(&data.vertices))?)
        };
        let mut bottom = prior.map(|p| p.bottom.clone()).unwrap_or_default();
        for (slot, (range, pose)) in data.meshes.iter().zip(&data.posed).enumerate() {
            let input = if let Some(buffer) = pose {
                let crate::native::runtime::buffer::Allocation::Dx12(resource) =
                    &buffer.state.allocation;
                poses.push(resource.clone());
                resource
            } else if prior.is_some() {
                continue;
            } else {
                vertices.as_ref().ok_or("missing ray upload")?
            };
            // SAFETY: retained upload or GPU pose with validated byte range.
            let base = unsafe { input.GetGPUVirtualAddress() };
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
            let out = target(&blas(&g, pose.is_some()))?;
            let old = if prior.is_some() {
                Some(std::mem::replace(&mut bottom[slot], out))
            } else {
                bottom.push(out);
                None
            };
            geometry.push((slot, g, pose.is_some(), old));
        }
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
            poses,
            count,
            scratch,
        })
    }
}
impl Storage {
    pub(super) fn record(
        &self,
        list: &ID3D12GraphicsCommandList,
        reads: &mut std::collections::HashSet<u64>,
    ) -> Result<()> {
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
        for input in &self.poses {
            // A pose may be instanced in several BLASes and then read by compute.
            // Buffers decay only at ExecuteCommandLists boundaries.
            // SAFETY: the pose is a retained, nonempty buffer.
            if !reads.insert(unsafe { input.GetGPUVirtualAddress() }) {
                continue;
            }
            buffer::transition(
                list,
                input,
                D3D12_RESOURCE_STATE_COMMON,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            );
        }
        for (slot, g, animated, old) in &self.geometry {
            build(blas(g, *animated), &self.bottom[*slot], old.as_ref());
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
