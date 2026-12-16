//! Inline Vulkan ray queries on owned devices. Query all prerequisites before
//! enabling the feature chain. Imported devices keep their host's feature set.
use super::{
    Result, Vulkan,
    compute_memory::{Arena, align},
    upload::Upload,
};
use crate::native::runtime::ray::{Bottom, Build};
use std::cell::RefCell;
mod compact;
pub(super) mod partition;
mod pose;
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
    arena: Arena,
    kind: Kind,
    dynamic: bool,
    geometry: Geometry,
    count: u32,
}
impl Drop for Level {
    fn drop(&mut self) {
        // SAFETY: all frames referring to this level have retired. Destroy the
        // handle before the backing allocation, while the parent device lives.
        unsafe {
            self.api.destroy_acceleration_structure(self.handle, None);
        }
    }
}
pub(crate) struct Storage {
    pub(super) poses: Vec<Option<Pose>>,
    top: Option<Rc<Level>>,
    pub(super) ops: Option<partition::Ops>,
    pub(in crate::native) bottom: Vec<Rc<Bottom>>,
    report: RefCell<Option<Report>>,
    compact: RefCell<Vec<(usize, Rc<Bottom>)>>,
    pub(super) meshes: Vec<Rc<super::graphics::Geometry>>,
    build_meshes: Vec<usize>,
    source: Option<Rc<Level>>,
    instances: Option<Rc<Arena>>,
    staging: Option<Arena>,
    copies: Vec<vk::BufferCopy>,
    refit: bool,
    pub(in crate::native) scratch_reused: bool,
    pub(in crate::native) top_reused: bool,
    workspace: Rc<Arena>,
    scratch: u64,
}
fn info(
    kind: Kind,
    dynamic: bool,
    g: &Geometry,
) -> vk::AccelerationStructureBuildGeometryInfoKHR<'_> {
    let mut flags = vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE;
    if kind == Kind::TOP_LEVEL || dynamic {
        flags |= vk::BuildAccelerationStructureFlagsKHR::ALLOW_UPDATE;
    } else {
        flags |= vk::BuildAccelerationStructureFlagsKHR::ALLOW_COMPACTION;
    }
    vk::AccelerationStructureBuildGeometryInfoKHR::default()
        .ty(kind)
        .flags(flags)
        .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
        .geometries(std::slice::from_ref(g))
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
        let upload = |bytes: &[u8]| -> Result<_> {
            let arena = allocate(
                bytes.len() as u64,
                U::TRANSFER_SRC,
                M::HOST_VISIBLE | M::HOST_COHERENT,
            )?;
            let mut staged = Upload::new();
            staged.push(bytes, 1)?;
            arena.write(&staged)?;
            Ok(arena)
        };
        let mut properties = vk::PhysicalDeviceAccelerationStructurePropertiesKHR::default();
        let mut limits = vk::PhysicalDeviceProperties2::default().push_next(&mut properties);
        // SAFETY: device selection guarantees this extension and physical device.
        unsafe {
            self.instance
                .get_physical_device_properties2(self.physical, &mut limits);
        }
        if data.count as u64 > properties.max_instance_count {
            return Err("native ray instance count exceeds device limit".into());
        }
        let mut max_scratch = 0;
        let mut level =
            |kind, geometry, count, compact: Option<u64>, dynamic: bool| -> Result<Level> {
                let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
                // SAFETY: each level has exactly one geometry with one primitive count.
                unsafe {
                    api.get_acceleration_structure_build_sizes(
                        vk::AccelerationStructureBuildTypeKHR::DEVICE,
                        &info(kind, dynamic, &geometry),
                        &[count],
                        &mut sizes,
                    );
                }
                max_scratch = max_scratch
                    .max(sizes.build_scratch_size)
                    .max(sizes.update_scratch_size);
                let bytes = compact.unwrap_or(sizes.acceleration_structure_size);
                let arena = allocate(
                    bytes,
                    U::ACCELERATION_STRUCTURE_STORAGE_KHR,
                    M::DEVICE_LOCAL,
                )?;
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
                })
            };
        let prior = data.reuse.as_ref().map(|a| &*a.native);
        let mut compact = Vec::new();
        let mut poses = Vec::new();
        let mut bottom = Vec::with_capacity(data.meshes.len());
        let mut build_meshes = Vec::new();
        for (i, m) in data.meshes.iter().enumerate() {
            let [(vb, _), (ib, offset)] = m.geometry.buffers();
            let limit = u64::from(self.properties.limits.max_storage_buffer_range);
            if vb.capacities[0] > limit || ib.capacities[0] - offset > limit {
                return Err("indexed mesh exceeds storage descriptor range".into());
            }
            let previous = prior.zip(m.previous);
            let pose = m
                .pose
                .as_ref()
                .map(|p| {
                    let prev = previous.and_then(|(s, j)| s.poses[j].as_ref());
                    let bytes = u64::from(p.rows) * 768 * 16;
                    let vertices = match prev {
                        Some(old) => Rc::clone(&old.vertices),
                        None => Rc::new(allocate(
                            bytes,
                            U::TRANSFER_DST
                                | U::STORAGE_BUFFER
                                | U::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR,
                            M::DEVICE_LOCAL,
                        )?),
                    };
                    Ok::<_, Box<dyn std::error::Error>>(Pose::new(p, vertices, prev.is_some()))
                })
                .transpose()?;
            poses.push(pose);
            if let Some((old, slot)) = previous {
                if m.refresh {
                    build_meshes.push(i);
                }
                if let Some(n) = m.compact {
                    let src = &old.bottom[slot];
                    let dst = level(
                        Kind::BOTTOM_LEVEL,
                        src.handle.geometry,
                        src.handle.count,
                        Some(n),
                        false,
                    )?;
                    bottom.push(Bottom::new(dst, n));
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
            let (vb, stride) = poses[i]
                .as_ref()
                .map_or((vb, m.stride), |p| (&*p.vertices, 48));
            let triangles = vk::AccelerationStructureGeometryTrianglesDataKHR::default()
                .vertex_format(vk::Format::R32G32B32_SFLOAT)
                .vertex_data(vk::DeviceOrHostAddressConstKHR {
                    device_address: address(vb),
                })
                .vertex_stride(u64::from(stride))
                .max_vertex(m.vertices - 1)
                .index_type(vk::IndexType::UINT32)
                .index_data(vk::DeviceOrHostAddressConstKHR {
                    device_address: address(ib) + offset,
                });
            let geometry = Geometry::default()
                .geometry_type(vk::GeometryTypeKHR::TRIANGLES)
                .flags(
                    vk::GeometryFlagsKHR::OPAQUE
                        | vk::GeometryFlagsKHR::NO_DUPLICATE_ANY_HIT_INVOCATION,
                )
                .geometry(vk::AccelerationStructureGeometryDataKHR { triangles });
            let dst = level(
                Kind::BOTTOM_LEVEL,
                geometry,
                count,
                None,
                poses[i].is_some(),
            )?;
            let bytes = dst.arena.capacities[0];
            bottom.push(Bottom::new(dst, bytes));
        }
        let blas_address = |mesh: usize| {
            let desc = vk::AccelerationStructureDeviceAddressInfoKHR::default()
                .acceleration_structure(bottom[mesh].handle.handle);
            // SAFETY: the frame owns all bottom level structures.
            unsafe { api.get_acceleration_structure_device_address(&desc) }
        };
        let (top, source, instances, staging, copies, ops, top_reused) = if let Some(groups) =
            &data.partition
        {
            let (ops, bytes) = partition::Ops::create(self, data, groups, blas_address, address)?;
            max_scratch = max_scratch.max(bytes);
            (
                None,
                None,
                None,
                None,
                Vec::new(),
                Some(ops),
                groups.updating(data),
            )
        } else {
            let packed = data
                .instances
                .iter()
                .map(|p| p.packed(blas_address(p.mesh)))
                .collect::<Vec<_>>();
            let matching = prior.filter(|s| {
                s.top
                    .as_ref()
                    .is_some_and(|t| t.count as usize == data.count)
            });
            let staging = (!packed.is_empty())
                .then(|| upload(bytemuck::cast_slice(&packed)))
                .transpose()?;
            let copies = crate::native::runtime::ray::ranges(&data.instances)
                .into_iter()
                .map(|[src, dst, len]| {
                    vk::BufferCopy::default()
                        .src_offset(src)
                        .dst_offset(dst)
                        .size(len)
                })
                .collect();
            let instances = match matching.and_then(|s| s.instances.as_ref()) {
                Some(old) => Rc::clone(old),
                None => Rc::new(allocate(
                    data.count as u64 * 64,
                    U::TRANSFER_DST | U::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR,
                    M::DEVICE_LOCAL,
                )?),
            };
            let input = vk::AccelerationStructureGeometryInstancesDataKHR::default().data(
                vk::DeviceOrHostAddressConstKHR {
                    device_address: address(&instances),
                },
            );
            let geometry = Geometry::default()
                .geometry_type(vk::GeometryTypeKHR::INSTANCES)
                .geometry(vk::AccelerationStructureGeometryDataKHR { instances: input });
            let spare = matching.and_then(|s| s.source.as_ref());
            let top = match spare {
                Some(old) => Rc::clone(old),
                None => Rc::new(level(
                    Kind::TOP_LEVEL,
                    geometry,
                    data.count as u32,
                    None,
                    false,
                )?),
            };
            (
                Some(top),
                matching.and_then(|s| s.top.clone()),
                Some(instances),
                staging,
                copies,
                None,
                spare.is_some(),
            )
        };
        let alignment = u64::from(properties.min_acceleration_structure_scratch_offset_alignment);
        let warm = prior.filter(|s| s.workspace.capacities[0] >= max_scratch + alignment);
        let workspace = match warm {
            Some(s) => Rc::clone(&s.workspace),
            None => Rc::new(allocate(
                max_scratch + alignment,
                U::STORAGE_BUFFER,
                M::DEVICE_LOCAL,
            )?),
        };
        let offset = align(address(&workspace), alignment)?;
        let report = Report::new(
            device,
            &build_meshes
                .iter()
                .copied()
                .filter(|&i| poses[i].is_none())
                .collect::<Vec<_>>(),
        )?;
        Ok(Storage {
            poses,
            report: RefCell::new(report),
            compact: RefCell::new(compact),
            source,
            ops,
            top,
            top_reused,
            scratch_reused: warm.is_some(),
            refit: data.refit,
            staging,
            copies,
            bottom,
            meshes: data.meshes.iter().map(|m| Rc::clone(&m.geometry)).collect(),
            build_meshes,
            instances,
            workspace,
            scratch: offset,
        })
    }
}
impl Storage {
    pub(in crate::native) fn bytes(&self) -> [u64; 3] {
        let top = self
            .top
            .iter()
            .chain(self.source.iter())
            .map(|l| l.arena.capacities[0])
            .sum::<u64>()
            + self.ops.as_ref().map_or(0, |o| o.top.capacities[0]);
        [
            top,
            self.instances.as_ref().map_or(0, |a| a.capacities[0]),
            self.workspace.capacities[0],
        ]
    }
    pub(super) fn top(&self) -> Option<vk::AccelerationStructureKHR> {
        self.top.as_ref().map(|l| l.handle)
    }
    pub(super) fn record(&self, device: &ash::Device, cmd: vk::CommandBuffer) {
        use vk::{AccessFlags as Access, PipelineStageFlags as Stage};
        // Readers of a retired TLAS slot, the last scratch write and any
        // staged descriptor changes must all precede the next build.
        for &i in &self.build_meshes {
            if let Some(p) = &self.poses[i] {
                p.record(cmd);
            }
        }
        let build = Stage::ACCELERATION_STRUCTURE_BUILD_KHR;
        let ready = vk::MemoryBarrier::default()
            .src_access_mask(Access::MEMORY_WRITE | Access::MEMORY_READ)
            .dst_access_mask(
                Access::SHADER_READ
                    | Access::ACCELERATION_STRUCTURE_READ_KHR
                    | Access::ACCELERATION_STRUCTURE_WRITE_KHR,
            );
        // SAFETY: ordered on the same queue, the outer batch already guards
        // transfers against accesses from preceding frames.
        unsafe {
            if let (Some(staging), Some(instances)) = (&self.staging, &self.instances) {
                device.cmd_copy_buffer(cmd, staging.buffers[0], instances.buffers[0], &self.copies);
            }
            device.cmd_pipeline_barrier(
                cmd,
                Stage::ALL_COMMANDS,
                build | Stage::COMPUTE_SHADER,
                vk::DependencyFlags::empty(),
                &[ready],
                &[],
                &[],
            );
        }
        self.compact_commands(device, cmd);
        let bottom = self.build_meshes.iter().map(|&slot| {
            let l = &self.bottom[slot].handle;
            (
                l,
                self.poses[slot]
                    .as_ref()
                    .filter(|p| p.previous && self.refit)
                    .map(|_| l),
            )
        });
        for (l, previous) in bottom.chain(
            self.top
                .as_deref()
                .map(|t| (t, self.source.as_deref().filter(|_| self.refit))),
        ) {
            let mut job = info(l.kind, l.dynamic, &l.geometry)
                .dst_acceleration_structure(l.handle)
                .scratch_data(vk::DeviceOrHostAddressKHR {
                    device_address: self.scratch,
                });
            if let Some(old) = previous {
                job = job
                    .mode(vk::BuildAccelerationStructureModeKHR::UPDATE)
                    .src_acceleration_structure(old.handle);
            }
            let range =
                vk::AccelerationStructureBuildRangeInfoKHR::default().primitive_count(l.count);
            let fence = vk::MemoryBarrier::default()
                .src_access_mask(Access::ACCELERATION_STRUCTURE_WRITE_KHR)
                .dst_access_mask(
                    Access::ACCELERATION_STRUCTURE_READ_KHR
                        | Access::ACCELERATION_STRUCTURE_WRITE_KHR,
                );
            // SAFETY: the frame retains all inputs and output objects. Serialize
            // scratch reuse, BLAS references and subsequent compute ray queries.
            unsafe {
                l.api
                    .cmd_build_acceleration_structures(cmd, &[job], &[&[range]]);
                device.cmd_pipeline_barrier(
                    cmd,
                    Stage::ACCELERATION_STRUCTURE_BUILD_KHR,
                    Stage::ACCELERATION_STRUCTURE_BUILD_KHR | Stage::COMPUTE_SHADER,
                    vk::DependencyFlags::empty(),
                    &[fence],
                    &[],
                    &[],
                );
            }
        }
        if let Some(ops) = &self.ops {
            ops.record(device, cmd, self.scratch);
        }
        self.report_sizes(device, cmd);
    }
}
