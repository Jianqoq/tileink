//! Inline Vulkan ray queries on owned devices. Query all prerequisites before
//! enabling the feature chain. Imported devices keep their host's feature set.
use super::{
    Result, Vulkan,
    compute_memory::{Arena, align},
    upload::Upload,
};
use crate::native::runtime::ray::Build;
use ash::{khr, vk};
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
struct Level {
    api: Api,
    handle: vk::AccelerationStructureKHR,
    _arena: Arena,
    kind: Kind,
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
    top: Rc<Level>,
    bottom: Vec<Rc<Level>>,
    builds: Vec<(usize, bool, Option<Rc<Level>>)>,
    poses: Vec<Rc<Arena>>,
    source: Option<Rc<Level>>,
    _vertices: Option<Arena>,
    _instances: Arena,
    _scratch: Arena,
    scratch: u64,
}
fn info(
    kind: Kind,
    g: &Geometry,
    animated: bool,
) -> vk::AccelerationStructureBuildGeometryInfoKHR<'_> {
    let mut flags = vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE;
    if kind == Kind::TOP_LEVEL || animated {
        flags |= vk::BuildAccelerationStructureFlagsKHR::ALLOW_UPDATE;
    }
    vk::AccelerationStructureBuildGeometryInfoKHR::default()
        .ty(kind)
        .flags(flags)
        .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
        .geometries(std::slice::from_ref(g))
}
impl Vulkan {
    pub(in crate::native::runtime) const fn ray_queries(&self) -> bool {
        self.enabled.lighting.queries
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
                U::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR,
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
        if data.instances.len() as u64 > properties.max_instance_count {
            return Err("native ray instance count exceeds device limit".into());
        }
        let mut max_scratch = 0;
        let mut level = |kind, geometry, count, animated| -> Result<Level> {
            let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
            // SAFETY: each level has exactly one geometry with one primitive count.
            unsafe {
                api.get_acceleration_structure_build_sizes(
                    vk::AccelerationStructureBuildTypeKHR::DEVICE,
                    &info(kind, &geometry, animated),
                    &[count],
                    &mut sizes,
                );
            }
            max_scratch = max_scratch
                .max(sizes.build_scratch_size)
                .max(sizes.update_scratch_size);
            let arena = allocate(
                sizes.acceleration_structure_size,
                U::ACCELERATION_STRUCTURE_STORAGE_KHR,
                M::DEVICE_LOCAL,
            )?;
            let create = vk::AccelerationStructureCreateInfoKHR::default()
                .ty(kind)
                .buffer(arena.buffers[0])
                .size(sizes.acceleration_structure_size);
            // SAFETY: level owns the entire storage buffer, with offset zero.
            let handle = unsafe { api.create_acceleration_structure(&create, None)? };
            Ok(Level {
                api: api.clone(),
                handle,
                _arena: arena,
                kind,
                geometry,
                count,
            })
        };
        let prior = data.reuse.as_ref().map(|a| &*a.native);
        let vertices = if data.vertices.is_empty() {
            None
        } else {
            Some(upload(bytemuck::cast_slice(&data.vertices))?)
        };
        let mut bottom = prior.map(|p| p.bottom.clone()).unwrap_or_default();
        let mut builds = Vec::new();
        let mut poses = Vec::new();
        for (slot, (range, pose)) in data.meshes.iter().zip(&data.posed).enumerate() {
            let input = if let Some(buffer) = pose {
                let crate::native::runtime::buffer::Allocation::Vulkan(arena) =
                    &buffer.state.allocation;
                poses.push(std::rc::Rc::clone(arena));
                arena.as_ref()
            } else if prior.is_some() {
                continue;
            } else {
                vertices.as_ref().ok_or("missing ray upload")?
            };
            let count = (range.end - range.start) / 3;
            if u64::from(count) > properties.max_primitive_count {
                return Err("native ray triangle count exceeds device limit".into());
            }
            let triangles = vk::AccelerationStructureGeometryTrianglesDataKHR::default()
                .vertex_format(vk::Format::R32G32B32_SFLOAT)
                .vertex_data(vk::DeviceOrHostAddressConstKHR {
                    device_address: address(input) + u64::from(range.start) * 12,
                })
                .vertex_stride(12)
                .max_vertex(count * 3 - 1)
                .index_type(vk::IndexType::NONE_KHR);
            let geometry = Geometry::default()
                .geometry_type(vk::GeometryTypeKHR::TRIANGLES)
                .flags(vk::GeometryFlagsKHR::OPAQUE)
                .geometry(vk::AccelerationStructureGeometryDataKHR { triangles });
            let out = Rc::new(level(Kind::BOTTOM_LEVEL, geometry, count, pose.is_some())?);
            let old = if prior.is_some() {
                Some(std::mem::replace(&mut bottom[slot], out))
            } else {
                bottom.push(out);
                None
            };
            builds.push((slot, pose.is_some(), old));
        }
        let packed = data
            .instances
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let desc = vk::AccelerationStructureDeviceAddressInfoKHR::default()
                    .acceleration_structure(bottom[p.mesh].handle);
                // SAFETY: the handle and all referenced bottom-level storage are live.
                p.packed(i, unsafe {
                    api.get_acceleration_structure_device_address(&desc)
                })
            })
            .collect::<Vec<_>>();
        let instances = upload(bytemuck::cast_slice(&packed))?;
        let input = vk::AccelerationStructureGeometryInstancesDataKHR::default().data(
            vk::DeviceOrHostAddressConstKHR {
                device_address: address(&instances),
            },
        );
        let geometry = Geometry::default()
            .geometry_type(vk::GeometryTypeKHR::INSTANCES)
            .geometry(vk::AccelerationStructureGeometryDataKHR { instances: input });
        let top = level(Kind::TOP_LEVEL, geometry, packed.len() as u32, false)?;
        let alignment = u64::from(properties.min_acceleration_structure_scratch_offset_alignment);
        let scratch = allocate(max_scratch + alignment, U::STORAGE_BUFFER, M::DEVICE_LOCAL)?;
        let offset = align(address(&scratch), alignment)?;
        Ok(Storage {
            source: prior
                .filter(|s| s.top.count == top.count)
                .map(|s| Rc::clone(&s.top)),
            top: Rc::new(top),
            bottom,
            _vertices: vertices,
            builds,
            poses,
            _instances: instances,
            _scratch: scratch,
            scratch: offset,
        })
    }
}
impl Storage {
    pub(super) fn top(&self) -> vk::AccelerationStructureKHR {
        self.top.handle
    }
    pub(super) fn record(&self, device: &ash::Device, cmd: vk::CommandBuffer) {
        use vk::{AccessFlags as Access, PipelineStageFlags as Stage};
        // Keep only the immediately preceding allocation alive. A fresh
        // destination lets other views finish reading the older hierarchy.
        if !self.poses.is_empty() {
            let ready = vk::MemoryBarrier::default()
                .src_access_mask(Access::SHADER_WRITE)
                .dst_access_mask(Access::SHADER_READ);
            // SAFETY: shader writes on the same queue precede these BLAS reads.
            unsafe {
                device.cmd_pipeline_barrier(
                    cmd,
                    Stage::COMPUTE_SHADER,
                    Stage::ACCELERATION_STRUCTURE_BUILD_KHR,
                    vk::DependencyFlags::empty(),
                    &[ready],
                    &[],
                    &[],
                );
            }
        }
        let bottom = self
            .builds
            .iter()
            .map(|(slot, animated, old)| (&*self.bottom[*slot], *animated, old.as_deref()));
        for (l, animated, previous) in bottom.chain([(&*self.top, false, self.source.as_deref())]) {
            let mut job = info(l.kind, &l.geometry, animated)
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
    }
}
