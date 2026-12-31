//! Enable the same optional features on compute and presentation devices.
//! Physical support alone never proves a host enabled an extension.
use super::{Result, vk};
use crate::native_interop::vulkan::{
    ContextDescriptor, HostGraphicsFeatures, HostNrcFeatures, HostRayFeatures, PresentationOptions,
};

#[test]
fn window_queue_request_preserves_distinct_queues_and_never_exceeds_the_family() {
    use crate::native_interop::vulkan::PresentationOptions;
    let mut request = PresentationOptions::default();
    assert_eq!(request.priorities(1), Some(&[1.0][..]));
    request.queue_count = 2;
    assert_eq!(request.priorities(1), None);
    assert_eq!(request.priorities(2), Some(&[1.0, 1.0][..]));
    request.queue_count = 0;
    assert_eq!(request.priorities(2), None);
}

// Each hit dispatch uses one set and one TLAS. Bound the entire set by
// the smallest per-type limit so a stricter device can still record inline.
fn replay_limit(t: &vk::PhysicalDeviceDescriptorIndexingProperties<'_>) -> u32 {
    [
        t.max_update_after_bind_descriptors_in_all_pools,
        t.max_per_stage_update_after_bind_resources,
        t.max_per_stage_descriptor_update_after_bind_uniform_buffers,
        t.max_per_stage_descriptor_update_after_bind_storage_buffers,
        t.max_per_stage_descriptor_update_after_bind_sampled_images,
        t.max_per_stage_descriptor_update_after_bind_storage_images,
        t.max_per_stage_descriptor_update_after_bind_samplers,
        t.max_descriptor_set_update_after_bind_uniform_buffers,
        t.max_descriptor_set_update_after_bind_storage_buffers,
        t.max_descriptor_set_update_after_bind_sampled_images,
        t.max_descriptor_set_update_after_bind_storage_images,
        t.max_descriptor_set_update_after_bind_samplers,
    ]
    .into_iter()
    .min()
    .unwrap_or_default()
}

/// Only capabilities actually enabled on the logical device may be used.
/// A raw import has no proof of support for multiDrawIndirect.
#[derive(Clone, Copy, Debug, Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent logical device capabilities"
)]
pub(in crate::native) struct Enabled {
    pub low_latency: bool,
    pub executable_stats: bool,
    pub shader_objects: bool,
    pub ray_generation: bool,
    pub hit_execution: bool,
    pub replay_descriptors: u32,
    pub partial_tables: bool,
    pub statistics: bool,
    pub ray_queries: bool,
    pub opacity_micromaps: bool,
    pub partition_limit: u32,
    pub clusters: Option<crate::native::runtime::ray::cluster::Limits>,
    pub ngx: bool,
    pub nrc: bool,
    pub multi_draw: bool,
    /// SPIR-V fragment `PrimitiveId` needs Geometry capability on this logical device.
    pub primitive_id: bool,
    pub fsr: bool,
    pub denoiser_io: bool,
}

fn host_graphics_contract(
    features: HostGraphicsFeatures<'_>,
    api: u32,
    graphics_queue: bool,
    memory_query: bool,
    enabled: &mut Enabled,
) {
    enabled.primitive_id = graphics_queue && features.geometry_shader;
    enabled.denoiser_io = api.min(features.instance_api_version) >= vk::API_VERSION_1_2
        && features.shader_storage_image_extended_formats
        && features.shader_storage_image_write_without_format;
    enabled.fsr = cfg!(windows)
        && enabled.denoiser_io
        && memory_query
        && features.shader_int16
        && features.shader_float16
        && [
            ash::khr::get_memory_requirements2::NAME,
            ash::khr::dedicated_allocation::NAME,
        ]
        .iter()
        .all(|name| features.extensions.contains(name));
}

pub(in crate::native) fn host_graphics(
    descriptor: &ContextDescriptor,
    mut features: HostGraphicsFeatures<'_>,
    enabled: &mut Enabled,
) {
    let gpu = descriptor.physical_device;
    let instance = &descriptor.instance;
    // SAFETY: the caller retains the exact parent instance and device.
    // Physical support can disqualify a declaration, never enable one.
    unsafe {
        let api = instance.get_physical_device_properties(gpu).api_version;
        let core = instance.get_physical_device_features(gpu);
        let graphics = instance
            .get_physical_device_queue_family_properties(gpu)
            .get(descriptor.queue_family as usize)
            .is_some_and(|q| q.queue_flags.contains(vk::QueueFlags::GRAPHICS));
        features.geometry_shader &= core.geometry_shader != 0;
        features.shader_int16 &= core.shader_int16 != 0;
        features.shader_storage_image_extended_formats &=
            core.shader_storage_image_extended_formats != 0;
        features.shader_storage_image_write_without_format &=
            core.shader_storage_image_write_without_format != 0;
        if features.shader_float16 && api.min(features.instance_api_version) >= vk::API_VERSION_1_2
        {
            let mut half = vk::PhysicalDeviceShaderFloat16Int8Features::default();
            instance.get_physical_device_features2(
                gpu,
                &mut vk::PhysicalDeviceFeatures2::default().push_next(&mut half),
            );
            features.shader_float16 = half.shader_float16 != 0;
        }
        let memory = [
            c"vkGetBufferMemoryRequirements2KHR",
            c"vkGetImageMemoryRequirements2KHR",
        ]
        .iter()
        .all(|name| {
            instance
                .get_device_proc_addr(descriptor.device.handle(), name.as_ptr())
                .is_some()
        });
        host_graphics_contract(features, api, graphics, memory, enabled);
    }
}

pub(in crate::native) fn host_nrc(
    descriptor: &ContextDescriptor,
    features: HostNrcFeatures<'_>,
    enabled: &mut Enabled,
) {
    if !host_nrc_contract(features, enabled) {
        return;
    }
    // SAFETY: import requires these exact handles to stay live. A physical
    // property can reject the host's declaration but never enable a feature.
    let properties = unsafe {
        descriptor
            .instance
            .get_physical_device_properties(descriptor.physical_device)
    };
    enabled.nrc = properties.vendor_id == 0x10de;
}

fn host_nrc_contract(features: HostNrcFeatures<'_>, enabled: &Enabled) -> bool {
    // RTXGI NRC 0.16 Vulkan integration contract (docs/native/nrc.md).
    // These lists describe logical device creation, not physical support.
    enabled.ngx
        && enabled.fsr
        && enabled.ray_queries
        && features.shader_int64
        && features.scalar_block_layout
        && features.uniform_buffer_standard_layout
        && features.storage_buffer16_bit_access
        && features
            .instance_extensions
            .contains(&ash::khr::get_physical_device_properties2::NAME)
        && [
            ash::ext::memory_budget::NAME,
            ash::khr::buffer_device_address::NAME,
        ]
        .iter()
        .all(|extension| features.device_extensions.contains(extension))
}

#[test]
fn host_nrc_requires_explicit_instance_and_device_capabilities() {
    let enabled = Enabled {
        ngx: true,
        fsr: true,
        ray_queries: true,
        ..Enabled::default()
    };
    let mut features = HostNrcFeatures {
        device_extensions: &[
            ash::ext::memory_budget::NAME,
            ash::khr::buffer_device_address::NAME,
        ],
        instance_extensions: &[ash::khr::get_physical_device_properties2::NAME],
        shader_int64: true,
        scalar_block_layout: true,
        uniform_buffer_standard_layout: true,
        storage_buffer16_bit_access: true,
    };
    assert!(!host_nrc_contract(HostNrcFeatures::default(), &enabled));
    assert!(!host_nrc_contract(features, &Enabled::default()));
    assert!(host_nrc_contract(features, &enabled));
    assert!(!host_nrc_contract(
        HostNrcFeatures {
            instance_extensions: &[],
            ..features
        },
        &enabled
    ));
    assert!(!host_nrc_contract(
        HostNrcFeatures {
            device_extensions: &[ash::ext::memory_budget::NAME],
            ..features
        },
        &enabled
    ));
    features.storage_buffer16_bit_access = false;
    assert!(!host_nrc_contract(features, &enabled));
}

#[test]
fn host_graphics_features_are_independent_and_require_logical_device_proof() {
    let mut out = Enabled::default();
    let api = vk::API_VERSION_1_2;
    let full = HostGraphicsFeatures {
        instance_api_version: api,
        extensions: &[
            ash::khr::get_memory_requirements2::NAME,
            ash::khr::dedicated_allocation::NAME,
        ],
        geometry_shader: true,
        shader_int16: true,
        shader_float16: true,
        shader_storage_image_extended_formats: true,
        shader_storage_image_write_without_format: true,
    };
    host_graphics_contract(full, api, true, true, &mut out);
    assert!(out.primitive_id && out.denoiser_io && !out.ray_queries);
    assert_eq!(out.fsr, cfg!(windows));
    for f in [
        HostGraphicsFeatures {
            extensions: &[],
            ..full
        },
        HostGraphicsFeatures {
            shader_float16: false,
            ..full
        },
        HostGraphicsFeatures {
            shader_int16: false,
            ..full
        },
    ] {
        host_graphics_contract(f, api, false, true, &mut out);
        assert!(out.denoiser_io && !out.primitive_id && !out.fsr);
    }
    host_graphics_contract(full, api, true, false, &mut out);
    assert!(!out.fsr && out.primitive_id);
    host_graphics_contract(full, vk::API_VERSION_1_1, true, true, &mut out);
    assert!(!out.fsr && !out.denoiser_io);
    host_graphics_contract(HostGraphicsFeatures::default(), api, true, true, &mut out);
    assert!(!out.fsr && !out.denoiser_io && !out.primitive_id);
}

fn host_ray_contract(
    features: HostRayFeatures<'_>,
    device_api: u32,
    tables: bool,
) -> Result<Enabled> {
    let api = device_api.min(features.instance_api_version);
    if api < vk::API_VERSION_1_2
        || !tables
        || !features.shader_storage_buffer_array_non_uniform_indexing
        || !features.buffer_device_address
        || !features.acceleration_structure
        || !features.ray_query
    {
        return Err("host did not enable the Vulkan 1.2 ray query feature set".into());
    }
    for name in super::ray::EXTENSIONS {
        if !features.extensions.contains(&name) {
            return Err(format!("missing host ray extension {name:?}").into());
        }
    }
    let ngx = cfg!(windows)
        && api >= vk::API_VERSION_1_3
        && features.synchronization2
        && features.descriptor_binding_partially_bound
        && [
            c"VK_NVX_binary_import",
            c"VK_NVX_image_view_handle",
            ash::khr::push_descriptor::NAME,
        ]
        .iter()
        .all(|name| features.extensions.contains(name));
    let has = |name| features.extensions.contains(&name);
    let ray_generation = features.ray_tracing_pipeline && has(ash::khr::ray_tracing_pipeline::NAME);
    let hit_execution = ray_generation
        && features.ray_tracing_invocation_reorder
        && has(c"VK_EXT_ray_tracing_invocation_reorder");
    let opacity_micromaps = features.opacity_micromap
        && features.synchronization2
        && has(ash::ext::opacity_micromap::NAME)
        && (api >= vk::API_VERSION_1_3 || has(ash::khr::synchronization2::NAME));
    let shader_objects = cfg!(windows)
        && api >= vk::API_VERSION_1_3
        && features.dynamic_rendering
        && features.shader_object
        && has(ash::ext::shader_object::NAME);
    Ok(Enabled {
        partial_tables: features.descriptor_binding_partially_bound,
        ray_queries: true,
        ray_generation,
        hit_execution,
        opacity_micromaps,
        shader_objects,
        ngx,
        ..Enabled::default()
    })
}

pub(in crate::native) fn host_rays(
    descriptor: &ContextDescriptor,
    features: HostRayFeatures<'_>,
) -> Result<Enabled> {
    let gpu = descriptor.physical_device;
    let instance = &descriptor.instance;
    // SAFETY: The import contract retains the matching instance, GPU and device.
    unsafe {
        let properties = instance.get_physical_device_properties(gpu);
        let mut enabled =
            host_ray_contract(features, properties.api_version, descriptor.texture_tables)?;
        let extensions = instance.enumerate_device_extension_properties(gpu)?;
        if !super::ray::supported(instance, gpu, &extensions) {
            return Err("physical device does not support host ray queries".into());
        }
        for name in [
            c"vkGetBufferDeviceAddressKHR",
            c"vkCreateAccelerationStructureKHR",
            c"vkGetAccelerationStructureBuildSizesKHR",
            c"vkCmdBuildAccelerationStructuresKHR",
            c"vkGetAccelerationStructureDeviceAddressKHR",
            c"vkDestroyAccelerationStructureKHR",
        ] {
            if instance
                .get_device_proc_addr(descriptor.device.handle(), name.as_ptr())
                .is_none()
            {
                return Err(format!("host device does not expose {name:?}").into());
            }
        }
        // A declaration is necessary but cannot replace the physical limits
        // and function checks. Never issue an unsupported optional command.
        let available = |names: &[&std::ffi::CStr]| {
            names.iter().all(|name| {
                instance
                    .get_device_proc_addr(descriptor.device.handle(), name.as_ptr())
                    .is_some()
            })
        };
        enabled.ray_generation &= available(&[
            c"vkCreateRayTracingPipelinesKHR",
            c"vkGetRayTracingShaderGroupHandlesKHR",
            c"vkCmdTraceRaysKHR",
        ]);
        enabled.hit_execution &= enabled.ray_generation;
        enabled.shader_objects &= properties.vendor_id == 0x10de
            && available(&[
                c"vkCreateShadersEXT",
                c"vkDestroyShaderEXT",
                c"vkGetShaderBinaryDataEXT",
                c"vkCmdBindShadersEXT",
            ]);
        if enabled.opacity_micromaps {
            let mut limits = vk::PhysicalDeviceOpacityMicromapPropertiesEXT::default();
            instance.get_physical_device_properties2(
                gpu,
                &mut vk::PhysicalDeviceProperties2::default().push_next(&mut limits),
            );
            enabled.opacity_micromaps = limits.max_opacity4_state_subdivision_level
                >= crate::native::runtime::ray::opacity::LEVEL
                && available(&[
                    c"vkGetMicromapBuildSizesEXT",
                    c"vkCreateMicromapEXT",
                    c"vkCmdBuildMicromapsEXT",
                    c"vkDestroyMicromapEXT",
                ]);
        }
        Ok(enabled)
    }
}

#[test]
fn host_ray_import_does_not_promote_optional_features_from_names() {
    let mut names = super::ray::EXTENSIONS.to_vec();
    names.extend([
        ash::khr::ray_tracing_pipeline::NAME,
        c"VK_EXT_ray_tracing_invocation_reorder",
        ash::ext::shader_object::NAME,
        ash::ext::opacity_micromap::NAME,
    ]);
    let req = HostRayFeatures {
        instance_api_version: vk::API_VERSION_1_3,
        extensions: &names,
        buffer_device_address: true,
        acceleration_structure: true,
        ray_query: true,
        shader_storage_buffer_array_non_uniform_indexing: true,
        ..HostRayFeatures::default()
    };
    let contract = |features| host_ray_contract(features, vk::API_VERSION_1_3, true).unwrap();
    let e = contract(req);
    assert!(!e.ray_generation && !e.hit_execution && !e.opacity_micromaps && !e.shader_objects);
    let advanced = HostRayFeatures {
        ray_tracing_pipeline: true,
        ray_tracing_invocation_reorder: true,
        shader_object: true,
        dynamic_rendering: true,
        synchronization2: true,
        opacity_micromap: true,
        ..req
    };
    let e = contract(advanced);
    assert!(e.ray_generation && e.hit_execution && e.opacity_micromaps);
    assert_eq!(e.shader_objects, cfg!(windows));
    let e = contract(HostRayFeatures {
        ray_tracing_pipeline: false,
        synchronization2: false,
        dynamic_rendering: false,
        ..advanced
    });
    assert!(!e.ray_generation && !e.hit_execution && !e.opacity_micromaps && !e.shader_objects);
    let e = contract(HostRayFeatures {
        extensions: &super::ray::EXTENSIONS,
        ..advanced
    });
    assert!(!e.ray_generation && !e.hit_execution && !e.opacity_micromaps && !e.shader_objects);
}

#[test]
fn host_ray_import_requires_enabled_bits_and_independent_reconstruction() {
    let mut names = super::ray::EXTENSIONS.to_vec();
    names.extend([
        c"VK_NVX_binary_import",
        c"VK_NVX_image_view_handle",
        ash::khr::push_descriptor::NAME,
    ]);
    let request = HostRayFeatures {
        instance_api_version: vk::API_VERSION_1_3,
        extensions: &names,
        buffer_device_address: true,
        acceleration_structure: true,
        ray_query: true,
        shader_storage_buffer_array_non_uniform_indexing: true,
        descriptor_binding_partially_bound: true,
        synchronization2: true,
        ..HostRayFeatures::default()
    };
    let check = |features| host_ray_contract(features, vk::API_VERSION_1_3, true);
    let enabled = check(request).unwrap();
    assert!(enabled.ray_queries && !enabled.ray_generation && !enabled.hit_execution);
    assert_eq!(enabled.ngx, cfg!(windows));
    assert!(
        !check(HostRayFeatures {
            synchronization2: false,
            ..request
        })
        .unwrap()
        .ngx
    );
    assert!(
        !host_ray_contract(request, vk::API_VERSION_1_2, true)
            .unwrap()
            .ngx
    );
    assert!(host_ray_contract(request, vk::API_VERSION_1_1, true).is_err());
    assert!(host_ray_contract(request, vk::API_VERSION_1_3, false).is_err());
    assert!(
        check(HostRayFeatures {
            extensions: &names[1..],
            ..request
        })
        .is_err()
    );
    assert!(
        check(HostRayFeatures {
            ray_query: false,
            ..request
        })
        .is_err()
    );
    assert!(
        check(HostRayFeatures {
            acceleration_structure: false,
            ..request
        })
        .is_err()
    );
    assert!(
        check(HostRayFeatures {
            buffer_device_address: false,
            ..request
        })
        .is_err()
    );
    assert!(
        check(HostRayFeatures {
            shader_storage_buffer_array_non_uniform_indexing: false,
            ..request
        })
        .is_err()
    );
}

pub(in crate::native) unsafe fn create(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    family: u32,
    api: u32,
    present: Option<PresentationOptions>,
) -> Result<(ash::Device, bool, Enabled)> {
    // SAFETY: Callers retain the instance and its physical device. Feature
    // chains and queue priority arrays live until create_device returns.
    unsafe {
        let families = instance.get_physical_device_queue_family_properties(physical);
        let available = families
            .get(family as usize)
            .ok_or("invalid queue family")?
            .queue_count;
        let priorities = if let Some(options) = present {
            options
                .priorities(available)
                .ok_or("invalid presentation queue count")?
        } else if available >= 2 {
            // Same family, so private images need no queue-family transfer.
            &[1.0, 1.0][..]
        } else {
            &[1.0][..]
        };
        let queues = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(family)
            .queue_priorities(priorities)];
        let mut indexing = vk::PhysicalDeviceDescriptorIndexingFeatures::default();
        let mut features = vk::PhysicalDeviceFeatures2::default().push_next(&mut indexing);
        instance.get_physical_device_features2(physical, &mut features);
        let supported = features.features;
        let extensions = instance.enumerate_device_extension_properties(physical)?;
        let has = |name: &std::ffi::CStr| {
            extensions
                .iter()
                .any(|ext| std::ffi::CStr::from_ptr(ext.extension_name.as_ptr()) == name)
        };
        let tables_ext = has(ash::ext::descriptor_indexing::NAME);
        let texture_tables = indexing.shader_sampled_image_array_non_uniform_indexing != 0
            && (tables_ext
                || (api >= vk::API_VERSION_1_2
                    && instance
                        .get_physical_device_properties(physical)
                        .api_version
                        >= vk::API_VERSION_1_2));
        // FidelityFX SDK 1.1.4 resolves the KHR spelling even when
        // memory requirements 2 is core. Never call it on an imported
        // device without proof that the extension was enabled.
        let fsr = cfg!(windows)
            && api >= vk::API_VERSION_1_2
            && instance
                .get_physical_device_properties(physical)
                .api_version
                >= vk::API_VERSION_1_2
            && has(ash::khr::get_memory_requirements2::NAME)
            && has(ash::khr::dedicated_allocation::NAME)
            && supported.shader_int16 != 0
            && supported.shader_storage_image_extended_formats != 0
            && supported.shader_storage_image_write_without_format != 0;
        let mut float16 = vk::PhysicalDeviceShaderFloat16Int8Features::default();
        if fsr {
            instance.get_physical_device_features2(
                physical,
                &mut vk::PhysicalDeviceFeatures2::default().push_next(&mut float16),
            );
            float16.shader_int8 = 0;
        }
        let core = vk::PhysicalDeviceFeatures::default()
            .geometry_shader(supported.geometry_shader != 0)
            .pipeline_statistics_query(supported.pipeline_statistics_query != 0)
            .shader_int16(fsr)
            .shader_int64(supported.shader_int64 != 0)
            .multi_draw_indirect(supported.multi_draw_indirect != 0)
            .shader_storage_image_extended_formats(fsr)
            .shader_storage_image_write_without_format(fsr);
        let mut table_extensions = if texture_tables && tables_ext {
            vec![ash::ext::descriptor_indexing::NAME.as_ptr()]
        } else {
            Vec::new()
        };
        let mut capture = vk::PhysicalDevicePipelineExecutablePropertiesFeaturesKHR::default();
        let executable_stats = std::env::var_os("TILEINK_QUERY_EXECUTABLE_STATS").is_some()
            && has(ash::khr::pipeline_executable_properties::NAME)
            && {
                let mut f = vk::PhysicalDeviceFeatures2::default().push_next(&mut capture);
                instance.get_physical_device_features2(physical, &mut f);
                capture.pipeline_executable_info != 0
            };
        if executable_stats {
            table_extensions.push(ash::khr::pipeline_executable_properties::NAME.as_ptr());
        }
        // DLSS SR imports images, pushes descriptors and queries device addresses.
        // Negotiate those capabilities independently of rendering features.
        let import = [
            c"VK_NVX_binary_import",
            c"VK_NVX_image_view_handle",
            ash::khr::push_descriptor::NAME,
        ];
        let mut address = vk::PhysicalDeviceBufferDeviceAddressFeatures::default();
        let mut sync = vk::PhysicalDeviceSynchronization2Features::default();
        // NGX also transitions its own resources using synchronization2.
        let candidate = cfg!(windows)
            && api >= vk::API_VERSION_1_3
            && instance
                .get_physical_device_properties(physical)
                .api_version
                >= vk::API_VERSION_1_3
            && import.iter().all(|name| has(name));
        if candidate {
            instance.get_physical_device_features2(
                physical,
                &mut vk::PhysicalDeviceFeatures2::default()
                    .push_next(&mut address)
                    .push_next(&mut sync),
            );
        }
        let ngx = candidate
            && address.buffer_device_address != 0
            && sync.synchronization2 != 0
            && indexing.descriptor_binding_partially_bound != 0;
        let ray_queries = present.is_none_or(|options| options.ray_queries)
            && (tables_ext
                || (api >= vk::API_VERSION_1_2
                    && instance
                        .get_physical_device_properties(physical)
                        .api_version
                        >= vk::API_VERSION_1_2))
            && indexing.shader_storage_buffer_array_non_uniform_indexing != 0
            && super::ray::supported(instance, physical, &extensions);
        let mut structure = vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default()
            .acceleration_structure(true);
        let mut query = vk::PhysicalDeviceRayQueryFeaturesKHR::default().ray_query(true);
        if ray_queries {
            if tables_ext && !texture_tables {
                table_extensions.push(ash::ext::descriptor_indexing::NAME.as_ptr());
            }
            table_extensions.extend(super::ray::EXTENSIONS.iter().map(|e| e.as_ptr()));
        }
        let (mut cluster, clusters) = super::ray::cluster::Feature::negotiate(
            instance,
            physical,
            ray_queries
                && extensions.iter().any(|e| {
                    e.extension_name_as_c_str().ok() == Some(super::ray::cluster::NAME)
                        && e.spec_version >= 4
                }),
        );
        if clusters.is_some() {
            table_extensions.push(super::ray::cluster::NAME.as_ptr());
        }
        let (mut partition, partition_limit) = super::ray::partition::Capability::negotiate(
            instance,
            physical,
            ray_queries && has(super::ray::partition::NAME),
        );
        if partition_limit > 0 {
            table_extensions.push(super::ray::partition::NAME.as_ptr());
        }
        // EXT permits inline ray queries with the existing SPIR-V. Imported
        // devices retain their original feature set and use shader coverage.
        let mut micro = vk::PhysicalDeviceOpacityMicromapFeaturesEXT::default();
        let opacity_micromaps = if ray_queries
            && has(ash::ext::opacity_micromap::NAME)
            && has(ash::khr::synchronization2::NAME)
        {
            let mut sync = vk::PhysicalDeviceSynchronization2Features::default();
            let mut limits = vk::PhysicalDeviceOpacityMicromapPropertiesEXT::default();
            instance.get_physical_device_properties2(
                physical,
                &mut vk::PhysicalDeviceProperties2::default().push_next(&mut limits),
            );
            instance.get_physical_device_features2(
                physical,
                &mut vk::PhysicalDeviceFeatures2::default()
                    .push_next(&mut micro)
                    .push_next(&mut sync),
            );
            micro.micromap != 0
                && sync.synchronization2 != 0
                && limits.max_opacity4_state_subdivision_level
                    >= crate::native::runtime::ray::opacity::LEVEL
        } else {
            false
        };
        if opacity_micromaps {
            micro = vk::PhysicalDeviceOpacityMicromapFeaturesEXT::default().micromap(true);
            table_extensions.push(ash::ext::opacity_micromap::NAME.as_ptr());
            table_extensions.push(ash::khr::synchronization2::NAME.as_ptr());
        }
        let mut sync = vk::PhysicalDeviceSynchronization2Features::default()
            .synchronization2(ngx || opacity_micromaps);
        let mut address = vk::PhysicalDeviceBufferDeviceAddressFeatures::default()
            .buffer_device_address(ngx || ray_queries);
        if ngx {
            table_extensions.extend(import.map(std::ffi::CStr::as_ptr));
        }
        let partial_tables =
            ngx || (ray_queries && indexing.descriptor_binding_partially_bound != 0);
        let late_bindings = indexing.descriptor_binding_uniform_buffer_update_after_bind != 0
            && indexing.descriptor_binding_storage_buffer_update_after_bind != 0
            && indexing.descriptor_binding_sampled_image_update_after_bind != 0
            && indexing.descriptor_binding_storage_image_update_after_bind != 0;
        let mut indexing = vk::PhysicalDeviceDescriptorIndexingFeatures::default()
            .shader_sampled_image_array_non_uniform_indexing(texture_tables)
            .shader_storage_buffer_array_non_uniform_indexing(ray_queries)
            .descriptor_binding_partially_bound(partial_tables);
        if fsr {
            for extension in [
                ash::khr::get_memory_requirements2::NAME,
                ash::khr::dedicated_allocation::NAME,
            ] {
                table_extensions.push(extension.as_ptr());
            }
        }
        if present.is_some() {
            table_extensions.push(ash::khr::swapchain::NAME.as_ptr());
        }
        // Only a presenting host can use Reflex. Requesting the capability
        // does not turn on pacing or boost. Both stay opt-in per swapchain.
        let mut timeline = vk::PhysicalDeviceTimelineSemaphoreFeatures::default();
        let mut ids = vk::PhysicalDevicePresentIdFeaturesKHR::default();
        let low_latency = present.is_some()
            && api >= vk::API_VERSION_1_2
            && instance
                .get_physical_device_properties(physical)
                .api_version
                >= vk::API_VERSION_1_2
            && has(ash::nv::low_latency2::NAME)
            && has(ash::khr::present_id::NAME)
            && {
                instance.get_physical_device_features2(
                    physical,
                    &mut vk::PhysicalDeviceFeatures2::default()
                        .push_next(&mut timeline)
                        .push_next(&mut ids),
                );
                timeline.timeline_semaphore != 0 && ids.present_id != 0
            };
        if low_latency {
            table_extensions.extend([
                ash::khr::present_id::NAME.as_ptr(),
                ash::nv::low_latency2::NAME.as_ptr(),
            ]);
        }
        let maintenance_required = present.is_some_and(|p| p.swapchain_maintenance);
        let mut maintenance = vk::PhysicalDeviceSwapchainMaintenance1FeaturesEXT::default();
        if maintenance_required {
            let name = ash::ext::swapchain_maintenance1::NAME;
            if !has(name) {
                return Err(
                    "VK_EXT_swapchain_maintenance1 is required for presentation retirement".into(),
                );
            }
            instance.get_physical_device_features2(
                physical,
                &mut vk::PhysicalDeviceFeatures2::default().push_next(&mut maintenance),
            );
            if maintenance.swapchain_maintenance1 == 0 {
                return Err(
                    "swapchainMaintenance1 is unavailable for presentation retirement".into(),
                );
            }
            table_extensions.push(name.as_ptr());
        }
        // RTXGI also needs scalar and standard buffer layouts and 16-bit
        // storage. Imported devices make no promises about those features.
        let mut scalar = vk::PhysicalDeviceScalarBlockLayoutFeatures::default();
        let mut uniform = vk::PhysicalDeviceUniformBufferStandardLayoutFeatures::default();
        let mut storage = vk::PhysicalDevice16BitStorageFeatures::default();
        let nrc_names = [
            ash::ext::memory_budget::NAME,
            ash::khr::buffer_device_address::NAME,
        ];
        let nrc = ngx
            && fsr
            && ray_queries
            && float16.shader_float16 != 0
            && core.shader_int64 != 0
            && instance.get_physical_device_properties(physical).vendor_id == 0x10de
            && nrc_names.iter().all(|name| has(name))
            && {
                instance.get_physical_device_features2(
                    physical,
                    &mut vk::PhysicalDeviceFeatures2::default()
                        .push_next(&mut scalar)
                        .push_next(&mut uniform)
                        .push_next(&mut storage),
                );
                scalar.scalar_block_layout != 0
                    && uniform.uniform_buffer_standard_layout != 0
                    && storage.storage_buffer16_bit_access != 0
            };
        if nrc {
            table_extensions.extend(nrc_names.map(std::ffi::CStr::as_ptr));
        }
        // Some Windows NVIDIA compute pipelines change register allocations
        // mid-stream. Only opt in on owned, ray-capable devices. Imported
        // devices must never infer enabled extensions from physical support.
        let mut objects = vk::PhysicalDeviceShaderObjectFeaturesEXT::default();
        let mut rendering = vk::PhysicalDeviceDynamicRenderingFeatures::default();
        let shader_objects = cfg!(windows)
            && ray_queries
            && !executable_stats
            && api >= vk::API_VERSION_1_3
            && has(ash::ext::shader_object::NAME)
            && {
                let props = instance.get_physical_device_properties(physical);
                props.vendor_id == 0x10de && props.api_version >= vk::API_VERSION_1_3
            }
            && {
                let mut features = vk::PhysicalDeviceFeatures2::default()
                    .push_next(&mut rendering)
                    .push_next(&mut objects);
                instance.get_physical_device_features2(physical, &mut features);
                objects.shader_object != 0 && rendering.dynamic_rendering != 0
            };
        if shader_objects {
            table_extensions.push(ash::ext::shader_object::NAME.as_ptr());
        }
        // Ray generation is available separately from committed-hit dispatch.
        let mut rays = vk::PhysicalDeviceRayTracingPipelineFeaturesKHR::default();
        let ray_generation =
            shader_objects && opacity_micromaps && has(ash::khr::ray_tracing_pipeline::NAME) && {
                instance.get_physical_device_features2(
                    physical,
                    &mut vk::PhysicalDeviceFeatures2::default().push_next(&mut rays),
                );
                rays.ray_tracing_pipeline != 0
            };
        if ray_generation {
            table_extensions.push(ash::khr::ray_tracing_pipeline::NAME.as_ptr());
        }
        // ash 0.38 predates EXT. The EXT feature struct has the same
        // fields as the NV predecessor and its own structure type.
        let mut reorder = vk::PhysicalDeviceRayTracingInvocationReorderFeaturesNV {
            s_type: vk::StructureType::from_raw(1_000_581_000),
            ..Default::default()
        };
        let extension = c"VK_EXT_ray_tracing_invocation_reorder";
        if ray_generation && has(extension) {
            instance.get_physical_device_features2(
                physical,
                &mut vk::PhysicalDeviceFeatures2::default().push_next(&mut reorder),
            );
            if reorder.ray_tracing_invocation_reorder != 0 {
                table_extensions.push(extension.as_ptr());
            }
        }
        let hit_execution = reorder.ray_tracing_invocation_reorder != 0;
        // A recorded trace can survive descriptor rewrites only if *every*
        // descriptor kind in its set supports update-after-bind.
        let mut replay_descriptors = 0;
        if hit_execution && late_bindings {
            let mut acceleration = vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default();
            instance.get_physical_device_features2(
                physical,
                &mut vk::PhysicalDeviceFeatures2::default().push_next(&mut acceleration),
            );
            if acceleration.descriptor_binding_acceleration_structure_update_after_bind != 0 {
                let mut tables = vk::PhysicalDeviceDescriptorIndexingProperties::default();
                let mut top = vk::PhysicalDeviceAccelerationStructurePropertiesKHR::default();
                instance.get_physical_device_properties2(
                    physical,
                    &mut vk::PhysicalDeviceProperties2::default()
                        .push_next(&mut tables)
                        .push_next(&mut top),
                );
                if top.max_per_stage_descriptor_update_after_bind_acceleration_structures > 0
                    && top.max_descriptor_set_update_after_bind_acceleration_structures > 0
                {
                    replay_descriptors = replay_limit(&tables);
                    structure =
                        structure.descriptor_binding_acceleration_structure_update_after_bind(true);
                    indexing = indexing
                        .descriptor_binding_uniform_buffer_update_after_bind(true)
                        .descriptor_binding_storage_buffer_update_after_bind(true)
                        .descriptor_binding_sampled_image_update_after_bind(true)
                        .descriptor_binding_storage_image_update_after_bind(true);
                }
            }
        }
        let mut device_info = vk::DeviceCreateInfo::default()
            .enabled_features(&core)
            .queue_create_infos(&queues)
            .enabled_extension_names(&table_extensions);
        if low_latency {
            ids.p_next = std::ptr::null_mut();
            device_info = device_info.push_next(&mut timeline).push_next(&mut ids);
        }
        if ray_generation {
            rays = vk::PhysicalDeviceRayTracingPipelineFeaturesKHR::default()
                .ray_tracing_pipeline(true);
            device_info = device_info.push_next(&mut rays);
            if hit_execution {
                device_info = device_info.push_next(&mut reorder);
            }
        }
        if shader_objects {
            objects.p_next = std::ptr::null_mut();
            rendering.p_next = std::ptr::null_mut();
            device_info = device_info
                .push_next(&mut rendering)
                .push_next(&mut objects);
        }
        if nrc {
            storage =
                vk::PhysicalDevice16BitStorageFeatures::default().storage_buffer16_bit_access(true);
            scalar.p_next = std::ptr::null_mut();
            uniform.p_next = std::ptr::null_mut();
            device_info = device_info
                .push_next(&mut scalar)
                .push_next(&mut uniform)
                .push_next(&mut storage);
        }
        if fsr {
            device_info = device_info.push_next(&mut float16);
        }
        if executable_stats {
            device_info = device_info.push_next(&mut capture);
        }
        if maintenance_required {
            device_info = device_info.push_next(&mut maintenance);
        }
        if texture_tables || ngx || ray_queries {
            device_info = device_info.push_next(&mut indexing);
        }
        if opacity_micromaps {
            device_info = device_info.push_next(&mut micro);
        }
        if ngx || opacity_micromaps {
            device_info = device_info.push_next(&mut sync);
        }
        if ngx || ray_queries {
            device_info = device_info.push_next(&mut address);
        }
        if ray_queries {
            device_info = device_info.push_next(&mut structure).push_next(&mut query);
        }
        if clusters.is_some() {
            cluster.next = device_info.p_next.cast_mut();
            device_info.p_next = (&raw mut cluster).cast();
        }
        if partition_limit > 0 {
            partition.next = device_info.p_next.cast_mut();
            device_info.p_next = (&raw const partition).cast();
        }
        Ok((
            instance.create_device(physical, &device_info, None)?,
            texture_tables,
            Enabled {
                low_latency,
                executable_stats,
                shader_objects,
                ray_generation,
                hit_execution,
                replay_descriptors,
                partial_tables,
                statistics: core.pipeline_statistics_query != 0,
                ray_queries,
                opacity_micromaps,
                partition_limit,
                clusters,
                ngx,
                nrc,
                fsr,
                denoiser_io: core.shader_storage_image_extended_formats != 0
                    && core.shader_storage_image_write_without_format != 0,
                multi_draw: core.multi_draw_indirect != 0,
                primitive_id: core.geometry_shader != 0,
            },
        ))
    }
}
