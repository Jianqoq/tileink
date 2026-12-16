//! DXR 1.1 inline queries. Build all mesh BLAS and the instance TLAS in
//! queue order with explicit UAV barriers before reuse of the scratch range.
use super::{Dx12, Result, buffer};
use crate::native::runtime::ray::{Bottom, Build};
use std::{cell::RefCell, rc::Rc};
mod compact;
mod partition;
mod pose;
use compact::Report;
use pose::Pose;
use windows::{
    Win32::Graphics::{
        Direct3D12::*,
        Dxgi::Common::{DXGI_FORMAT_R32_UINT, DXGI_FORMAT_R32G32B32_FLOAT},
    },
    core::Interface,
};
type Inputs = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS;
type Geometry = D3D12_RAYTRACING_GEOMETRY_DESC;
pub(crate) struct Storage {
    pub(super) poses: Vec<Option<Pose>>,
    pub(super) top: ID3D12Resource,
    pub(in crate::native) bottom: Vec<Rc<Bottom>>,
    report: RefCell<Option<Report>>,
    compact: RefCell<Vec<(usize, Rc<Bottom>)>>,
    pub(super) meshes: Vec<std::rc::Rc<super::graphics::Geometry>>,
    // A clone holds only the previous TLAS allocation, avoiding a chain of old frames.
    source: Option<ID3D12Resource>,
    instances: Option<ID3D12Resource>,
    ops: Option<partition::Ops>,
    staging: Option<ID3D12Resource>,
    ranges: Vec<[u64; 3]>,
    refit: bool,
    pub(in crate::native) scratch_reused: bool,
    pub(in crate::native) top_reused: bool,
    geometry: Vec<(usize, Geometry)>,
    count: u32,
    scratch: ID3D12Resource,
}
fn blas(g: &Geometry, posed: bool) -> Inputs {
    Inputs {
        Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
        Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_TRACE
            | if posed {
                D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_ALLOW_UPDATE
            } else {
                D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_ALLOW_COMPACTION
            },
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
        let mut compact = Vec::new();
        let mut poses = Vec::new();
        let mut bottom = Vec::with_capacity(data.meshes.len());
        for (i, m) in data.meshes.iter().enumerate() {
            let previous = prior.zip(m.previous);
            let pose = m
                .pose
                .as_ref()
                .map(|input| {
                    Pose::new(
                        device,
                        input,
                        previous.and_then(|(a, i)| a.poses[i].as_ref()),
                        m.refresh,
                    )
                })
                .transpose()?;
            poses.push(pose);
            if let Some((old, slot)) = previous
                && !m.refresh
            {
                if let Some(n) = m.compact {
                    let dst = allocate(n, D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE)?;
                    bottom.push(Bottom::new(dst, n));
                    compact.push((i, Rc::clone(&old.bottom[slot])));
                } else {
                    bottom.push(Rc::clone(&old.bottom[slot]));
                }
                continue;
            }
            if let Some(cached) = &m.cached {
                bottom.push(Rc::clone(cached));
                continue;
            }
            let [(vb, _), (ib, _)] = m.geometry.buffers();
            let (vb, stride) = poses[i]
                .as_ref()
                .map_or((vb, m.stride), |p| (&p.vertices, 48));
            // SAFETY: the same immutable streams are retained for both AS and shader reads.
            let (base, index) = unsafe { (vb.GetGPUVirtualAddress(), ib.GetGPUVirtualAddress()) };
            let g = Geometry {
                Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES,
                Flags: D3D12_RAYTRACING_GEOMETRY_FLAG_OPAQUE
                    | D3D12_RAYTRACING_GEOMETRY_FLAG_NO_DUPLICATE_ANYHIT_INVOCATION,
                Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 {
                    Triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
                        VertexFormat: DXGI_FORMAT_R32G32B32_FLOAT,
                        VertexCount: m.vertices,
                        IndexCount: m.indices,
                        IndexFormat: DXGI_FORMAT_R32_UINT,
                        IndexBuffer: index,
                        VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
                            StartAddress: base,
                            StrideInBytes: u64::from(stride),
                        },
                        ..Default::default()
                    },
                },
            };
            if let Some((old, slot)) = previous {
                bottom.push(Rc::clone(&old.bottom[slot]));
            } else {
                let handle = target(&blas(&g, poses[i].is_some()))?;
                // SAFETY: the device returned a live BLAS resource.
                let size = unsafe { handle.GetDesc().Width };
                bottom.push(Bottom::new(handle, size));
            }
            geometry.push((i, g));
        }
        let count = data.count as u32;
        let matching =
            prior.filter(|s| s.count == count && s.ops.is_some() == data.partition.is_some());
        let (top, source, instances, staging, ops, top_reused) =
            if let Some(groups) = &data.partition {
                let [bytes, scratch] = partition::sizes(&dxr, groups)?;
                max_scratch = max_scratch.max(scratch);
                let old = matching.filter(|s| s.bytes()[0] >= bytes);
                let top = match old {
                    Some(s) => s.top.clone(),
                    None => allocate(
                        bytes,
                        D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE,
                    )?,
                };
                let ops = partition::Ops::new(groups, data, &bottom, upload)?;
                (top, None, None, None, Some(ops), old.is_some())
            } else {
                let packed = data
                    .instances
                    .iter()
                    .map(|p| p.packed(partition::address(&bottom[p.mesh].handle)))
                    .collect::<Vec<_>>();
                let staging = (!packed.is_empty())
                    .then(|| upload(bytemuck::cast_slice(&packed)))
                    .transpose()?;
                let instances = match matching.and_then(|s| s.instances.as_ref()) {
                    Some(input) => input.clone(),
                    None => buffer::create(
                        device,
                        data.count * 64,
                        D3D12_HEAP_TYPE_DEFAULT,
                        D3D12_RESOURCE_STATE_COMMON,
                        D3D12_RESOURCE_FLAG_NONE,
                        None,
                    )?,
                };
                let spare = matching.and_then(|s| s.source.as_ref());
                let top = match spare {
                    Some(old) => old.clone(),
                    None => target(&tlas(&instances, count))?,
                };
                (
                    top,
                    matching.map(|s| s.top.clone()),
                    Some(instances),
                    staging,
                    None,
                    spare.is_some(),
                )
            };
        // A rotated TLAS has exactly the original descriptor count and flags.
        // Its predecessor's scratch was sized for both build and update.
        let warm = prior.filter(|s| {
            // SAFETY: previous frame retains this resource.
            unsafe { s.scratch.GetDesc().Width >= max_scratch }
        });
        let scratch = match warm {
            Some(s) => s.scratch.clone(),
            None => allocate(max_scratch, D3D12_RESOURCE_STATE_COMMON)?,
        };
        let report = Report::new(
            device,
            geometry
                .iter()
                .filter_map(|(i, _)| poses[*i].is_none().then_some(*i))
                .collect(),
        )?;
        Ok(Storage {
            poses,
            report: RefCell::new(report),
            compact: RefCell::new(compact),
            top,
            top_reused,
            ops,
            scratch_reused: warm.is_some(),
            refit: data.refit,
            staging,
            ranges: if data.partition.is_some() {
                Vec::new()
            } else {
                crate::native::runtime::ray::ranges(&data.instances)
            },
            bottom,
            meshes: data
                .meshes
                .iter()
                .map(|m| std::rc::Rc::clone(&m.geometry))
                .collect(),
            source,
            instances,
            geometry,
            count,
            scratch,
        })
    }
}
impl Storage {
    pub(in crate::native) fn bytes(&self) -> [u64; 3] {
        // SAFETY: storage owns all queried resources.
        let size = |r: &ID3D12Resource| unsafe { r.GetDesc().Width };
        [
            size(&self.top) + self.source.as_ref().map_or(0, size),
            self.instances.as_ref().map_or(0, size),
            size(&self.scratch),
        ]
    }
    pub(super) fn record(&self, list: &ID3D12GraphicsCommandList) -> Result<()> {
        let dxr: ID3D12GraphicsCommandList4 = list.cast()?;
        // Queue ordering protects the alternate TLAS and shared scratch even
        // with several recorded frames in flight. Writes are only recorded
        // here, never published from the CPU before a successful submit.
        if self.top_reused {
            buffer::uav_barrier(list, &self.top);
        }
        if let (Some(staging), Some(input)) = (&self.staging, &self.instances) {
            buffer::transition(
                list,
                input,
                D3D12_RESOURCE_STATE_COMMON,
                D3D12_RESOURCE_STATE_COPY_DEST,
            );
            for &[src, dst, len] in &self.ranges {
                // SAFETY: adapter validated ordered indices and exact buffer length.
                unsafe {
                    list.CopyBufferRegion(input, dst, staging, src, len);
                }
            }
            buffer::transition(
                list,
                input,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            );
        }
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
        for (slot, g) in &self.geometry {
            let dst = &self.bottom[*slot].handle;
            let posed = self.poses[*slot].as_ref();
            if let Some(p) = posed {
                p.record(list);
                buffer::uav_barrier(list, dst);
            }
            build(
                blas(g, posed.is_some()),
                dst,
                posed.filter(|p| p.previous && self.refit).map(|_| dst),
            );
            buffer::uav_barrier(list, &self.scratch);
        }
        self.compact_commands(list, &dxr);
        if let Some(ops) = &self.ops {
            ops.record(&dxr, self)?;
            buffer::uav_barrier(list, &self.top);
        } else if let Some(input) = &self.instances {
            build(
                tlas(input, self.count),
                &self.top,
                self.source.as_ref().filter(|_| self.refit),
            );
        }
        Ok(())
    }
}
