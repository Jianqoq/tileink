//! Inline traversal with an optional closest-hit record for committed hits.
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
    surface: vk::StridedDeviceAddressRegionKHR,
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

    #[expect(
        clippy::too_many_arguments,
        reason = "The hit group and partitioned layout are independent pipeline properties."
    )]
    pub(super) fn load(
        self: &Arc<Self>,
        device: &ash::Device,
        properties: &vk::PhysicalDeviceProperties,
        key: &str,
        partitioned: bool,
        layout: vk::PipelineLayout,
        stage: vk::PipelineShaderStageCreateInfo<'_>,
        hit: bool,
    ) -> Result<Box<Kernel>> {
        let group = vk::RayTracingShaderGroupCreateInfoKHR::default()
            .ty(vk::RayTracingShaderGroupTypeKHR::GENERAL)
            .general_shader(0)
            .closest_hit_shader(vk::SHADER_UNUSED_KHR)
            .any_hit_shader(vk::SHADER_UNUSED_KHR)
            .intersection_shader(vk::SHADER_UNUSED_KHR);
        let stages = [
            stage,
            stage
                .stage(vk::ShaderStageFlags::CLOSEST_HIT_KHR)
                .name(c"ti_closest_vertex"),
        ];
        let groups = [
            group,
            group
                .ty(vk::RayTracingShaderGroupTypeKHR::TRIANGLES_HIT_GROUP)
                .general_shader(vk::SHADER_UNUSED_KHR)
                .closest_hit_shader(1),
        ];
        let n = if hit { 2 } else { 1 };
        let desc = vk::RayTracingPipelineCreateInfoKHR::default()
            .flags(vk::PipelineCreateFlags::RAY_TRACING_OPACITY_MICROMAP_EXT)
            .stages(&stages[..n])
            .groups(&groups[..n])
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
        let (table, record) = match self.table(device, pipeline, hit) {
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
            surface: if hit {
                vk::StridedDeviceAddressRegionKHR {
                    device_address: record.device_address
                        + align(record.stride, u64::from(self.base_alignment))?,
                    ..record
                }
            } else {
                vk::StridedDeviceAddressRegionKHR::default()
            },
            record,
        }))
    }

    fn table(
        &self,
        device: &ash::Device,
        pipeline: vk::Pipeline,
        hit: bool,
    ) -> Result<(Arena, vk::StridedDeviceAddressRegionKHR)> {
        let stride = align(
            u64::from(self.handle_size),
            u64::from(self.handle_alignment),
        )?;
        let base = u64::from(self.base_alignment);
        if stride == 0 || stride > u64::from(self.max_stride) || base == 0 {
            return Err("invalid ray-generation record layout".into());
        }
        let pitch = if hit { align(stride, base)? } else { 0 };
        let count = 1 + u32::from(hit);
        let arena = Arena::new(
            device,
            &self.memory,
            &[stride + pitch + base - 1],
            vk::BufferUsageFlags::SHADER_BINDING_TABLE_KHR
                | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        )?;
        // SAFETY: The buffer was allocated with device-address support. The
        // general group is first, followed by the optional triangle group.
        let (address, handle) = unsafe {
            (
                device.get_buffer_device_address(
                    &vk::BufferDeviceAddressInfo::default().buffer(arena.buffers[0]),
                ),
                self.api.get_ray_tracing_shader_group_handles(
                    pipeline,
                    0,
                    count,
                    (count * self.handle_size) as usize,
                )?,
            )
        };
        if address == 0 {
            return Err("null ray-generation table address".into());
        }
        let start = align(address, base)?;
        let offset = usize::try_from(start - address)?;
        let mut bytes = vec![0u8; offset + usize::try_from(stride + pitch)?];
        for (i, record) in handle.chunks_exact(self.handle_size as usize).enumerate() {
            bytes[offset + i * pitch as usize..][..record.len()].copy_from_slice(record);
        }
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
        // Only the explicit hit dispatch can access the optional second record.
        unsafe {
            self.owner.api.cmd_trace_rays(
                command,
                &self.record,
                &empty,
                &self.surface,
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

const fn instruction(count: u32, opcode: u32) -> u32 {
    (count << 16) | opcode
}

// DXC 1.8 for SPIR-V has no HitObject::FromRayQuery intrinsic. The
// sampling_hit library marks the sole dispatch by passing the committed
// instance index as the mask. Require a direct SSA link to that query.
// Never launch a second ray or accept a general TraceRay operation.
pub(super) fn invoke_committed(input: &[u32]) -> Result<Vec<u32>> {
    let mut words = input.get(..5).ok_or("missing SPIR-V header")?.to_vec();
    let id = words[3];
    words[3] = id.checked_add(5).ok_or("SPIR-V id overflow")?;
    let mut queries = std::collections::HashMap::new();
    let mut at = 5;
    let mut ext = false;
    let mut attrs = 0;
    let mut calls = 0;
    let mut hit_entry = None;
    let mut raygen = false;
    let mut types = false;
    words.extend([0x20011, 5388]); // ShaderInvocationReorderEXT
    while at < input.len() {
        let ins = input[at];
        let n = (ins >> 16) as usize;
        if n == 0 || at + n > input.len() {
            return Err("invalid hit module".into());
        }
        let op = ins & 0xffff;
        let a = &input[at..at + n];
        at += n;
        if !ext && op != 17 {
            let name = b"SPV_EXT_shader_invocation_reorder\0\0\0";
            words.push(instruction(1 + name.len() as u32 / 4, 10));
            for &c in name.as_chunks::<4>().0 {
                words.push(u32::from_le_bytes(c));
            }
            ext = true;
        }
        if op == 54 && n == 5 {
            raygen = Some(a[2]) == hit_entry;
            queries.clear();
        }
        match op {
            15 if n >= 4 && a[1] == 5313 => {
                words.push(ins + (2 << 16));
                words.extend(&a[1..]);
                words.extend([id + 2, id + 4]);
                hit_entry = Some(a[2]);
                continue;
            }
            32 if n == 4 && a[2] == 5339 => attrs = a[3],
            54 if !types => {
                if attrs == 0 {
                    return Err("missing triangle attributes".into());
                }
                // The two variables are used only by the ray-generation entry.
                // See SPV_EXT_shader_invocation_reorder, OpHitObjectRecordFromQueryEXT.
                words.extend([instruction(2, 5313), id]); // OpTypeHitObjectEXT
                words.extend([instruction(4, 32), id + 1, 6, id]); // Private pointer
                words.extend([instruction(4, 59), id + 1, id + 2, 6]);
                words.extend([instruction(4, 32), id + 3, 5411, attrs]); // HitObjectAttributeEXT
                words.extend([instruction(4, 59), id + 3, id + 4, 5411]);
                types = true;
            }
            6020 if n == 5 => {
                queries.insert(a[2], a[3]);
            }
            4445 if raygen && n == 12 => {
                let q = *queries
                    .get(&a[3])
                    .ok_or("hit dispatch has no committed ray query")?;
                // Record from the committed query, reorder with the termination
                // bit, and invoke. No OpTraceRayKHR may remain in this module.
                words.extend([instruction(5, 5304), id + 2, q, a[4], id + 4]);
                words.extend([instruction(4, 5315), id + 2, a[5], a[6]]);
                words.extend([instruction(3, 5319), id + 2, a[11]]);
                calls += 1;
                continue;
            }
            4445 | 4446 => return Err("unexpected call in hit pipeline".into()),
            _ => {}
        }
        words.extend(a);
    }
    if hit_entry.is_none() || !types || calls != 1 {
        return Err("expected a single committed hit call".into());
    }
    Ok(words)
}

#[cfg(test)]
#[test]
fn hit_execution_reuses_query_and_rejects_unlinked_traces() {
    let mut words = vec![
        0x07230203,
        0x10500,
        0,
        32,
        0,
        0x20011,
        4472,
        0x4000f,
        5313,
        3,
        0,
        0x40020,
        4,
        5339,
        6,
        0x50036,
        1,
        3,
        0,
        2,
        instruction(5, 6020),
        2,
        12,
        10,
        8,
    ];
    // Marker operands include committed index, SBT record, terminal hint, bit count, payload.
    let call = [instruction(12, 4445), 5, 9, 12, 9, 14, 8, 7, 11, 9, 11, 13];
    assert!(invoke_committed(&words).is_err());
    words.extend(call);
    let lowered = invoke_committed(&words).unwrap();
    assert!(lowered.ends_with(&[
        instruction(5, 5304),
        34,
        10,
        9,
        36,
        instruction(4, 5315),
        34,
        14,
        8,
        instruction(3, 5319),
        34,
        13
    ]));
    assert!(!lowered.contains(&call[0]));
    let i = words.len() - call.len();
    words[i + 3] = 11;
    assert!(invoke_committed(&words).is_err());
    words[i + 3] = 12;
    words.extend(call);
    assert!(invoke_committed(&words).is_err());
    assert!(invoke_committed(&words[..i + 2]).is_err());
    assert!(invoke_committed(&[]).is_err());
}
