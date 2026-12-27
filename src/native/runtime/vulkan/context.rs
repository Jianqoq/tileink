//! Device selection, creation and immutable rendering limits.
use super::*;
use crate::native::runtime::renderer::recording::Limits;

// A compute-only family can precede a combined family. Prefer a single queue
// that can run the complete graph, while preserving compute-only 2D devices.
// Imported contexts keep the host's family and report its actual capabilities.
fn queue_family(families: &[vk::QueueFamilyProperties]) -> Option<usize> {
    families
        .iter()
        .enumerate()
        .filter(|(_, p)| p.queue_count > 0 && p.queue_flags.contains(vk::QueueFlags::COMPUTE))
        .min_by_key(|(_, p)| !p.queue_flags.contains(vk::QueueFlags::GRAPHICS))
        .map(|(index, _)| index)
}

#[test]
fn choose_shared_graphics_compute_queue_without_excluding_compute_only_devices() {
    use vk::QueueFlags as Q;
    let family = |queue_flags| vk::QueueFamilyProperties {
        queue_flags,
        queue_count: 1,
        ..Default::default()
    };
    let graphics = family(Q::GRAPHICS);
    let compute = family(Q::COMPUTE);
    let shared = family(Q::GRAPHICS | Q::COMPUTE);
    let unavailable = vk::QueueFamilyProperties {
        queue_count: 0,
        ..shared
    };
    assert_eq!(queue_family(&[unavailable, compute]), Some(1));
    assert_eq!(queue_family(&[compute, graphics, shared, shared]), Some(2));
    assert_eq!(queue_family(&[graphics, compute, compute]), Some(1));
    assert_eq!(queue_family(&[graphics]), None);
    assert_eq!(queue_family(&[]), None);
}

impl Vulkan {
    pub(in crate::native::runtime) fn memory_usage(&self) -> Option<crate::NativeMemory> {
        // Only physical-device properties are needed. This also works for
        // imported devices without requiring changes to their feature chains.
        let mut budget = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
        // SAFETY: The instance owns this physical device. Extension names are
        // NUL-terminated and both output structures live through the query.
        unsafe {
            if self.memory_budget.get().is_none() {
                let extensions = self
                    .instance
                    .enumerate_device_extension_properties(self.physical)
                    .ok()?;
                self.memory_budget.get_or_init(|| {
                    extensions.iter().any(|ext| {
                        std::ffi::CStr::from_ptr(ext.extension_name.as_ptr())
                            == ash::ext::memory_budget::NAME
                    })
                });
            }
            if !self.memory_budget.get().copied()? {
                return None;
            }
            let mut props = vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut budget);
            self.instance
                .get_physical_device_memory_properties2(self.physical, &mut props);
        }
        let mut usage = crate::NativeMemory {
            used_bytes: 0,
            budget_bytes: 0,
        };
        for (i, heap) in self.memory.memory_heaps[..self.memory.memory_heap_count as usize]
            .iter()
            .enumerate()
        {
            if heap.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL) {
                usage.used_bytes += budget.heap_usage[i];
                usage.budget_bytes += budget.heap_budget[i];
            }
        }
        Some(usage)
    }

    #[cfg(test)]
    pub fn new(identity: &str) -> Result<Self> {
        Self::with_options(&crate::native::NativeContextOptions {
            physical_adapter: Some(identity.to_owned()),
            validation: true,
        })
    }

    pub fn with_options(options: &crate::native::NativeContextOptions) -> Result<Self> {
        // All native handles remain owned by this context until GPU completion.
        // SAFETY: Loaded entry points, extension names and creation arrays remain live; owned instance/device handles retain their required parents.
        unsafe {
            let entry = Entry::load()?;
            let messages = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
            let layers = if options.validation {
                vec![c"VK_LAYER_KHRONOS_validation".as_ptr()]
            } else {
                Vec::new()
            };
            let mut extensions = if options.validation {
                vec![ash::ext::debug_utils::NAME.as_ptr()]
            } else {
                Vec::new()
            };
            let mut debug_info = validation::info(&messages);
            let api = entry
                .try_enumerate_instance_version()?
                .unwrap_or(vk::API_VERSION_1_0)
                .min(vk::API_VERSION_1_3);
            if cfg!(windows)
                && api >= vk::API_VERSION_1_3
                && entry
                    .enumerate_instance_extension_properties(None)?
                    .iter()
                    .any(|x| {
                        x.extension_name_as_c_str().ok()
                            == Some(ash::khr::get_physical_device_properties2::NAME)
                    })
            {
                extensions.push(ash::khr::get_physical_device_properties2::NAME.as_ptr());
            }
            let info = vk::ApplicationInfo::default().api_version(api);
            let mut instance_info = vk::InstanceCreateInfo::default()
                .application_info(&info)
                .enabled_layer_names(&layers)
                .enabled_extension_names(&extensions);
            if options.validation {
                instance_info = instance_info.push_next(&mut debug_info);
            }
            let instance = entry.create_instance(&instance_info, None)?;
            let selection = (|| -> Result<_> {
                for physical in instance.enumerate_physical_devices()? {
                    let mut id = vk::PhysicalDeviceIDProperties::default();
                    let mut props = vk::PhysicalDeviceProperties2::default().push_next(&mut id);
                    instance.get_physical_device_properties2(physical, &mut props);
                    if options.physical_adapter.is_some() && id.device_luid_valid == 0 {
                        continue;
                    }
                    let actual = crate::hex::encode(&id.device_luid);
                    if options
                        .physical_adapter
                        .as_ref()
                        .is_some_and(|identity| identity != &actual)
                    {
                        continue;
                    }
                    let family = queue_family(
                        &instance.get_physical_device_queue_family_properties(physical),
                    )
                    .ok_or("no compute queue")? as u32;
                    return Ok((physical, family));
                }
                Err("requested native Vulkan physical GPU unavailable".into())
            })();
            let (physical, family) = match selection {
                Ok(v) => v,
                Err(e) => {
                    instance.destroy_instance(None);
                    return Err(e);
                }
            };
            // SAFETY: The physical device and family were selected from this instance.
            let (device, texture_tables, enabled) =
                match super::device::create(&instance, physical, family, api, None) {
                    Ok(result) => result,
                    Err(e) => {
                        instance.destroy_instance(None);
                        return Err(e);
                    }
                };
            let queue = device.get_device_queue(family, 0);
            Self::from_parts(ContextParts {
                entry,
                instance,
                device,
                physical,
                queue,
                family,
                texture_tables,
                timeline_semaphores: false,
                enabled,
                validation: options.validation,
                messages,
                host_owner: None,
            })
        }
    }

    pub fn from_imported(
        descriptor: crate::native::interop::vulkan::ContextDescriptor,
        enabled: super::device::Enabled,
    ) -> Result<Self> {
        let crate::native::interop::vulkan::ContextDescriptor {
            entry,
            instance,
            physical_device: physical,
            device,
            queue,
            queue_family: family,
            texture_tables,
            timeline_semaphores,
            validation,
            owner,
        } = descriptor;
        // SAFETY: The caller retains imported handles and required parent objects; queue-family capabilities are validated before context use.
        unsafe {
            let families = instance.get_physical_device_queue_family_properties(physical);
            if families
                .get(family as usize)
                .is_none_or(|family| !family.queue_flags.contains(vk::QueueFlags::COMPUTE))
                || queue == vk::Queue::null()
            {
                return Err("imported Vulkan queue must support compute".into());
            }
            if instance
                .get_physical_device_properties(physical)
                .api_version
                < vk::API_VERSION_1_1
            {
                return Err("native Vulkan requires API 1.1".into());
            }
        }
        Self::from_parts(ContextParts {
            entry,
            instance,
            physical,
            device,
            queue,
            family,
            texture_tables,
            timeline_semaphores,
            validation,
            messages: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            host_owner: Some(owner),
            enabled,
        })
    }

    fn from_parts(parts: ContextParts) -> Result<Self> {
        let ContextParts {
            entry,
            instance,
            device,
            physical,
            queue,
            family,
            texture_tables,
            timeline_semaphores,
            validation,
            messages,
            host_owner,
            enabled,
        } = parts;
        // SAFETY: The supplied instance, physical device and logical device are live and related; queried properties and created command resources are retained.
        unsafe {
            let memory = instance.get_physical_device_memory_properties(physical);
            let properties = instance.get_physical_device_properties(physical);
            let families = instance.get_physical_device_queue_family_properties(physical);
            let debug = ash::ext::debug_utils::Instance::new(&entry, &instance);
            let supports = |format, flags| {
                instance
                    .get_physical_device_format_properties(physical, format)
                    .optimal_tiling_features
                    .contains(flags)
            };
            let graphics = families[family as usize]
                .queue_flags
                .contains(vk::QueueFlags::GRAPHICS)
                && supports(
                    vk::Format::D32_SFLOAT,
                    vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT,
                )
                && supports(
                    vk::Format::R8G8B8A8_UNORM,
                    vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND
                        | vk::FormatFeatureFlags::TRANSFER_SRC,
                );
            let mut this = Self {
                programs: compute_pipeline::Programs::new(enabled, &instance, physical, &device),
                executable: enabled.executable_stats.then(|| {
                    ash::khr::pipeline_executable_properties::Device::new(&instance, &device)
                }),
                graphics: if graphics {
                    super::GraphicsSupport::Forward
                } else {
                    super::GraphicsSupport::Unavailable
                },
                // Imported devices expose only the host-authorized queue.
                secondary: (host_owner.is_none() && families[family as usize].queue_count >= 2)
                    .then(|| device.get_device_queue(family, 1)),
                host_owner,
                entry,
                debug,
                messenger: vk::DebugUtilsMessengerEXT::null(),
                messages,
                instance,
                memory_budget: std::cell::OnceCell::new(),
                physical,
                device,
                memory,
                queue,
                pending: Pending::new(),
                frame_cache: frame_cache::Cache::default(),
                properties,
                warmup: super::super::warmup::Warmup::default(),
                compute_pipelines: BTreeMap::new(),
                family,
                failed: false,
                texture_tables,
                timeline_semaphores,
                enabled,
                families,
                #[cfg(test)]
                injected_submit_error: None,
            };
            if validation {
                let debug_info = validation::info(&this.messages);
                this.messenger = this.debug.create_debug_utils_messenger(&debug_info, None)?;
            }
            Ok(this)
        }
    }

    pub(in crate::native::runtime) fn streaming_geometry_slots(&self) -> u32 {
        super::limits::streaming_geometry_slots(
            self.enabled.partial_tables,
            &self.properties.limits,
        )
    }

    pub fn limits(&self) -> Limits {
        let limits = self.properties.limits;
        Limits {
            image_dimension: limits.max_image_dimension2_d,
            atlas_pages: limits.max_image_array_layers,
            texture_table_len: if self.texture_tables {
                crate::shared::gpu_constants::NATIVE_TEXTURE_TABLE_CAPACITY
            } else {
                0
            },
            storage_buffer_bytes: limits.max_storage_buffer_range,
            dispatch_dimension: limits.max_compute_work_group_count[0]
                .min(limits.max_compute_work_group_count[1]),
        }
    }
}

struct ContextParts {
    entry: Entry,
    instance: ash::Instance,
    device: ash::Device,
    physical: vk::PhysicalDevice,
    queue: vk::Queue,
    family: u32,
    texture_tables: bool,
    timeline_semaphores: bool,
    enabled: super::device::Enabled,
    validation: bool,
    messages: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    host_owner: Option<std::rc::Rc<dyn std::any::Any>>,
}

impl Vulkan {
    pub(in crate::native::runtime) fn start_warmup(
        &mut self,
        plan: super::super::warmup::Manifest,
    ) -> Result<usize> {
        let device = self.device.clone();
        let properties = self.properties;
        let executable = self.executable.clone();
        plan.check_ray_generation(self.enabled.ray_generation, false, false)?;
        let programs = self.programs.clone();
        let modules = compute_pipeline::Modules::default();
        self.warmup
            .start(plan, &self.compute_pipelines, move |batch, out| {
                modules.warm(
                    &device,
                    &properties,
                    executable.as_ref(),
                    &programs,
                    out,
                    batch,
                )
            })
    }
    pub(in crate::native::runtime) fn finish_warmup(&mut self) -> Result<usize> {
        self.warmup.finish(&mut self.compute_pipelines)
    }
}
