//! Enable the same optional features on compute and presentation devices.
//! Physical support alone never proves a host enabled an extension.
use super::{Result, vk};
use crate::native_interop::vulkan::PresentationOptions;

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

/// Only capabilities actually enabled on the logical device may be used.
/// A raw import has no proof of support for multiDrawIndirect.
#[derive(Clone, Copy, Debug, Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent logical device capabilities"
)]
pub(in crate::native) struct Enabled {
    pub executable_stats: bool,
    pub shader_objects: bool,
    pub ray_generation: bool,
    pub statistics: bool,
    pub ray_queries: bool,
    pub opacity_micromaps: bool,
    pub partition_limit: u32,
    pub clusters: Option<crate::native::runtime::ray::cluster::Limits>,
    pub ngx: bool,
    pub radiance_cache: bool,
    pub multi_draw: bool,
    pub primitive_id: bool,
    pub fsr: bool,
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
            // Fragment PrimitiveId requires Geometry capability in SPIR-V.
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
        let mut indexing = vk::PhysicalDeviceDescriptorIndexingFeatures::default()
            .shader_sampled_image_array_non_uniform_indexing(texture_tables)
            .shader_storage_buffer_array_non_uniform_indexing(ray_queries)
            .descriptor_binding_partially_bound(ngx);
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
        let mut layout = vk::PhysicalDeviceScalarBlockLayoutFeatures::default();
        let mut uniform = vk::PhysicalDeviceUniformBufferStandardLayoutFeatures::default();
        let mut storage = vk::PhysicalDevice16BitStorageFeatures::default();
        let extensions = [
            ash::ext::memory_budget::NAME,
            ash::khr::buffer_device_address::NAME,
        ];
        let radiance_cache = if ngx
            && fsr
            && float16.shader_float16 != 0
            && core.shader_int64 != 0
            && extensions.iter().all(|e| has(e))
        {
            instance.get_physical_device_features2(
                physical,
                &mut vk::PhysicalDeviceFeatures2::default()
                    .push_next(&mut layout)
                    .push_next(&mut uniform)
                    .push_next(&mut storage),
            );
            layout.scalar_block_layout != 0
                && uniform.uniform_buffer_standard_layout != 0
                && storage.storage_buffer16_bit_access != 0
        } else {
            false
        };
        if radiance_cache {
            table_extensions.extend(extensions.map(std::ffi::CStr::as_ptr));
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
        // Only the fused opacity-mapped RR integrator selects this stage.
        // It uses inline ray queries, never invocation reorder or TraceRay.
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
        let mut device_info = vk::DeviceCreateInfo::default()
            .enabled_features(&core)
            .queue_create_infos(&queues)
            .enabled_extension_names(&table_extensions);
        if ray_generation {
            rays = vk::PhysicalDeviceRayTracingPipelineFeaturesKHR::default()
                .ray_tracing_pipeline(true);
            device_info = device_info.push_next(&mut rays);
        }
        if shader_objects {
            objects.p_next = std::ptr::null_mut();
            rendering.p_next = std::ptr::null_mut();
            device_info = device_info
                .push_next(&mut rendering)
                .push_next(&mut objects);
        }
        if radiance_cache {
            storage =
                vk::PhysicalDevice16BitStorageFeatures::default().storage_buffer16_bit_access(true);
            layout.p_next = std::ptr::null_mut();
            uniform.p_next = std::ptr::null_mut();
            device_info = device_info
                .push_next(&mut layout)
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
                executable_stats,
                shader_objects,
                ray_generation,
                statistics: core.pipeline_statistics_query != 0,
                ray_queries,
                opacity_micromaps,
                partition_limit,
                clusters,
                radiance_cache,
                ngx,
                fsr,
                multi_draw: core.multi_draw_indirect != 0,
                primitive_id: core.geometry_shader != 0,
            },
        ))
    }
}
