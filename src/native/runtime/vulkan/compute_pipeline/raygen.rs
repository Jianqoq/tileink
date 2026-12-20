//! One ray-generation record for the fused Local integrator. All traversal is
//! inline, so there are no hit, miss or callable shader records.
use super::super::{
    compute_memory::{Arena, align},
    upload::Upload,
};
use super::{Result, cache};
use ash::vk;
use std::sync::Arc;

pub(super) struct Support {
    api: ash::khr::ray_tracing_pipeline::Device,
    memory: vk::PhysicalDeviceMemoryProperties,
    handle_size: u32,
    handle_alignment: u32,
    base_alignment: u32,
    max_stride: u32,
    limits: Limits,
}

struct Limits {
    dimensions: [u64; 2],
    invocations: u32,
}
impl Limits {
    fn supports(&self, [w, h]: [u32; 2]) -> bool {
        w != 0
            && h != 0
            && u64::from(w) <= self.dimensions[0]
            && u64::from(h) <= self.dimensions[1]
            && u64::from(w) * u64::from(h) <= u64::from(self.invocations)
    }
    fn dimensions(&self, [x, y, z]: [u32; 3]) -> Option<[u32; 2]> {
        // The scheduler stores dispatch dimensions as counts of 8x8 tiles.
        let size = [x.checked_mul(8)?, y.checked_mul(8)?];
        (z == 1 && self.supports(size)).then_some(size)
    }
}

pub(in crate::native::runtime::vulkan) struct Kernel {
    owner: Arc<Support>,
    pub(super) pipeline: vk::Pipeline,
    _table: Arena,
    record: vk::StridedDeviceAddressRegionKHR,
}

impl Support {
    pub(super) fn new(
        instance: &ash::Instance,
        physical: vk::PhysicalDevice,
        device: &ash::Device,
    ) -> Self {
        let mut props = vk::PhysicalDeviceRayTracingPipelinePropertiesKHR::default();
        // SAFETY: Only queried for a physical device with the extension enabled.
        let (limits, memory) = unsafe {
            let mut info = vk::PhysicalDeviceProperties2::default().push_next(&mut props);
            instance.get_physical_device_properties2(physical, &mut info);
            (
                info.properties.limits,
                instance.get_physical_device_memory_properties(physical),
            )
        };
        Self {
            api: ash::khr::ray_tracing_pipeline::Device::new(instance, device),
            memory,
            handle_size: props.shader_group_handle_size,
            handle_alignment: props.shader_group_handle_alignment,
            base_alignment: props.shader_group_base_alignment,
            max_stride: props.max_shader_group_stride,
            limits: Limits {
                dimensions: std::array::from_fn(|i| {
                    u64::from(limits.max_compute_work_group_count[i])
                        * u64::from(limits.max_compute_work_group_size[i])
                }),
                invocations: props.max_ray_dispatch_invocation_count,
            },
        }
    }
    pub(super) fn supports(&self, dims: [u32; 2]) -> bool {
        self.limits.supports(dims)
    }

    pub(super) fn load(
        self: &Arc<Self>,
        device: &ash::Device,
        properties: &vk::PhysicalDeviceProperties,
        key: &str,
        partitioned: bool,
        layout: vk::PipelineLayout,
        stage: vk::PipelineShaderStageCreateInfo<'_>,
    ) -> Result<Box<Kernel>> {
        let group = vk::RayTracingShaderGroupCreateInfoKHR::default()
            .ty(vk::RayTracingShaderGroupTypeKHR::GENERAL)
            .general_shader(0)
            .closest_hit_shader(vk::SHADER_UNUSED_KHR)
            .any_hit_shader(vk::SHADER_UNUSED_KHR)
            .intersection_shader(vk::SHADER_UNUSED_KHR);
        let desc = vk::RayTracingPipelineCreateInfoKHR::default()
            .flags(vk::PipelineCreateFlags::RAY_TRACING_OPACITY_MICROMAP_EXT)
            .stages(std::slice::from_ref(&stage))
            .groups(std::slice::from_ref(&group))
            .max_pipeline_ray_recursion_depth(1)
            .layout(layout);
        // SAFETY: Stage and layout are validated, same-device handles.
        // The device has enabled both the RT pipeline and micromap features.
        let (pipeline, _) = cache::create(
            device,
            properties,
            key,
            if partitioned {
                b"native-local-raygen-ptlas-inline-v1"
            } else {
                b"native-local-raygen-inline-v1"
            },
            |cache| unsafe {
                self.api.create_ray_tracing_pipelines(
                    vk::DeferredOperationKHR::null(),
                    cache,
                    std::slice::from_ref(&desc),
                    None,
                )
            },
        )?;
        let (table, record) = match self.table(device, pipeline) {
            Ok(table) => table,
            Err(error) => {
                // SAFETY: This pipeline has not yet been published or recorded.
                unsafe {
                    device.destroy_pipeline(pipeline, None);
                }
                return Err(error);
            }
        };
        Ok(Box::new(Kernel {
            owner: Arc::clone(self),
            pipeline,
            _table: table,
            record,
        }))
    }

    fn table(
        &self,
        device: &ash::Device,
        pipeline: vk::Pipeline,
    ) -> Result<(Arena, vk::StridedDeviceAddressRegionKHR)> {
        let stride = align(
            u64::from(self.handle_size),
            u64::from(self.handle_alignment),
        )?;
        let base = u64::from(self.base_alignment);
        if stride == 0 || stride > u64::from(self.max_stride) || base == 0 {
            return Err("invalid ray-generation record layout".into());
        }
        let arena = Arena::new(
            device,
            &self.memory,
            &[stride + base - 1],
            vk::BufferUsageFlags::SHADER_BINDING_TABLE_KHR
                | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        )?;
        // SAFETY: The buffer was allocated with device-address support. The
        // sole general group is at index 0, and has the reported handle size.
        let (address, handle) = unsafe {
            (
                device.get_buffer_device_address(
                    &vk::BufferDeviceAddressInfo::default().buffer(arena.buffers[0]),
                ),
                self.api.get_ray_tracing_shader_group_handles(
                    pipeline,
                    0,
                    1,
                    self.handle_size as usize,
                )?,
            )
        };
        if address == 0 {
            return Err("null ray-generation table address".into());
        }
        let start = align(address, base)?;
        let offset = usize::try_from(start - address)?;
        let mut bytes = vec![0u8; offset + usize::try_from(stride)?];
        bytes[offset..][..handle.len()].copy_from_slice(&handle);
        let mut upload = Upload::new();
        upload.push(&bytes, 1)?;
        arena.write(&upload)?;
        Ok((
            arena,
            vk::StridedDeviceAddressRegionKHR {
                device_address: start,
                stride,
                size: stride,
            },
        ))
    }
}

impl Kernel {
    pub(in crate::native::runtime::vulkan) fn dispatch(
        &self,
        command: vk::CommandBuffer,
        groups: [u32; 3],
    ) -> Result<()> {
        let [width, height] = self
            .owner
            .limits
            .dimensions(groups)
            .ok_or("invalid Local ray-generation grid")?;
        let empty = vk::StridedDeviceAddressRegionKHR::default();
        // SAFETY: The frame retains the pipeline and its immutable table.
        // No TraceRay or ExecuteCallable instruction can access other tables.
        unsafe {
            self.owner.api.cmd_trace_rays(
                command,
                &self.record,
                &empty,
                &empty,
                &empty,
                width,
                height,
                1,
            );
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn local_ray_generation_checks_padded_dispatch_limits() {
    let limits = Limits {
        dimensions: [1920, 1080],
        invocations: 1920 * 720,
    };
    assert_eq!(limits.dimensions([240, 90, 1]), Some([1920, 720]));
    for invalid in [
        [240, 91, 1],
        [241, 1, 1],
        [1, 136, 1],
        [1, 1, 2],
        [0, 1, 1],
        [u32::MAX, 1, 1],
    ] {
        assert_eq!(limits.dimensions(invalid), None);
    }
}
