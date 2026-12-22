//! Inline Vulkan ray queries on owned devices. Query all prerequisites before
//! enabling the feature chain. Imported devices keep their host's feature set.
use super::{
    Result, Vulkan,
    compute_memory::{Arena, align},
};
use crate::native::runtime::ray::{Bottom, Build};
use std::cell::RefCell;
pub(super) mod cluster;
mod compact;
mod micromap;
pub(super) mod partition;
mod pose;
mod workspace;
use ash::{khr, vk};
use compact::Report;
use pose::Pose;
use std::{ffi::CStr, rc::Rc};
use vk::{AccelerationStructureTypeKHR as Kind, BufferUsageFlags as U, MemoryPropertyFlags as M};
pub(super) const EXTENSIONS: [&CStr; 6] = [
    khr::buffer_device_address::NAME,
    khr::acceleration_structure::NAME,
    khr::deferred_host_operations::NAME,
    khr::ray_query::NAME,
    khr::spirv_1_4::NAME,
    khr::shader_float_controls::NAME,
];
pub(super) fn supported(
    instance: &ash::Instance,
    gpu: vk::PhysicalDevice,
    extensions: &[vk::ExtensionProperties],
) -> bool {
    if !EXTENSIONS.iter().all(|name| {
        extensions
            .iter()
            .any(|ext| ext.extension_name_as_c_str().ok() == Some(*name))
    }) {
        return false;
    }
    let mut addresses = vk::PhysicalDeviceBufferDeviceAddressFeatures::default();
    let mut structures = vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default();
    let mut queries = vk::PhysicalDeviceRayQueryFeaturesKHR::default();
    let mut features = vk::PhysicalDeviceFeatures2::default()
        .push_next(&mut addresses)
        .push_next(&mut structures)
        .push_next(&mut queries);
    // SAFETY: this physical device belongs to instance and advertises the entire chain.
    unsafe {
        instance.get_physical_device_features2(gpu, &mut features);
    }
    addresses.buffer_device_address != 0
        && structures.acceleration_structure != 0
        && queries.ray_query != 0
}
type Geometry = vk::AccelerationStructureGeometryKHR<'static>;
type Api = khr::acceleration_structure::Device;
pub(in crate::native) struct Level {
    api: Api,
    handle: vk::AccelerationStructureKHR,
    arena: Rc<Arena>,
    kind: Kind,
    dynamic: bool,
    geometry: Geometry,
    count: u32,
    group: Option<Box<Group>>,
    micromap: Option<Rc<micromap::Mask>>,
}
#[derive(Default)]
struct Group {
    parts: Vec<Geometry>,
    counts: Vec<u32>,
    ranges: Vec<vk::AccelerationStructureBuildRangeInfoKHR>,
}

impl Drop for Level {
    fn drop(&mut self) {
        // Cluster BLAS are addressed directly and have no KHR object.
        if self.handle == vk::AccelerationStructureKHR::null() {
            return;
        }
        // SAFETY: all frames referring to this level have retired. Destroy the
        // handle before the backing allocation, while the parent device lives.
        unsafe {
            self.api.destroy_acceleration_structure(self.handle, None);
        }
    }
}
enum Top {
    Standard(Rc<Level>),
    Partitioned(partition::Ops),
}
pub(crate) struct Storage {
    pub(in crate::native) maintenance: std::cell::OnceCell<Rc<super::super::Timer>>,
    // The tag covers every address and range in the geometry descriptor array.
    // It owns no GPU resources. Poses may refresh their contents in place.
    pub(super) geometry_tag: Rc<()>,
    pub(super) poses: Vec<Option<Pose>>,
    top: Top,
    pub(in crate::native) bottom: Vec<Rc<Bottom>>,
    report: RefCell<Option<Report>>,
    compact: RefCell<Vec<(usize, Rc<Bottom>)>>,
    pub(super) meshes: Vec<Rc<super::graphics::Geometry>>,
    build_meshes: Vec<usize>,
    clusters: Option<Rc<cluster::Ops>>,
    work: workspace::Workspace,
    pub(in crate::native) metadata: Vec<[u32; 4]>,
    refit: super::super::ray::Refits,
    pub(in crate::native) scratch_reused: bool,
    pub(in crate::native) top_reused: bool,
    pub(in crate::native::runtime) standard: [u64; 2],
}
fn info(
    kind: Kind,
    dynamic: bool,
    g: &[Geometry],
) -> vk::AccelerationStructureBuildGeometryInfoKHR<'_> {
    // Dynamic top levels are built or refitted every frame. Keep the
    // smaller fast-build layout for them, retaining fast-trace for meshes.
    let mut flags = if kind == Kind::TOP_LEVEL {
        vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_BUILD
    } else {
        vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE
    };
    if kind == Kind::TOP_LEVEL || dynamic {
        flags |= vk::BuildAccelerationStructureFlagsKHR::ALLOW_UPDATE;
    } else {
        flags |= vk::BuildAccelerationStructureFlagsKHR::ALLOW_COMPACTION;
    }
    vk::AccelerationStructureBuildGeometryInfoKHR::default()
        .ty(kind)
        .flags(flags)
        .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
        .geometries(g)
}
impl Vulkan {
    pub(in crate::native::runtime) const fn ray_queries(&self) -> bool {
        self.enabled.ray_queries
    }
    pub(in crate::native::runtime) fn acceleration(&self, data: &Build) -> Result<Storage> {
        let api = Api::new(&self.instance, &self.device);
        let addresses = khr::buffer_device_address::Device::new(&self.instance, &self.device);
        let device = &self.device;
        let allocate = |size, usage, flags| {
            Arena::new(
                device,
                &self.memory,
                &[size],
                usage | U::SHADER_DEVICE_ADDRESS,
                flags,
            )
        };
        let address = |buffer: &Arena| {
            // SAFETY: all buffers allocated here have SHADER_DEVICE_ADDRESS.
            unsafe {
                addresses.get_buffer_device_address(
                    &vk::BufferDeviceAddressInfo::default().buffer(buffer.buffers[0]),
                )
            }
        };
        let mut properties = vk::PhysicalDeviceAccelerationStructurePropertiesKHR::default();
        let mut limits = vk::PhysicalDeviceProperties2::default().push_next(&mut properties);
        // SAFETY: device selection guarantees this extension and physical device.
        unsafe {
            self.instance
                .get_physical_device_properties2(self.physical, &mut limits);
        }
        if data.native_count() as u64 > properties.max_instance_count {
            return Err("native ray instance count exceeds device limit".into());
        }
        let mut max_scratch = 0;
        let prebuild = |kind, geometry: &[Geometry], counts: &[u32], dynamic| {
            let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
            debug_assert_eq!(geometry.len(), counts.len());
            // SAFETY: the geometry and primitive count arrays are parallel and
            // alive until this host-side size query returns.
            unsafe {
                api.get_acceleration_structure_build_sizes(
                    vk::AccelerationStructureBuildTypeKHR::DEVICE,
                    &info(kind, dynamic, geometry),
                    counts,
                    &mut sizes,
                );
            }
            [
                sizes.acceleration_structure_size,
                sizes.build_scratch_size.max(sizes.update_scratch_size),
            ]
        };
        let level = |kind, geometry, count, arena: Rc<Arena>, dynamic| -> Result<Level> {
            let bytes = arena.capacities[0];
            let create = vk::AccelerationStructureCreateInfoKHR::default()
                .ty(kind)
                .buffer(arena.buffers[0])
                .size(bytes);
            // SAFETY: level owns the entire storage buffer, with offset zero.
            let handle = unsafe { api.create_acceleration_structure(&create, None)? };
            Ok(Level {
                api: api.clone(),
                handle,
                arena,
                kind,
                dynamic,
                geometry,
                count,
                group: None,
                micromap: None,
            })
        };
        let prior = data.reuse.as_ref().map(|a| &*a.native);
        let cluster_plan = cluster::plan(self, data, prior)?;
        if let Some(p) = &cluster_plan {
            max_scratch = p.scratch;
        }
        let mut compact = Vec::new();
        let mut poses = Vec::new();
        let mut streams = data.pose_buffers(|p| {
            let bytes = u64::from(p.size[1]) * u64::from(p.size[0]) * 16;
            allocate(
                bytes,
                U::STORAGE_BUFFER
                    | U::TRANSFER_SRC
                    | U::TRANSFER_DST
                    | U::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR,
                M::DEVICE_LOCAL,
            )
            .map(|a| crate::native::runtime::buffer::Allocation::Vulkan(Rc::new(a)))
        })?;
        let mut bottom = Vec::with_capacity(data.meshes.len());
        let mut build_meshes = Vec::new();
        let mut group = Group::default();
        for (i, m) in data.meshes.iter().enumerate() {
            let limit = u64::from(self.properties.limits.max_storage_buffer_range);
            if u64::from(m.geometry.vertex.len) > limit || u64::from(m.geometry.index.len) > limit {
                return Err("indexed mesh exceeds storage descriptor range".into());
            }
            let previous = prior.zip(m.previous);
            let pose = streams[i].take().map(|stream| Pose {
                vertices: stream.vertices,
                upload: stream.upload,
                previous: previous.is_some(),
            });
            poses.push(pose);
            if let Some((old, slot)) = previous {
                if m.refresh {
                    if m.clustered {
                        let job = cluster_plan
                            .as_ref()
                            .and_then(|p| p.slot(i))
                            .ok_or("missing cluster rebuild")?;
                        if job.bytes > old.bottom[slot].bytes {
                            return Err("cluster rebuild exceeds allocation".into());
                        }
                    } else {
                        // Refit preserves the descriptor layout, including
                        // the full geometry list of a compound BLAS.
                        max_scratch = max_scratch.max(old.bottom[slot].scratch);
                    }
                    build_meshes.push(i);
                }
                if let Some(n) = m.compact {
                    let src = &old.bottom[slot];
                    let arena =
                        allocate(n, U::ACCELERATION_STRUCTURE_STORAGE_KHR, M::DEVICE_LOCAL)?;
                    let dst = level(
                        Kind::BOTTOM_LEVEL,
                        src.handle.geometry,
                        src.handle.count,
                        Rc::new(arena),
                        false,
                    )?;
                    bottom.push(Bottom::new(dst, n, 0));
                    compact.push((i, Rc::clone(src)));
                } else {
                    bottom.push(Rc::clone(&old.bottom[slot]));
                }
                continue;
            }
            if let Some(cached) = &m.cached {
                bottom.push(Rc::clone(cached));
                continue;
            }
            build_meshes.push(i);
            let count = m.indices / 3;
            if u64::from(count) > properties.max_primitive_count {
                return Err("native ray triangle count exceeds device limit".into());
            }
            let stride = m.vertex_stride();
            let (vertex, index) = m
                .geometry
                .addresses(poses[i].as_ref().map(Pose::buffer), address);
            let micromap = m
                .pose
                .as_ref()
                .and_then(|p| p.cutout.as_ref())
                .filter(|_| self.enabled.opacity_micromaps)
                .map(|cutout| micromap::Mask::new(self, cutout, count, m.cluster_uv_order()))
                .transpose()?;
            if m.clustered {
                let job = cluster_plan
                    .as_ref()
                    .and_then(|p| p.slot(i))
                    .ok_or("missing cluster build")?;
                let arena = Rc::new(allocate(
                    job.bytes,
                    U::ACCELERATION_STRUCTURE_STORAGE_KHR | U::STORAGE_BUFFER,
                    M::DEVICE_LOCAL,
                )?);
                let dst = Level {
                    api: api.clone(),
                    handle: vk::AccelerationStructureKHR::null(),
                    arena,
                    kind: Kind::BOTTOM_LEVEL,
                    dynamic: poses[i].is_some(),
                    group: None,
                    geometry: Geometry::default(),
                    count,
                    micromap,
                };
                let base = address(&dst.arena);
                bottom.push(Bottom::clustered(dst, job, &m.clas_pool, base, |n| {
                    if n > self.properties.limits.max_storage_buffer_range {
                        return Err("animation buffer exceeds maxStorageBufferRange".into());
                    }
                    let packed = Rc::new(allocate(
                        u64::from(n),
                        U::STORAGE_BUFFER
                            | U::INDIRECT_BUFFER
                            | U::TRANSFER_DST
                            | U::TRANSFER_SRC
                            | U::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR,
                        M::DEVICE_LOCAL,
                    )?);
                    let va = address(&packed);
                    Ok((super::super::buffer::Allocation::Vulkan(packed), va))
                })?);
                continue;
            }
            let mut triangles = vk::AccelerationStructureGeometryTrianglesDataKHR::default()
                .vertex_format(vk::Format::R32G32B32_SFLOAT)
                .vertex_data(vk::DeviceOrHostAddressConstKHR {
                    device_address: vertex,
                })
                .vertex_stride(u64::from(stride))
                .max_vertex(m.vertices - 1)
                .index_type(vk::IndexType::UINT32)
                .index_data(vk::DeviceOrHostAddressConstKHR {
                    device_address: index,
                });
            // The level retains the same allocation as long as the cached
            // triangle description may be reused for a pose refit.
            if let Some(map) = &micromap {
                triangles.p_next = (&raw const map.desc).cast();
            }
            let geometry = Geometry::default()
                .geometry_type(vk::GeometryTypeKHR::TRIANGLES)
                .flags(
                    vk::GeometryFlagsKHR::OPAQUE
                        | vk::GeometryFlagsKHR::NO_DUPLICATE_ANY_HIT_INVOCATION,
                )
                .geometry(vk::AccelerationStructureGeometryDataKHR { triangles });
            let dynamic = poses[i].is_some();
            let parts = if data.width(i) == 1 {
                None
            } else {
                debug_assert!(dynamic && micromap.is_none());
                group.parts.push(geometry);
                group.counts.push(count);
                group.ranges.push(
                    vk::AccelerationStructureBuildRangeInfoKHR::default().primitive_count(count),
                );
                if group.parts.len() < data.width(bottom.len()) {
                    continue;
                }
                if group.parts.len() as u64 > properties.max_geometry_count
                    || group.counts.iter().copied().map(u64::from).sum::<u64>()
                        > properties.max_primitive_count
                {
                    return Err("posed geometry group exceeds device limit".into());
                }
                Some(Box::new(std::mem::take(&mut group)))
            };
            let [bytes, work] = if let Some(g) = &parts {
                prebuild(Kind::BOTTOM_LEVEL, &g.parts, &g.counts, dynamic)
            } else {
                prebuild(Kind::BOTTOM_LEVEL, &[geometry], &[count], dynamic)
            };
            max_scratch = max_scratch.max(work);
            let arena = allocate(
                bytes,
                U::ACCELERATION_STRUCTURE_STORAGE_KHR,
                M::DEVICE_LOCAL,
            )?;
            let mut dst = level(Kind::BOTTOM_LEVEL, geometry, count, Rc::new(arena), dynamic)?;
            dst.micromap = micromap;
            dst.group = parts;
            bottom.resize(i + 1, Bottom::new(dst, bytes, work));
        }
        let clusters = cluster_plan
            .map(|p| cluster::Ops::new(self, data, p, prior, &bottom, &poses, address))
            .transpose()?;
        let blas_address = |mesh: usize| {
            if data.meshes[mesh].clustered {
                return address(&bottom[mesh].handle.arena);
            }
            let desc = vk::AccelerationStructureDeviceAddressInfoKHR::default()
                .acceleration_structure(bottom[mesh].handle.handle);
            // SAFETY: the frame owns all bottom level structures.
            unsafe { api.get_acceleration_structure_device_address(&desc) }
        };
        let addresses = bottom
            .iter()
            .enumerate()
            .map(|(i, _)| blas_address(i))
            .collect::<Vec<_>>();
        let metadata = data.metadata(|i| addresses[i]);
        let previous = data.reusable_top();
        let mut alignment =
            u64::from(properties.min_acceleration_structure_scratch_offset_alignment);
        if clusters.is_some()
            && let Some(limits) = self.enabled.clusters
        {
            alignment = alignment.max(limits.scratch_alignment);
        }
        let count = data.native_count() as u32;
        let standard = data.standard_sizes(|| {
            let instances = vk::AccelerationStructureGeometryInstancesDataKHR::default();
            let g = Geometry::default()
                .geometry_type(vk::GeometryTypeKHR::INSTANCES)
                .geometry(vk::AccelerationStructureGeometryDataKHR { instances });
            prebuild(Kind::TOP_LEVEL, &[g], &[count], false)
        });
        let partitioned = data
            .partition
            .as_ref()
            .map(|g| partition::Plan::new(self, g, previous.and_then(Storage::ops)))
            .transpose()?;
        let plan = data.top_plan(
            standard,
            partitioned.as_ref().map(|p| [p.bytes, p.scratch]),
            max_scratch,
        );
        let (work, scratch_reused) =
            workspace::Workspace::new(self, &plan, previous.map(|s| &s.work), alignment, address)?;
        let input_address = address(&work.records);
        let input = vk::AccelerationStructureGeometryInstancesDataKHR::default().data(
            vk::DeviceOrHostAddressConstKHR {
                device_address: input_address,
            },
        );
        let geometry = Geometry::default()
            .geometry_type(vk::GeometryTypeKHR::INSTANCES)
            .geometry(vk::AccelerationStructureGeometryDataKHR { instances: input });
        let bytes = plan.top;
        let old = previous.filter(|s| s.destination().capacities[0] >= bytes);
        let top_reused = old.is_some();
        let arena = match old {
            Some(s) => Rc::clone(s.destination()),
            None => Rc::new(allocate(
                bytes,
                U::ACCELERATION_STRUCTURE_STORAGE_KHR | U::STORAGE_BUFFER,
                M::DEVICE_LOCAL,
            )?),
        };
        // The handle and the raw partitioned address may share backing
        // storage across submissions, but never a source hierarchy.
        let top = if let Some(p) = partitioned {
            Top::Partitioned(p.bind_buffers(data, arena, input_address, address))
        } else {
            let top = match old.and_then(Storage::ordinary) {
                Some(old) => Rc::clone(old),
                None => Rc::new(level(Kind::TOP_LEVEL, geometry, count, arena, false)?),
            };
            Top::Standard(top)
        };
        let report = Report::new(
            device,
            &build_meshes
                .iter()
                .copied()
                .filter(|&i| poses[i].is_none() && !data.meshes[i].clustered)
                .collect::<Vec<_>>(),
        )?;
        let geometry_tag = prior
            .filter(|old| {
                old.meshes.len() == data.meshes.len()
                    && data.meshes.iter().enumerate().all(|(i, m)| {
                        Rc::ptr_eq(&old.meshes[i], &m.geometry)
                            && match (&old.poses[i], &poses[i]) {
                                (None, None) => true,
                                (Some(a), Some(b)) => Rc::ptr_eq(&a.vertices, &b.vertices),
                                _ => false,
                            }
                    })
            })
            .map(|old| Rc::clone(&old.geometry_tag))
            .unwrap_or_default();
        Ok(Storage {
            maintenance: std::cell::OnceCell::new(),
            geometry_tag,
            clusters,
            poses,
            report: RefCell::new(report),
            compact: RefCell::new(compact),
            top,
            top_reused,
            standard,
            scratch_reused,
            refit: data.refits(),
            metadata,
            bottom,
            meshes: data.meshes.iter().map(|m| Rc::clone(&m.geometry)).collect(),
            build_meshes,
            work,
        })
    }
}
impl Storage {
    pub(in crate::native) fn partition_header(
        &self,
        count: usize,
        compact: bool,
    ) -> Option<[u32; 8]> {
        self.ops()
            .map(|ops| super::super::ray::partition::command(ops.count + 32, count, compact))
    }
    fn destination(&self) -> &Rc<Arena> {
        match &self.top {
            Top::Standard(level) => &level.arena,
            Top::Partitioned(ops) => &ops.top,
        }
    }
    const fn ordinary(&self) -> Option<&Rc<Level>> {
        match &self.top {
            Top::Standard(level) => Some(level),
            Top::Partitioned(_) => None,
        }
    }
    pub(super) const fn ops(&self) -> Option<&partition::Ops> {
        match &self.top {
            Top::Standard(_) => None,
            Top::Partitioned(ops) => Some(ops),
        }
    }
    pub(in crate::native) fn descriptors(&self) -> super::super::buffer::Allocation {
        super::super::buffer::Allocation::Vulkan(Rc::clone(&self.work.records))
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
                .filter(|p| seen.insert(Rc::as_ptr(&p.vertices) as usize))
                .map(|p| p.buffer().capacities[0])
                .sum::<u64>()
            + self
                .bottom
                .iter()
                .filter_map(|b| b.handle.micromap.as_ref())
                .map(|m| m.bytes())
                .sum::<u64>()
    }
    pub(in crate::native) fn bytes(&self) -> [u64; 3] {
        let [records, work] = self.work.sizes();
        [
            self.destination().capacities[0],
            records,
            work + self.cluster_work(),
        ]
    }
    pub(super) fn top(&self) -> Option<vk::AccelerationStructureKHR> {
        self.ordinary().map(|l| l.handle)
    }
    pub(super) fn record(
        &self,
        device: &ash::Device,
        cmd: vk::CommandBuffer,
        shaders: vk::PipelineStageFlags,
        timers: Option<&super::super::profile::BuildTimers>,
    ) -> Result<()> {
        use vk::{AccessFlags as Access, PipelineStageFlags as Stage};
        // Readers of the previous TLAS, the last scratch write and any
        // staged descriptor changes must all precede the next build.
        let build = Stage::ACCELERATION_STRUCTURE_BUILD_KHR;
        let ready = vk::MemoryBarrier::default()
            .src_access_mask(Access::MEMORY_WRITE | Access::MEMORY_READ)
            .dst_access_mask(
                Access::SHADER_READ
                    | Access::INDIRECT_COMMAND_READ
                    | Access::ACCELERATION_STRUCTURE_READ_KHR
                    | Access::ACCELERATION_STRUCTURE_WRITE_KHR,
            );
        // SAFETY: ordered on the same queue, the outer batch already guards
        // transfers against accesses from preceding frames.
        unsafe {
            device.cmd_pipeline_barrier(
                cmd,
                Stage::ALL_COMMANDS,
                build | shaders | Stage::DRAW_INDIRECT,
                vk::DependencyFlags::empty(),
                &[ready],
                &[],
                &[],
            );
        }
        self.compact_commands(device, cmd);
        if let Some(t) = timers {
            t.bottom.mark_start(cmd)?;
        }
        if let Some(t) = self.maintenance.get() {
            t.mark_start(cmd)?;
        }
        if let Some(ops) = &self.clusters {
            ops.record(device, cmd, self);
        }
        // Upload exactly the dirty pose streams. Adjacent dirty members of
        // the same group share a single native build, even if the first
        // member did not change.
        let mut last = None;
        // The base may consume up to one alignment unit of padding.
        let mut pool = super::super::ray::RefitScratch::new(
            self.work.sizes()[1] - self.work.alignment,
            self.work.alignment,
        );
        let bottom = self
            .build_meshes
            .iter()
            .filter(|&&slot| {
                let key = Rc::as_ptr(&self.bottom[slot]);
                self.clusters.is_none() && last.replace(key) != Some(key)
            })
            .map(|&slot| {
                let l = &self.bottom[slot].handle;
                let update =
                    self.refit.mesh(slot) && self.poses[slot].as_ref().is_some_and(|p| p.previous);
                // Fresh builds and micromaps keep their existing dependencies.
                let offset = pool.reserve(if update && l.micromap.is_none() {
                    self.bottom[slot].scratch
                } else {
                    0
                });
                (l, update.then_some(l), offset)
            });
        let mut jobs = bottom
            .chain(
                self.ordinary()
                    .map(|t| (t.as_ref(), self.refit.top.then_some(t.as_ref()), 0)),
            )
            .peekable();
        while let Some((l, previous, offset)) = jobs.next() {
            if l.kind == Kind::TOP_LEVEL {
                if let Some(t) = self.maintenance.get() {
                    t.mark_end(cmd)?;
                }
                if let Some(t) = timers {
                    t.bottom.mark_end(cmd)?;
                    t.top.mark_start(cmd)?;
                }
            }
            if previous.is_none()
                && let Some(map) = &l.micromap
            {
                map.record(device, cmd);
            }
            let geometries = match &l.group {
                Some(group) => group.parts.as_slice(),
                None => std::slice::from_ref(&l.geometry),
            };
            let mut job = info(l.kind, l.dynamic, geometries)
                .dst_acceleration_structure(l.handle)
                .scratch_data(vk::DeviceOrHostAddressKHR {
                    device_address: self.work.scratch + offset,
                });
            if let Some(old) = previous {
                job = job
                    .mode(vk::BuildAccelerationStructureModeKHR::UPDATE)
                    .src_acceleration_structure(old.handle);
            }
            let range =
                vk::AccelerationStructureBuildRangeInfoKHR::default().primitive_count(l.count);
            let ranges = match &l.group {
                Some(group) => group.ranges.as_slice(),
                None => std::slice::from_ref(&range),
            };
            let fence = vk::MemoryBarrier::default()
                .src_access_mask(Access::ACCELERATION_STRUCTURE_WRITE_KHR)
                .dst_access_mask(
                    Access::ACCELERATION_STRUCTURE_READ_KHR
                        | Access::ACCELERATION_STRUCTURE_WRITE_KHR,
                );
            // SAFETY: the frame retains all inputs and output objects. Each
            // BLAS is scheduled once. A nonzero next offset is disjoint.
            // Publish the batch before scratch reuse, TLAS build or queries.
            unsafe {
                l.api
                    .cmd_build_acceleration_structures(cmd, &[job], &[ranges]);
                if jobs.peek().is_some_and(|&(_, _, next)| next != 0) {
                    continue;
                }
                device.cmd_pipeline_barrier(
                    cmd,
                    Stage::ACCELERATION_STRUCTURE_BUILD_KHR,
                    Stage::ACCELERATION_STRUCTURE_BUILD_KHR | shaders,
                    vk::DependencyFlags::empty(),
                    &[fence],
                    &[],
                    &[],
                );
            }
        }
        if let Some(ops) = self.ops() {
            if let Some(t) = timers {
                t.bottom.mark_end(cmd)?;
                t.top.mark_start(cmd)?;
            }
            ops.record(device, cmd, self.work.scratch, shaders);
        }
        if let Some(t) = timers {
            t.top.mark_end(cmd)?;
        }
        self.report_sizes(device, cmd);
        Ok(())
    }
}
