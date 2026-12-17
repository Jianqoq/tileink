//! DXR 1.1 inline queries. Build all mesh BLAS and the instance TLAS in
//! queue order with explicit UAV barriers before reuse of the scratch range.
use super::{Dx12, Result, buffer};
use crate::native::runtime::ray::{Bottom, Build};
use std::{cell::RefCell, rc::Rc};
mod compact;
mod partition;
mod pose;
mod workspace;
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
    pub(super) work: workspace::Workspace,
    ops: Option<partition::Ops>,
    pub(in crate::native) metadata: Vec<[u32; 4]>,
    refit: super::super::ray::Refits,
    pub(in crate::native) scratch_reused: bool,
    pub(in crate::native) top_reused: bool,
    pub(in crate::native::runtime) standard: [u64; 2],
    geometry: Vec<(usize, Geometry)>,
    count: u32,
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
// Match Vulkan's smaller fast-build layout on frequently updated top levels.
fn tlas(addr: u64, n: u32) -> Inputs {
    Inputs {
        Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL,
        Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_BUILD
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
        let prebuild = |input: &Inputs| {
            let mut info = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
            // SAFETY: the prebuild query ignores the instance data address.
            unsafe { dxr.GetRaytracingAccelerationStructurePrebuildInfo(input, &raw mut info) };
            [
                info.ResultDataMaxSizeInBytes,
                info.ScratchDataSizeInBytes
                    .max(info.UpdateScratchDataSizeInBytes),
            ]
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
            let [size, scratch] = prebuild(&blas(&g, poses[i].is_some()));
            max_scratch = max_scratch.max(scratch);
            if let Some((old, slot)) = previous {
                bottom.push(Rc::clone(&old.bottom[slot]));
            } else {
                let handle =
                    allocate(size, D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE)?;
                bottom.push(Bottom::new(handle, size));
            }
            geometry.push((i, g));
        }
        let count = data.count as u32;
        let metadata = data.metadata(|m| partition::address(&bottom[m].handle));
        let previous = data.reusable_top();
        let standard = data.standard_sizes(|| prebuild(&tlas(0, count)));
        let ops = data
            .partition
            .as_ref()
            .map(|g| partition::Ops::new(&dxr, g, data, previous.and_then(|s| s.ops.as_ref())))
            .transpose()?;
        let plan = data.top_plan(standard, ops.as_ref().map(|o| o.sizes), max_scratch);
        let (work, scratch_reused) =
            workspace::Workspace::new(device, &plan, previous.map(|s| &s.work))?;
        let old = previous.filter(|s| s.bytes()[0] >= plan.top);
        let top = match old {
            Some(s) => s.top.clone(),
            None => allocate(
                plan.top,
                D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE,
            )?,
        };
        let top_reused = old.is_some();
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
            standard,
            ops,
            scratch_reused,
            refit: data.refits(),
            metadata,
            bottom,
            meshes: data
                .meshes
                .iter()
                .map(|m| std::rc::Rc::clone(&m.geometry))
                .collect(),
            work,
            geometry,
            count,
        })
    }
}
impl Storage {
    pub(in crate::native) fn partition_header(
        &self,
        count: usize,
        compact: bool,
    ) -> Option<[u32; 8]> {
        self.ops.as_ref().map(|_| {
            super::super::ray::partition::command(
                partition::address(&self.work.records) + 32,
                count,
                compact,
            )
        })
    }
    pub(in crate::native) fn descriptors(&self) -> super::super::buffer::Allocation {
        super::super::buffer::Allocation::Dx12(self.work.records.clone())
    }
    pub(in crate::native::runtime) fn geometry_bytes(
        &self,
        seen: &mut std::collections::BTreeSet<usize>,
    ) -> u64 {
        self.meshes
            .iter()
            .map(|m| m.profile_bytes(seen))
            .sum::<u64>()
            + self
                .poses
                .iter()
                .flatten()
                .map(|p| u64::from(p.bytes))
                .sum::<u64>()
    }
    pub(in crate::native) fn bytes(&self) -> [u64; 3] {
        // SAFETY: storage owns all queried resources.
        let size = |r: &ID3D12Resource| unsafe { r.GetDesc().Width };
        let [records, scratch] = self.work.sizes();
        [size(&self.top), records, scratch]
    }
    pub(super) fn record(
        &self,
        list: &ID3D12GraphicsCommandList,
        timers: Option<&super::super::profile::BuildTimers>,
    ) -> Result<()> {
        let dxr: ID3D12GraphicsCommandList4 = list.cast()?;
        // Queue ordering protects the in-place TLAS and shared scratch even
        // with several recorded frames in flight. Writes are only recorded
        // here, never published from the CPU before a successful submit.
        if self.top_reused {
            buffer::uav_barrier(list, &self.top);
        }
        // Default buffers start in COMMON even when a different creation
        // state is requested. Make the scratch UAV dependency explicit.
        buffer::transition(
            list,
            &self.work.scratch,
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
                        ScratchAccelerationStructureData: self.work.scratch.GetGPUVirtualAddress(),
                    },
                    None,
                );
            }
            buffer::uav_barrier(list, out);
        };
        if let Some(t) = timers {
            t.bottom.mark_start(list)?;
        }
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
                posed
                    .filter(|p| p.previous && self.refit.meshes)
                    .map(|_| dst),
            );
            buffer::uav_barrier(list, &self.work.scratch);
        }
        if let Some(t) = timers {
            t.bottom.mark_end(list)?;
        }
        self.compact_commands(list, &dxr);
        if let Some(t) = timers {
            t.top.mark_start(list)?;
        }
        if let Some(ops) = &self.ops {
            ops.record(&dxr, self)?;
            buffer::uav_barrier(list, &self.top);
        } else {
            build(
                tlas(partition::address(&self.work.records), self.count),
                &self.top,
                self.refit.top.then_some(&self.top),
            );
        }
        if let Some(t) = timers {
            t.top.mark_end(list)?;
        }
        Ok(())
    }
}
