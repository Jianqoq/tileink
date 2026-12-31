use tileink::native_interop::vulkan::{
    ImageState, SemaphorePoint, SemaphoreWait, TargetSynchronization,
};
use tileink::{NativeRenderTarget, NativeTargetSubmission, NativeTargetUse};
#[path = "vulkan_capabilities.rs"]
mod capabilities;
use super::Result;
use ash::{Entry, vk};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::rc::Rc;
use tileink::native_interop::reflex::{Marker, Mode, Reflex};
use tileink::{
    NativeContext, NativeSubmission, NativeTexture,
    native_interop::vulkan::{ContextDescriptor, TextureDescriptor},
};
struct Platform {
    entry: Entry,
    instance: ash::Instance,
    surface_api: ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
}
impl Drop for Platform {
    fn drop(&mut self) {
        // SAFETY: Device/window owners retain this platform until their children are gone; surface is destroyed before the owned instance.
        unsafe {
            self.surface_api.destroy_surface(self.surface, None);
            self.instance.destroy_instance(None);
        }
    }
}
#[allow(
    clippy::struct_field_names,
    reason = "The wrapper owns a native API handle named after its Vulkan or DX12 object kind"
)]
struct Device {
    platform: Rc<Platform>,
    device: ash::Device,
    physical: vk::PhysicalDevice,
    queue: vk::Queue,
    swapchain_api: ash::khr::swapchain::Device,
}
impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: Host retirement precedes device destruction; this owner retains the logical device until its queues stop using child resources.
        unsafe {
            let _ = self.device.device_wait_idle();
            self.device.destroy_device(None);
        }
    }
}
struct Swapchain {
    device: Rc<Device>,
    handle: vk::SwapchainKHR,
    finished: Vec<vk::Semaphore>,
    acquired: Vec<vk::Semaphore>,
}
impl Drop for Swapchain {
    fn drop(&mut self) {
        // SAFETY: The host retires swapchain work before dropping its owned semaphores, views and swapchain.
        unsafe {
            for semaphore in self.finished.iter().chain(&self.acquired) {
                self.device.device.destroy_semaphore(*semaphore, None);
            }
            self.device
                .swapchain_api
                .destroy_swapchain(self.handle, None);
        }
    }
}
pub struct Host {
    // The controller must release its timeline before the swapchain or device.
    reflex: Option<Reflex>,
    low_latency: bool,
    images: Vec<NativeTexture>,
    pending: Vec<Option<NativeSubmission>>,
    initialized: Vec<bool>,
    context: NativeContext,
    swapchain: Option<Rc<Swapchain>>,
    device: Rc<Device>,
    size: [u32; 2],
    slot: usize,
    image: usize,
}
impl Host {
    pub fn new(window: &impl HasWindowHandle, validation: bool) -> Result<Self> {
        // SAFETY: The window and creation descriptors remain live; instance/device/surface owners preserve parent lifetimes and selected queue capabilities.
        unsafe {
            let entry = Entry::load()?;
            let mut extensions = vec![
                ash::khr::surface::NAME.as_ptr(),
                ash::khr::win32_surface::NAME.as_ptr(),
            ];
            if validation {
                extensions.push(ash::ext::debug_utils::NAME.as_ptr());
            }
            let layers = [c"VK_LAYER_KHRONOS_validation".as_ptr()];
            let api = entry
                .try_enumerate_instance_version()?
                .unwrap_or(vk::API_VERSION_1_0)
                .min(vk::API_VERSION_1_3);
            if api < vk::API_VERSION_1_2 {
                return Err("Vulkan presentation requires API 1.2".into());
            }
            // NVIDIA RTXGI 2.9's GetVulkanInstanceExtensions names the KHR
            // entry points even when the equivalent operations are core.
            let properties = ash::khr::get_physical_device_properties2::NAME;
            if api >= vk::API_VERSION_1_3
                && entry
                    .enumerate_instance_extension_properties(None)?
                    .iter()
                    .any(|extension| extension.extension_name_as_c_str().ok() == Some(properties))
            {
                extensions.push(properties.as_ptr());
            }
            let instance = entry.create_instance(
                &vk::InstanceCreateInfo::default()
                    .application_info(&vk::ApplicationInfo::default().api_version(api))
                    .enabled_extension_names(&extensions)
                    .enabled_layer_names(if validation { &layers } else { &[] }),
                None,
            )?;
            let surface_api = ash::khr::surface::Instance::new(&entry, &instance);
            let mut platform = Platform {
                entry,
                instance,
                surface_api,
                surface: vk::SurfaceKHR::null(),
            };
            let RawWindowHandle::Win32(handle) = window.window_handle()?.as_raw() else {
                return Err("expected Win32 window".into());
            };
            platform.surface =
                ash::khr::win32_surface::Instance::new(&platform.entry, &platform.instance)
                    .create_win32_surface(
                        &vk::Win32SurfaceCreateInfoKHR::default()
                            .hwnd(handle.hwnd.get())
                            .hinstance(handle.hinstance.ok_or("missing HINSTANCE")?.get()),
                        None,
                    )?;
            let platform = Rc::new(platform);
            let mut selected = None;
            for physical in platform.instance.enumerate_physical_devices()? {
                for (index, family) in platform
                    .instance
                    .get_physical_device_queue_family_properties(physical)
                    .iter()
                    .enumerate()
                {
                    if family
                        .queue_flags
                        .contains(vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE)
                        && platform.surface_api.get_physical_device_surface_support(
                            physical,
                            index as u32,
                            platform.surface,
                        )?
                    {
                        selected = Some((physical, index as u32));
                        break;
                    }
                }
                if selected.is_some() {
                    break;
                }
            }
            let (physical, family) = selected.ok_or("no Vulkan compute/present queue")?;
            // The host creates the presentation queue. Negotiate Tileink's
            // optional features here since an imported queue cannot add them.
            let (device, features) = tileink::native_interop::vulkan::create_presentation_device(
                &platform.instance,
                physical,
                family,
                api,
                tileink::native_interop::vulkan::PresentationOptions {
                    ray_queries: true,
                    denoising: true,
                    ray_reconstruction: true,
                    ..Default::default()
                },
            )?;
            let queue = device.get_device_queue(family, 0);
            let swapchain_api = ash::khr::swapchain::Device::new(&platform.instance, &device);
            let owner = Rc::new(Device {
                platform,
                device,
                physical,
                queue,
                swapchain_api,
            });
            let low_latency = features.supports_reflex();
            let context = features.import(ContextDescriptor {
                entry: owner.platform.entry.clone(),
                instance: owner.platform.instance.clone(),
                physical_device: physical,
                device: owner.device.clone(),
                queue,
                queue_family: family,
                texture_tables: false,
                timeline_semaphores: false,
                validation,
                owner: std::rc::Rc::<Device>::clone(&owner),
            })?;
            let this = Self {
                reflex: None,
                low_latency,
                images: Vec::new(),
                pending: vec![None, None],
                initialized: Vec::new(),
                context,
                swapchain: None,
                device: owner,
                size: [0; 2],
                slot: 0,
                image: 0,
            };
            Ok(this)
        }
    }
    fn resize(&mut self, size: [u32; 2], latency: bool) -> Result {
        self.retire()?;
        // SAFETY: The host retires pending frames before resize; queried capabilities bound the replacement swapchain and image views.
        unsafe {
            self.images.clear();
            self.reflex = None;
            self.swapchain = None;
            self.size = [0; 2];
            let owner = &self.device;
            let capabilities = owner
                .platform
                .surface_api
                .get_physical_device_surface_capabilities(owner.physical, owner.platform.surface)?;
            let formats = owner
                .platform
                .surface_api
                .get_physical_device_surface_formats(owner.physical, owner.platform.surface)?;
            let format = formats
                .iter()
                .find(|f| {
                    f.format == vk::Format::R8G8B8A8_UNORM
                        && f.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR
                })
                .ok_or("this example requires an RGBA8 UNORM swapchain")?;
            let usage = vk::ImageUsageFlags::STORAGE
                | vk::ImageUsageFlags::SAMPLED
                | vk::ImageUsageFlags::TRANSFER_SRC
                | vk::ImageUsageFlags::TRANSFER_DST;
            if !capabilities.supported_usage_flags.contains(usage) {
                return Err("surface lacks the required native target usages".into());
            }
            let (extent, count) = capabilities::select(&capabilities, size)?;
            let alpha = [
                vk::CompositeAlphaFlagsKHR::OPAQUE,
                vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED,
                vk::CompositeAlphaFlagsKHR::POST_MULTIPLIED,
                vk::CompositeAlphaFlagsKHR::INHERIT,
            ]
            .into_iter()
            .find(|flag| capabilities.supported_composite_alpha.contains(*flag))
            .ok_or("no composite alpha mode")?;
            let mut info = vk::SwapchainCreateInfoKHR::default()
                .surface(owner.platform.surface)
                .min_image_count(count)
                .image_format(format.format)
                .image_color_space(format.color_space)
                .image_extent(extent)
                .image_array_layers(1)
                .image_usage(usage)
                .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
                .pre_transform(capabilities.current_transform)
                .composite_alpha(alpha)
                .present_mode(vk::PresentModeKHR::FIFO)
                .clipped(true);
            let mut pace = vk::SwapchainLatencyCreateInfoNV::default().latency_mode_enable(true);
            if latency {
                info = info.push_next(&mut pace);
            }
            let handle = owner.swapchain_api.create_swapchain(&info, None)?;
            let mut swapchain = Swapchain {
                device: std::rc::Rc::clone(owner),
                handle,
                finished: Vec::new(),
                acquired: Vec::new(),
            };
            let raw_images = owner.swapchain_api.get_swapchain_images(handle)?;
            for _ in &raw_images {
                swapchain.finished.push(
                    owner
                        .device
                        .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)?,
                );
            }
            for _ in 0..2 {
                swapchain.acquired.push(
                    owner
                        .device
                        .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)?,
                );
            }
            self.initialized = vec![false; raw_images.len()];
            let swapchain = Rc::new(swapchain);
            for image in raw_images {
                self.images
                    .push(self.context.import_vulkan_texture(TextureDescriptor {
                        image,
                        size,
                        initial_layout: vk::ImageLayout::UNDEFINED,
                        final_layout: vk::ImageLayout::PRESENT_SRC_KHR,
                        initialized: false,
                        owner: std::rc::Rc::<Swapchain>::clone(&swapchain),
                    })?);
            }
            if latency {
                self.reflex = Some(Reflex::vulkan(
                    &owner.platform.instance,
                    &owner.device,
                    handle,
                )?);
            }
            self.swapchain = Some(swapchain);
            self.size = size;
            Ok(())
        }
    }
    fn retire(&mut self) -> Result {
        // Both resize and normal shutdown must complete rendering and WSI
        // presentation, and report their failures to the application.
        // SAFETY: The host retains the device and all pending frame resources throughout the idle wait.
        unsafe {
            self.device.device.device_wait_idle()?;
        }
        for pending in &mut self.pending {
            if let Some(submission) = pending.take() {
                submission.wait()?;
            }
        }
        Ok(())
    }
}
impl super::Host for Host {
    fn begin_reflex(&mut self, size: [u32; 2], mode: Mode) -> Result {
        if mode != Mode::Off {
            if !self.low_latency {
                return Err("VK_NV_low_latency2 or its dependencies unavailable".into());
            }
            if self.reflex.is_none() || self.size != size {
                self.resize(size, true)?;
            }
        }
        if let Some(ref mut r) = self.reflex {
            r.begin_frame(mode)?;
        }
        Ok(())
    }
    fn reflex(&self) -> Option<&Reflex> {
        self.reflex.as_ref()
    }
    fn preserves_target(&self) -> bool {
        false
    }
    fn context(&self) -> &NativeContext {
        &self.context
    }
    #[allow(
        clippy::expect_used,
        reason = "Successful resize installs the swapchain before image acquisition and out-of-date retries"
    )]
    fn acquire(&mut self, size: [u32; 2]) -> Result<NativeTexture> {
        if self.size != size {
            self.resize(size, self.reflex.is_some())?;
        }
        if let Some(submission) = self.pending[self.slot].take() {
            submission.wait()?;
        }
        // SAFETY: The retained swapchain and slot semaphore are live; the slot is retired before reuse and acquire returns an owned image index.
        unsafe {
            let (image, _) = match self.device.swapchain_api.acquire_next_image(
                self.swapchain
                    .as_ref()
                    .expect("Successful acquire/resize installs the swapchain before use")
                    .handle,
                u64::MAX,
                self.swapchain
                    .as_ref()
                    .expect("Successful acquire/resize installs the swapchain before use")
                    .acquired[self.slot],
                vk::Fence::null(),
            ) {
                Ok(image) => image,
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                    self.resize(size, self.reflex.is_some())?;
                    self.device.swapchain_api.acquire_next_image(
                        self.swapchain
                            .as_ref()
                            .expect("Successful acquire/resize installs the swapchain before use")
                            .handle,
                        u64::MAX,
                        self.swapchain
                            .as_ref()
                            .expect("Successful acquire/resize installs the swapchain before use")
                            .acquired[self.slot],
                        vk::Fence::null(),
                    )?
                }
                Err(error) => return Err(error.into()),
            };
            self.image = image as usize;
        }
        Ok(self.images[self.image].clone())
    }
    #[allow(
        clippy::expect_used,
        reason = "Target synchronization follows successful acquisition from the installed swapchain"
    )]
    fn target_use<'a>(&self, target: NativeRenderTarget<'a>) -> Result<NativeTargetUse<'a>> {
        let swapchain = self
            .swapchain
            .as_ref()
            .expect("Successful acquire/resize installs the swapchain before use");
        let incoming = ImageState {
            layout: if self.initialized[self.image] {
                vk::ImageLayout::PRESENT_SRC_KHR
            } else {
                vk::ImageLayout::UNDEFINED
            },
            stages: vk::PipelineStageFlags::TOP_OF_PIPE,
            access: vk::AccessFlags::empty(),
            queue_family: vk::QUEUE_FAMILY_IGNORED,
        };
        let outgoing = ImageState {
            layout: vk::ImageLayout::PRESENT_SRC_KHR,
            stages: vk::PipelineStageFlags::BOTTOM_OF_PIPE,
            access: vk::AccessFlags::empty(),
            queue_family: vk::QUEUE_FAMILY_IGNORED,
        };
        // SAFETY: The host tracks actual image layout/queue ownership and retains the binary semaphore waits and signals through presentation.
        Ok(unsafe {
            self.context.vulkan_target_use(
                target,
                TargetSynchronization {
                    incoming,
                    outgoing,
                    waits: vec![SemaphoreWait {
                        semaphore: SemaphorePoint::Binary(swapchain.acquired[self.slot]),
                        stages: vk::PipelineStageFlags::ALL_COMMANDS,
                    }],
                    signals: vec![SemaphorePoint::Binary(swapchain.finished[self.image])],
                    owner: std::rc::Rc::<Swapchain>::clone(swapchain),
                },
            )?
        })
    }
    #[allow(
        clippy::expect_used,
        reason = "Presentation follows successful acquire and retains that swapchain through completion"
    )]
    fn present(&mut self, submission: NativeTargetSubmission) -> Result {
        if submission.outgoing.state.layout != vk::ImageLayout::PRESENT_SRC_KHR {
            return Err("unexpected Vulkan output layout".into());
        }
        self.pending[self.slot] = Some(submission.submission);
        self.initialized[self.image] = true;
        let swapchain = self
            .swapchain
            .as_ref()
            .expect("Successful acquire/resize installs the swapchain before use");
        // SAFETY: The host retains the swapchain and finished semaphore; rendering signals that semaphore before queue presentation consumes it.
        unsafe {
            let finished = [swapchain.finished[self.image]];
            let handles = [swapchain.handle];
            let indices = [self.image as u32];
            let mut info = vk::PresentInfoKHR::default()
                .wait_semaphores(&finished)
                .swapchains(&handles)
                .image_indices(&indices);
            let ids;
            let mut present_id;
            if let Some(r) = &self.reflex
                && let Some(id) = r.frame_id()
            {
                ids = [id];
                present_id = vk::PresentIdKHR::default().present_ids(&ids);
                info = info.push_next(&mut present_id);
                r.mark(Marker::RenderEnd)?;
                r.mark(Marker::PresentStart)?;
            }
            let result = self
                .device
                .swapchain_api
                .queue_present(self.device.queue, &info);
            if let Some(r) = &self.reflex {
                r.mark(Marker::PresentEnd)?;
            }
            match result {
                Ok(_) => {}
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => self.size = [0; 2],
                Err(error) => return Err(error.into()),
            }
        }
        self.slot = (self.slot + 1) % self.pending.len();
        Ok(())
    }
    fn finish(&mut self) -> Result {
        self.retire()
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        // SAFETY: The host retains all WSI resources during the idle wait; a failed wait quarantines their owners instead of releasing in-flight handles.
        unsafe {
            if self.device.device.device_wait_idle().is_err() {
                // Do not destroy WSI semaphores or imported images with unknown completion.
                std::mem::forget((
                    std::rc::Rc::clone(&self.device),
                    self.swapchain.clone(),
                    self.images.clone(),
                    self.context.clone(),
                ));
            }
        }
    }
}
