//! `VK_NV_cluster_acceleration_structure` (revision 4). ash 0.38 predates
//! the extension. These are its feature, property and explicit-destination
//! command layouts, as defined in `vulkan_core.h`.
use super::super::upload::Upload;
use super::*;
use crate::native::runtime::{
    buffer::Allocation,
    ray::cluster::{BUILD, Limits, Operation, Plan, Source, TRIANGLES, VERTICES},
};
use std::ffi::c_void;

pub(in crate::native::runtime::vulkan) const NAME: &CStr = c"VK_NV_cluster_acceleration_structure";
const BASE: i32 = 1_000_569_000;
#[repr(C)]
pub(in crate::native::runtime::vulkan) struct Feature {
    tag: i32,
    pub(in crate::native::runtime::vulkan) next: *mut c_void,
    enabled: u32,
}
#[repr(C)]
struct Properties {
    tag: i32,
    next: *mut c_void,
    max_vertices: u32,
    max_triangles: u32,
    scratch: u32,
    cluster: u32,
    template: u32,
    bottom: u32,
    bounds: u32,
    max_geometry: u32,
}
impl Feature {
    pub(in crate::native::runtime::vulkan) fn negotiate(
        instance: &ash::Instance,
        gpu: vk::PhysicalDevice,
        available: bool,
    ) -> (Self, Option<Limits>) {
        let mut feature = Self {
            tag: BASE,
            next: std::ptr::null_mut(),
            enabled: 0,
        };
        if !available {
            return (feature, None);
        }
        let mut limits = Properties {
            tag: BASE + 1,
            next: std::ptr::null_mut(),
            max_vertices: 0,
            max_triangles: 0,
            scratch: 0,
            cluster: 0,
            template: 0,
            bottom: 0,
            bounds: 0,
            max_geometry: 0,
        };
        let mut f = vk::PhysicalDeviceFeatures2 {
            p_next: (&raw mut feature).cast(),
            ..Default::default()
        };
        let mut p = vk::PhysicalDeviceProperties2 {
            p_next: (&raw mut limits).cast(),
            ..Default::default()
        };
        // SAFETY: Only queried after enumerating the extension on this GPU.
        unsafe {
            instance.get_physical_device_features2(gpu, &mut f);
            instance.get_physical_device_properties2(gpu, &mut p);
        }
        let ok = feature.enabled != 0
            && limits.max_vertices >= VERTICES
            && limits.max_triangles >= TRIANGLES
            && [
                limits.cluster,
                limits.template,
                limits.scratch,
                limits.bottom,
            ]
            .iter()
            .all(|a| a.is_power_of_two());
        (
            feature,
            ok.then_some(Limits {
                cluster_alignment: u64::from(limits.cluster),
                template_alignment: u64::from(limits.template),
                bottom_alignment: u64::from(limits.bottom),
                scratch_alignment: u64::from(limits.scratch),
                max_geometry: limits.max_geometry.saturating_sub(1),
                max_vertices: limits.max_vertices,
                max_triangles: limits.max_triangles,
            }),
        )
    }
}
#[repr(C)]
struct Detail {
    tag: i32,
    next: *const c_void,
    data: [u32; 8],
}
#[repr(C)]
struct Input {
    tag: i32,
    next: *const c_void,
    count: u32,
    flags: u32,
    kind: u32,
    mode: u32,
    detail: *const Detail,
}
#[repr(C)]
struct Commands {
    tag: i32,
    next: *const c_void,
    input: Input,
    implicit: u64,
    scratch: u64,
    destinations: [u64; 3],
    sizes: [u64; 3],
    args: [u64; 3],
    count: u64,
    resolution: u32,
}
type Sizes = unsafe extern "system" fn(
    vk::Device,
    *const Input,
    *mut vk::AccelerationStructureBuildSizesInfoKHR<'_>,
);
type Execute = unsafe extern "system" fn(vk::CommandBuffer, *const Commands);

impl Detail {
    const fn new(op: Operation) -> Self {
        // The BLAS variant consumes only the first two words of the data.
        Self {
            // Template build and instantiation both take the triangle input.
            tag: BASE + 1 + (if op.kind > BUILD { BUILD } else { op.kind }) as i32,
            next: std::ptr::null(),
            data: op.data,
        }
    }
    const fn input(&self, op: Operation) -> Input {
        let flags = vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE.as_raw()
            | if op.omm { 0x1000 } else { 0 }; // ALLOW_CLUSTER_OPACITY_MICROMAPS_BIT_NV
        Input {
            tag: BASE + 5,
            next: std::ptr::null(),
            count: op.count,
            flags,
            kind: op.kind,
            mode: 1,
            detail: self,
        }
    }
}
pub(super) fn plan(v: &Vulkan, data: &Build, prior: Option<&Storage>) -> Result<Option<Rc<Plan>>> {
    if !data.meshes.iter().any(|m| m.clustered) {
        return Ok(None);
    }
    if let Some(old) = prior
        .and_then(|s| s.clusters.as_ref())
        .filter(|o| o.plan.reusable(data))
    {
        return Ok(Some(Rc::clone(&old.plan)));
    }
    let limits = v
        .enabled
        .clusters
        .ok_or("Vulkan RTX Mega Geometry unavailable")?;
    // SAFETY: This device negotiated the extension. Signature from vk.xml.
    let size = unsafe {
        std::mem::transmute::<unsafe extern "system" fn(), Sizes>(
            v.instance
                .get_device_proc_addr(
                    v.device.handle(),
                    c"vkGetClusterAccelerationStructureBuildSizesNV".as_ptr(),
                )
                .ok_or("missing Vulkan cluster prebuild function")?,
        )
    };
    Plan::new(
        data,
        limits,
        vk::Format::R32G32B32_SFLOAT.as_raw() as u32,
        v.enabled.opacity_micromaps,
        |op| {
            let detail = Detail::new(op);
            let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
            // SAFETY: The tagged input and output outlive this synchronous call.
            unsafe { size(v.device.handle(), &detail.input(op), &raw mut sizes) };
            Ok([sizes.acceleration_structure_size, sizes.build_scratch_size])
        },
    )
}
pub(super) struct Ops {
    plan: Rc<Plan>,
    packet: Arena,
    base: u64,
    vertices: std::cell::RefCell<Option<Rc<Arena>>>,
    run: Execute,
}
impl Ops {
    pub(super) fn new(
        v: &Vulkan,
        data: &Build,
        plan: Rc<Plan>,
        prior: Option<&Storage>,
        bottom: &[Rc<Bottom>],
        poses: &[Option<Pose>],
        address: impl Fn(&Arena) -> u64,
    ) -> Result<Rc<Self>> {
        if let Some(old) = prior
            .and_then(|s| s.clusters.as_ref())
            .filter(|o| Rc::ptr_eq(&o.plan, &plan))
        {
            return Ok(Rc::clone(old));
        }
        let limits = v.enabled.clusters.ok_or("Vulkan clusters unavailable")?;
        // SAFETY: This function belongs to the same device as all buffers.
        let run = unsafe {
            std::mem::transmute::<unsafe extern "system" fn(), Execute>(
                v.instance
                    .get_device_proc_addr(
                        v.device.handle(),
                        c"vkCmdBuildClusterAccelerationStructureIndirectNV".as_ptr(),
                    )
                    .ok_or("missing Vulkan cluster build command")?,
            )
        };
        let usage = U::STORAGE_BUFFER
            | U::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR
            | U::SHADER_DEVICE_ADDRESS;
        if plan.vertex_bytes > v.properties.limits.max_storage_buffer_range {
            return Err("RTX Mega Geometry positions exceed maxStorageBufferRange".into());
        }
        let vertices = (plan.vertex_bytes > 0)
            .then(|| {
                Arena::new(
                    &v.device,
                    &v.memory,
                    &[u64::from(plan.vertex_bytes)],
                    usage,
                    M::DEVICE_LOCAL,
                )
                .map(Rc::new)
            })
            .transpose()?;
        let packet = Arena::new(
            &v.device,
            &v.memory,
            &[plan.input_bytes],
            usage | U::INDIRECT_BUFFER,
            M::HOST_VISIBLE | M::HOST_COHERENT,
        )?;
        let base = address(&packet);
        let bytes = plan.encode(
            base,
            vertices.as_deref().map_or(0, &address),
            limits,
            data,
            |i| {
                let m = &data.meshes[i];
                let (base, indices) = m
                    .geometry
                    .addresses(poses[i].as_ref().map(Pose::buffer), &address);
                let l = &bottom[i].handle;
                Source {
                    output: address(&l.arena),
                    vertices: bottom[i].animation.as_ref().map_or(base, |a| a.address),
                    indices,
                    stride: m.vertex_stride(),
                    opacity: l.micromap.as_ref().map(|map| map.addresses()),
                }
            },
        )?;
        let mut upload = Upload::new();
        upload.push(&bytes, 1)?;
        packet.write(&upload)?;
        Ok(Rc::new(Self {
            plan,
            packet,
            base,
            vertices: std::cell::RefCell::new(vertices),
            run,
        }))
    }

    pub(super) fn record(&self, device: &ash::Device, cmd: vk::CommandBuffer, storage: &Storage) {
        let build = vk::PipelineStageFlags::ACCELERATION_STRUCTURE_BUILD_KHR;
        let barrier = vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
            .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE);
        for slot in &self.plan.slots {
            let i = slot.index;
            if let Some(map) = &storage.bottom[i].handle.micromap
                && storage.poses[i].as_ref().is_some_and(|p| !p.previous)
            {
                map.record(device, cmd);
            }
            for op in slot.operations() {
                let [dest, args, count] =
                    slot.command(self.base, op, storage.bottom[i].animation.as_deref());
                let detail = Detail::new(op);
                let n = u64::from(op.count);
                let command = Commands {
                    tag: BASE + 6,
                    next: std::ptr::null(),
                    input: detail.input(op),
                    implicit: 0,
                    scratch: storage.work.scratch,
                    destinations: [dest, 8, n * 8],
                    sizes: [0, 4, 0],
                    args: [args, op.stride, n * op.stride],
                    count,
                    resolution: 0,
                };
                // SAFETY: Storage retains all device memory through retirement.
                // Serialize CLAS reads, BLAS reads by TLAS and scratch reuse.
                unsafe {
                    (self.run)(cmd, &raw const command);
                    device.cmd_pipeline_barrier(
                        cmd,
                        build,
                        build,
                        vk::DependencyFlags::empty(),
                        &[barrier],
                        &[],
                        &[],
                    );
                }
            }
        }
    }
}
impl Storage {
    pub(in crate::native) fn cluster_positions(&self) -> Option<(&Plan, Option<Allocation>)> {
        let ops = self.clusters.as_ref()?;
        Some((
            &ops.plan,
            ops.vertices.borrow().clone().map(Allocation::Vulkan),
        ))
    }
    pub(super) fn release_cluster_positions(&self) {
        // Only immutable indexed builds use this temporary gather. Pose
        // history and the direct-build descriptors live on the bottom
        // structure. The calling submission's fence has retired.
        if let Some(ops) = &self.clusters {
            ops.vertices.borrow_mut().take();
        }
    }
    pub(super) fn cluster_work(&self) -> u64 {
        self.clusters.as_ref().map_or(0, |o| {
            o.packet.capacities[0]
                + if o.vertices.borrow().is_some() {
                    u64::from(o.plan.vertex_bytes)
                } else {
                    0
                }
        }) + self
            .bottom
            .iter()
            .filter_map(|b| b.animation.as_ref())
            .map(|a| u64::from(a.state.size))
            .sum::<u64>()
    }
}
