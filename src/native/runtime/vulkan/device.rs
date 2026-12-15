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

#[test]
fn presentation_requests_expand_only_reconstruction_dependencies() {
    use crate::native_interop::vulkan::PresentationOptions;
    let mut request = PresentationOptions::default();
    assert_eq!(request.requested(), Lighting::default());
    request.denoising = true;
    assert_eq!(
        request.requested(),
        Lighting {
            nrd: true,
            ..Default::default()
        }
    );
    request.denoising = false;
    request.ray_queries = true;
    assert_eq!(
        request.requested(),
        Lighting {
            queries: true,
            ..Default::default()
        }
    );
    request.ray_queries = false;
    request.ray_reconstruction = true;
    assert_eq!(request.requested(), Lighting::ALL);
}

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::native) struct Lighting {
    pub queries: bool,
    pub nrd: bool,
    pub ngx: bool,
}

/// Only capabilities actually enabled on the logical device may be used.
/// A raw import has no proof of support for multiDrawIndirect.
#[derive(Clone, Copy, Debug, Default)]
pub(in crate::native) struct Enabled {
    pub lighting: Lighting,
    pub multi_draw: bool,
    pub fsr: bool,
}

impl Lighting {
    const ALL: Self = Self {
        queries: true,
        nrd: true,
        ngx: true,
    };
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
        let requested = present.map_or(Lighting::ALL, PresentationOptions::requested);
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
        let mut sync = vk::PhysicalDeviceSynchronization2Features::default();
        if requested.nrd
            && api >= vk::API_VERSION_1_3
            && instance
                .get_physical_device_properties(physical)
                .api_version
                >= vk::API_VERSION_1_3
        {
            instance.get_physical_device_features2(
                physical,
                &mut vk::PhysicalDeviceFeatures2::default().push_next(&mut sync),
            );
        }
        let nrd = sync.synchronization2 != 0
            && supported.shader_storage_image_extended_formats != 0
            && supported.shader_storage_image_write_without_format != 0
            && instance
                .get_physical_device_format_properties(
                    physical,
                    vk::Format::A2B10G10R10_UNORM_PACK32,
                )
                .optimal_tiling_features
                .contains(vk::FormatFeatureFlags::STORAGE_IMAGE);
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
        let nrd = nrd
            && indexing.descriptor_binding_partially_bound != 0
            && has(ash::khr::push_descriptor::NAME);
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
            .shader_int16(fsr)
            .multi_draw_indirect(supported.multi_draw_indirect != 0)
            .shader_storage_image_extended_formats(nrd || fsr)
            .shader_storage_image_write_without_format(nrd || fsr);
        let mut table_extensions = if texture_tables && tables_ext {
            vec![ash::ext::descriptor_indexing::NAME.as_ptr()]
        } else {
            Vec::new()
        };
        let ray_queries = requested.queries
            && texture_tables
            && super::ray::supported(instance, physical, &extensions);
        let mut address =
            vk::PhysicalDeviceBufferDeviceAddressFeatures::default().buffer_device_address(true);
        let mut structure = vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default()
            .acceleration_structure(true);
        let mut query = vk::PhysicalDeviceRayQueryFeaturesKHR::default().ray_query(true);
        if ray_queries {
            table_extensions.extend(super::ray::EXTENSIONS.iter().map(|e| e.as_ptr()));
        }
        // NGX RR uses the NVIDIA import extensions, push descriptors
        // and buffer device addresses. Keep them optional on all devices.
        let import = [c"VK_NVX_binary_import", c"VK_NVX_image_view_handle"];
        let ngx = requested.ngx && ray_queries && nrd && import.iter().all(|name| has(name));
        if ngx {
            table_extensions.extend(import.map(std::ffi::CStr::as_ptr));
        }
        let mut indexing = vk::PhysicalDeviceDescriptorIndexingFeatures::default()
            .descriptor_binding_partially_bound(nrd)
            .shader_sampled_image_array_non_uniform_indexing(texture_tables);
        if nrd {
            table_extensions.push(ash::khr::push_descriptor::NAME.as_ptr());
        }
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
        let mut device_info = vk::DeviceCreateInfo::default()
            .enabled_features(&core)
            .queue_create_infos(&queues)
            .enabled_extension_names(&table_extensions);
        if fsr {
            device_info = device_info.push_next(&mut float16);
        }
        if maintenance_required {
            device_info = device_info.push_next(&mut maintenance);
        }
        if nrd {
            device_info = device_info.push_next(&mut sync);
        }
        if texture_tables || nrd {
            device_info = device_info.push_next(&mut indexing);
        }
        if ray_queries {
            device_info = device_info
                .push_next(&mut address)
                .push_next(&mut structure)
                .push_next(&mut query);
        }

        Ok((
            instance.create_device(physical, &device_info, None)?,
            texture_tables,
            Enabled {
                lighting: Lighting {
                    queries: ray_queries,
                    nrd,
                    ngx,
                },
                fsr,
                multi_draw: core.multi_draw_indirect != 0,
            },
        ))
    }
}
