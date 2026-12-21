//! DXR 1.1 inline queries with optional DXR 1.2 opacity micromaps. Build all mesh BLAS and the instance TLAS in
//! queue order with explicit UAV barriers before reuse of the scratch range.
use super::{Dx12, Result, buffer};
use crate::native::runtime::ray::{Bottom, Build};
use std::{cell::RefCell, rc::Rc};
mod cluster;
mod compact;
mod micromap;
mod nvapi;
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
    pub(super) views: Rc<RefCell<super::compute_tables::GeometryViews>>,
    pub(in crate::native::runtime) has_omm: bool,
    pub(super) poses: Vec<Option<Pose>>,
    pub(super) top: ID3D12Resource,
    pub(in crate::native) bottom: Vec<Rc<Bottom>>,
    report: RefCell<Option<Report>>,
    compact: RefCell<Vec<(usize, Rc<Bottom>)>>,
    pub(super) meshes: Vec<std::rc::Rc<super::graphics::Geometry>>,
    pub(super) work: workspace::Workspace,
    ops: Option<partition::Ops>,
    clusters: Option<Rc<cluster::Ops>>,
    pub(in crate::native) metadata: Vec<[u32; 4]>,
    refit: super::super::ray::Refits,
    pub(in crate::native) scratch_reused: bool,
    pub(in crate::native) top_reused: bool,
    pub(in crate::native::runtime) standard: [u64; 2],
    geometry: Vec<(usize, Geometry, u64)>,
    groups: Vec<GroupBuild>,
    count: u32,
}
struct GroupBuild {
    first: usize,
    previous: bool,
    scratch: u64,
    parts: Vec<Geometry>,
}
impl GroupBuild {
    fn inputs(&self) -> Inputs {
        let mut inputs = blas(&self.parts[0], true);
        // D3D12_ELEMENTS_LAYOUT_ARRAY points at the first contiguous descriptor.
        inputs.NumDescs = self.parts.len() as u32;
        inputs
    }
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
    pub(in crate::native::runtime) const fn opacity_micromaps(&self) -> bool {
        // Tier 1.2 alone does not guarantee the pre-SM 6.9 pipeline flag.
        // In particular, the Windows 616 runtime reports 1.2 but rejects it.
        if !matches!(self.gpu.sdk,620..=699 | 722..=799) {
            return false;
        }
        self.gpu.ray_tier >= 12
    }
    pub(in crate::native::runtime) const fn ray_queries(&self) -> bool {
        self.gpu.ray_tier >= D3D12_RAYTRACING_TIER_1_1.0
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
        let cluster_plan = cluster::plan(&dxr, data, prior)?;
        if let Some(plan) = &cluster_plan {
            max_scratch = plan
                .scratch
                .checked_add(cluster::reserved(plan))
                .ok_or("RTX scratch size overflow")?;
        }
        let mut geometry = Vec::new();
        let mut groups = Vec::new();
        let mut parts = Vec::new();
        let mut compact = Vec::new();
        let mut poses = Vec::new();
        let mut streams = data.pose_buffers(
            |slot| Some(prior?.poses[slot].as_ref()?.vertices.clone()),
            |p| Pose::allocate(device, p),
        )?;
        let mut bottom = Vec::with_capacity(data.meshes.len());
        for (i, m) in data.meshes.iter().enumerate() {
            let previous = prior.zip(m.previous);
            let mut pose = m
                .pose
                .as_ref()
                .zip(streams[i].take())
                .map(|(input, buffer)| {
                    Pose::new(
                        buffer,
                        input,
                        previous.and_then(|(a, i)| a.poses[i].as_ref()),
                        m.refresh,
                    )
                });
            if previous.is_none()
                && let Some(p) = &mut pose
                && let Some(cutout) = m.pose.as_ref().and_then(|input| input.cutout.as_ref())
            {
                p.mask = Some(micromap::Mask::new(
                    device,
                    cutout,
                    m.indices / 3,
                    m.cluster_uv_order(),
                    prebuild,
                    &mut max_scratch,
                )?);
                p.bake = true;
            }
            poses.push(pose);
            if let Some((old, slot)) = previous
                && data.width(i) == 1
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
            if m.clustered {
                let job = cluster_plan
                    .as_ref()
                    .and_then(|p| p.slot(i))
                    .ok_or("missing cluster build")?;
                if let Some((old, slot)) = previous {
                    if old.bottom[slot].bytes < job.bytes {
                        return Err("cluster prebuild outgrew previous allocation".into());
                    }
                    bottom.push(Rc::clone(&old.bottom[slot]));
                } else {
                    let handle = allocate(
                        job.bytes,
                        D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE,
                    )?;
                    let address = partition::address(&handle);
                    bottom.push(Bottom::clustered(
                        handle,
                        job,
                        &m.clas_pool,
                        address,
                        |n| {
                            let packed = allocate(u64::from(n), D3D12_RESOURCE_STATE_COMMON)?;
                            let va = partition::address(&packed);
                            Ok((super::super::buffer::Allocation::Dx12(packed), va))
                        },
                    )?);
                }
                continue;
            }
            let [(vb, _), (ib, _)] = m.geometry.buffers();
            let stride = m.vertex_stride();
            let vb = poses[i].as_ref().map_or(vb, |p| &p.vertices);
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
            if data.width(i) != 1 {
                let first = bottom.len();
                parts.push(g);
                if parts.len() == data.width(first) {
                    let mut group = GroupBuild {
                        first,
                        scratch: 0,
                        previous: previous.is_some(),
                        parts: std::mem::take(&mut parts),
                    };
                    let dirty = data.meshes[first..=i].iter().any(|m| m.refresh);
                    let shared = if let Some((old, slot)) = previous {
                        if dirty {
                            group.scratch = prebuild(&group.inputs())[1];
                            max_scratch = max_scratch.max(group.scratch);
                        }
                        Rc::clone(&old.bottom[slot])
                    } else {
                        let [size, scratch] = prebuild(&group.inputs());
                        group.scratch = scratch;
                        max_scratch = max_scratch.max(scratch);
                        let handle =
                            allocate(size, D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE)?;
                        Bottom::new(handle, size)
                    };
                    bottom.resize(i + 1, shared);
                    if !group.previous || dirty {
                        groups.push(group);
                    }
                }
                continue;
            }
            let mask = poses[i].as_ref().and_then(|p| p.mask.as_deref());
            let [size, scratch] =
                micromap::with_geometry(&g, mask, |g| prebuild(&blas(g, poses[i].is_some())));
            max_scratch = max_scratch.max(scratch);
            if let Some((old, slot)) = previous {
                bottom.push(Rc::clone(&old.bottom[slot]));
            } else {
                let handle =
                    allocate(size, D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE)?;
                bottom.push(Bottom::new(handle, size));
            }
            geometry.push((i, g, scratch));
        }
        let clusters = cluster_plan
            .map(|p| cluster::Ops::new(device, data, p, prior, &poses, &bottom))
            .transpose()?;
        let count = data.native_count() as u32;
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
                .filter_map(|(i, _, _)| poses[*i].is_none().then_some(*i))
                .collect(),
        )?;
        let views = prior
            .filter(|old| {
                old.meshes.len() == data.meshes.len()
                    && data.meshes.iter().enumerate().all(|(i, m)| {
                        Rc::ptr_eq(&old.meshes[i], &m.geometry)
                            && match (&old.poses[i], &poses[i]) {
                                (None, None) => true,
                                (Some(a), Some(b)) => {
                                    a.vertices == b.vertices && a.bytes == b.bytes
                                }
                                _ => false,
                            }
                    })
            })
            .map(|old| Rc::clone(&old.views))
            .unwrap_or_default();
        Ok(Storage {
            views,
            clusters,
            has_omm: poses.iter().flatten().any(|p| p.mask.is_some()),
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
            groups,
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
                .map(|p| {
                    u64::from(seen.insert(p.vertices.as_raw() as usize)) * u64::from(p.bytes)
                        + p.mask.as_ref().map_or(0, |m| m.bytes)
                })
                .sum::<u64>()
    }
    pub(in crate::native) fn bytes(&self) -> [u64; 3] {
        // SAFETY: storage owns all queried resources.
        let size = |r: &ID3D12Resource| unsafe { r.GetDesc().Width };
        let [records, scratch] = self.work.sizes();
        [size(&self.top), records, scratch + self.cluster_work()]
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
        let dispatch = |mut inputs: Inputs,
                        out: &ID3D12Resource,
                        source: Option<&ID3D12Resource>,
                        offset: u64| {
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
                        ScratchAccelerationStructureData: self.work.scratch.GetGPUVirtualAddress()
                            + offset,
                    },
                    None,
                );
            }
        };
        let build = |inputs: Inputs, out: &ID3D12Resource, source: Option<&ID3D12Resource>| {
            dispatch(inputs, out, source, 0);
            buffer::uav_barrier(list, out);
        };
        if let Some(t) = timers {
            t.bottom.mark_start(list)?;
        }
        if let Some(ops) = &self.clusters {
            for slot in &ops.plan.slots {
                if let Some(p) = &self.poses[slot.index] {
                    buffer::uav_barrier(list, &self.bottom[slot.index].handle);
                    if let Some(m) = &p.mask
                        && p.bake
                    {
                        m.record(build);
                        buffer::uav_barrier(list, &self.work.scratch);
                    }
                }
            }
            ops.start(list, self);
            ops.record(&dxr, self)?;
        }
        // The first writer can be an ordinary BLAS while a grouped BLAS
        // uses the same source. Publish all uploads before either build.
        let poses = self
            .groups
            .iter()
            .flat_map(|g| {
                self.poses[g.first..g.first + g.parts.len()]
                    .iter()
                    .flatten()
            })
            .chain(
                self.geometry
                    .iter()
                    .filter_map(|(i, _, _)| self.poses[*i].as_ref()),
            );
        Pose::record_batch(list, poses);
        // Each ordinary in-place update writes a distinct BLAS. Order
        // prior readers and subsequent TLAS consumers once per batch.
        // Micromap baking and CLAS have their own scratch dependencies.
        let batched = self.refit.batch_updates()
            && self.groups.len() + self.geometry.len() > 1
            && self.clusters.is_none()
            && !self.has_omm
            && self.groups.iter().all(|g| g.previous)
            && self
                .geometry
                .iter()
                .all(|(slot, _, _)| self.poses[*slot].as_ref().is_some_and(|p| p.previous));
        if batched {
            let jobs = self
                .groups
                .iter()
                .map(|g| (g.first, g.inputs(), g.scratch))
                .chain(
                    self.geometry
                        .iter()
                        .map(|(slot, g, bytes)| (*slot, blas(g, true), *bytes)),
                );
            let mut barriers = buffer::Barriers::default();
            for (slot, _, _) in jobs.clone() {
                barriers.order_uav(&self.bottom[slot].handle);
            }
            barriers.flush(list);
            let mut pool = super::super::ray::RefitScratch::new(
                self.work.scratch_bytes,
                u64::from(D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BYTE_ALIGNMENT),
            );
            for (slot, inputs, bytes) in jobs {
                let offset = pool.reserve(bytes);
                if offset == 0 && barriers.len() != 0 {
                    buffer::uav_barrier(list, &self.work.scratch);
                }
                let dst = &self.bottom[slot].handle;
                dispatch(inputs, dst, self.refit.mesh(slot).then_some(dst), offset);
                barriers.order_uav(dst);
            }
            barriers.order_uav(&self.work.scratch);
            barriers.flush(list);
        } else {
            for group in &self.groups {
                let dst = &self.bottom[group.first].handle;
                buffer::uav_barrier(list, dst);
                build(
                    group.inputs(),
                    dst,
                    (group.previous && self.refit.mesh(group.first)).then_some(dst),
                );
                buffer::uav_barrier(list, &self.work.scratch);
            }
            for (slot, g, _) in &self.geometry {
                let dst = &self.bottom[*slot].handle;
                let posed = self.poses[*slot].as_ref();
                if posed.is_some() {
                    buffer::uav_barrier(list, dst);
                }
                let mask = posed.and_then(|p| p.mask.as_deref());
                if let Some(m) = mask
                    && posed.is_some_and(|p| p.bake)
                {
                    m.record(build);
                    buffer::uav_barrier(list, &self.work.scratch);
                }
                micromap::with_geometry(g, mask, |g| {
                    build(
                        blas(g, posed.is_some()),
                        dst,
                        posed
                            .filter(|p| p.previous && self.refit.mesh(*slot))
                            .map(|_| dst),
                    );
                });
                buffer::uav_barrier(list, &self.work.scratch);
            }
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
