//! `VK_NV_partitioned_acceleration_structure` revision 1. ash 0.38 predates
//! these structures, so keep the exact Vulkan ABI and command loading here.
use super::*;
use crate::native::runtime::ray::partition::Groups;
use std::ffi::c_void;
pub(in crate::native::runtime::vulkan) const NAME: &CStr =
    c"VK_NV_partitioned_acceleration_structure";
const BASE: i32 = 1_000_570_000;
pub(in crate::native::runtime::vulkan) const TYPE: vk::DescriptorType =
    vk::DescriptorType::from_raw(BASE);
#[repr(C)]
pub(in crate::native::runtime::vulkan) struct Capability {
    tag: i32,
    pub(in crate::native::runtime::vulkan) next: *mut c_void,
    value: u32,
}
impl Capability {
    pub(in crate::native::runtime::vulkan) fn negotiate(
        instance: &ash::Instance,
        gpu: vk::PhysicalDevice,
        enabled: bool,
    ) -> (Self, u32) {
        let mut feature = Self {
            tag: BASE,
            next: std::ptr::null_mut(),
            value: 0,
        };
        if !enabled {
            return (feature, 0);
        }
        let mut limit = Self {
            tag: BASE + 1,
            ..feature
        };
        let mut f = vk::PhysicalDeviceFeatures2 {
            p_next: (&raw mut feature).cast(),
            ..Default::default()
        };
        let mut p = vk::PhysicalDeviceProperties2 {
            p_next: (&raw mut limit).cast(),
            ..Default::default()
        };
        // SAFETY: the caller verified the extension. Both pNext chains are
        // disjoint, correctly tagged and live for the synchronous queries.
        unsafe {
            instance.get_physical_device_features2(gpu, &mut f);
            instance.get_physical_device_properties2(gpu, &mut p);
        }
        let n = if feature.value != 0 { limit.value } else { 0 };
        (feature, n)
    }
}
#[repr(C)]
struct Input {
    tag: i32,
    next: *const c_void,
    fields: [u32; 5],
}
#[repr(C)]
struct Job {
    tag: i32,
    next: *const c_void,
    input: Input,
    src: u64,
    dst: u64,
    scratch: u64,
    ops: u64,
    count: u64,
}
#[repr(C)]
struct Descriptor {
    tag: i32,
    next: *const c_void,
    len: u32,
    address: *const u64,
}
type Sizes = unsafe extern "system" fn(
    vk::Device,
    *const Input,
    *mut vk::AccelerationStructureBuildSizesInfoKHR<'_>,
);
type BuildFn = unsafe extern "system" fn(vk::CommandBuffer, *const Job);
pub(in crate::native::runtime::vulkan) struct Ops {
    pub(super) top: Rc<Arena>,
    plan: Plan,
    pub(super) count: u64,
    dst: u64,
    update: bool,
    pub(in crate::native::runtime::vulkan) switchable: bool,
}
const fn input(fields: [u32; 5]) -> Input {
    Input {
        tag: BASE + 3,
        next: std::ptr::null(),
        fields,
    }
}
#[derive(Clone, Copy)]
pub(super) struct Plan {
    pub(super) bytes: u64,
    pub(super) scratch: u64,
    fields: [u32; 5],
    run: BuildFn,
}
impl Plan {
    pub(super) fn new(v: &Vulkan, g: &Groups, old: Option<&Ops>) -> Result<Self> {
        let dev = &v.device;
        let fields = g.inputs(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_BUILD.as_raw());
        if let Some(previous) = old.filter(|o| o.plan.fields == fields) {
            return Ok(previous.plan);
        }
        let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
        // SAFETY: pointers come from the device with this extension enabled.
        // Signatures and structure layout match the NV revision 1 entry points.
        let run = unsafe {
            let load = |name: &CStr| {
                v.instance
                    .get_device_proc_addr(dev.handle(), name.as_ptr())
                    .ok_or("missing Vulkan PTLAS command")
            };
            let get: Sizes =
                std::mem::transmute(load(c"vkGetPartitionedAccelerationStructuresBuildSizesNV")?);
            get(dev.handle(), &input(fields), &raw mut sizes);
            std::mem::transmute::<unsafe extern "system" fn(), BuildFn>(load(
                c"vkCmdBuildPartitionedAccelerationStructuresNV",
            )?)
        };
        if sizes.acceleration_structure_size == 0 {
            return Err("empty Vulkan PTLAS".into());
        }
        Ok(Self {
            bytes: sizes.acceleration_structure_size,
            scratch: sizes.build_scratch_size.max(sizes.update_scratch_size),
            fields,
            run,
        })
    }
    pub(super) fn bind_buffers(
        self,
        b: &Build,
        top: Rc<Arena>,
        count: u64,
        addr: impl Fn(&Arena) -> u64,
    ) -> Ops {
        Ops {
            dst: addr(&top),
            top,
            count,
            plan: self,
            switchable: b.switchable,
            update: b.partition.as_ref().is_some_and(|g| g.updating(b)),
        }
    }
}
impl Ops {
    pub(super) fn record(&self, device: &ash::Device, cmd: vk::CommandBuffer, scratch: u64) {
        use vk::{AccessFlags as A, PipelineStageFlags as S};
        let job = Job {
            tag: BASE + 4,
            next: std::ptr::null(),
            input: input(self.plan.fields),
            src: if self.update { self.dst } else { 0 },
            dst: self.dst,
            scratch,
            ops: self.count + 8,
            count: self.count,
        };
        let barrier = vk::MemoryBarrier::default()
            .src_access_mask(A::ACCELERATION_STRUCTURE_WRITE_KHR)
            .dst_access_mask(
                A::ACCELERATION_STRUCTURE_READ_KHR | A::ACCELERATION_STRUCTURE_WRITE_KHR,
            );
        // SAFETY: the frame retains all referenced buffers. BLAS builds and
        // previous readers have been ordered before this in-place update.
        unsafe {
            (self.plan.run)(cmd, &raw const job);
            device.cmd_pipeline_barrier(
                cmd,
                S::ACCELERATION_STRUCTURE_BUILD_KHR,
                S::COMPUTE_SHADER | S::ACCELERATION_STRUCTURE_BUILD_KHR,
                vk::DependencyFlags::empty(),
                &[barrier],
                &[],
                &[],
            );
        }
    }
    pub(in crate::native::runtime::vulkan) fn bind(
        &self,
        dev: &ash::Device,
        set: vk::DescriptorSet,
        slot: u32,
    ) {
        let info = Descriptor {
            tag: BASE + 2,
            next: std::ptr::null(),
            len: 1,
            address: &raw const self.dst,
        };
        let mut write = vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(slot)
            .descriptor_count(1)
            .descriptor_type(TYPE);
        write.p_next = (&raw const info).cast();
        // SAFETY: descriptor type and layout agree, and the frame retains the PTLAS.
        unsafe {
            dev.update_descriptor_sets(&[write], &[]);
        }
    }
}
