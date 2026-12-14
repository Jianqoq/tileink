//! Native device ownership and submission receipts for recorded compute batches.
#[cfg(feature = "metal")]
mod metal;
use super::{Result, submissions::Ticket};
use crate::native::NativeBackend;
use std::{cell::RefCell, rc::Rc};

#[derive(Debug)]
pub(crate) enum SubmitError {
    /// The attempted submission was not accepted; earlier batches may still run.
    Rejected(Box<dyn std::error::Error>),
    /// Work may have been accepted without a usable completion receipt. The
    /// adapter keeps its leases and reports recovery/device loss to the caller.
    Unconfirmed(Box<dyn std::error::Error>),
}

#[derive(Clone)]
pub struct Adapter(Rc<RefCell<Device>>);

#[derive(Clone)]
pub struct Receipt {
    pub(crate) timer: Option<Rc<super::Timer>>,
    owner: Adapter,
    ticket: Ticket,
}
impl std::fmt::Debug for Receipt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.ticket.fmt(f)
    }
}
impl Receipt {
    pub(crate) fn belongs_to(&self, adapter: &Adapter) -> bool {
        self.owner.same_device(adapter)
    }
    pub fn is_complete(&self) -> Result<bool> {
        match &mut *self.owner.0.borrow_mut() {
            #[cfg(feature = "dx12")]
            Device::Dx12(device) => device.is_complete(&self.ticket),
            #[cfg(feature = "metal")]
            Device::Metal(device) => device.is_complete(&self.ticket),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(device) => device.is_complete(&self.ticket),
        }
    }
    pub fn readback(&self) -> Result<Vec<Vec<u8>>> {
        self.owner.readback(self)
    }
    pub fn assert_valid(&self) -> Result<()> {
        self.owner.assert_valid()
    }
}

enum Device {
    #[cfg(feature = "metal")]
    Metal(Box<super::metal::Metal>),
    #[cfg(feature = "dx12")]
    Dx12(Box<super::dx12::Dx12>),
    #[cfg(feature = "vulkan")]
    Vulkan(Box<super::vulkan::Vulkan>),
}

impl Adapter {
    #[cfg_attr(
        feature = "metal",
        allow(
            clippy::unnecessary_wraps,
            reason = "Metal exposes these counters directly. DXGI and Vulkan can lack the optional query."
        )
    )]
    pub(crate) fn memory_usage(&self) -> Option<crate::NativeMemory> {
        match &*self.0.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => d.memory_usage(),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => d.memory_usage(),
            #[cfg(feature = "metal")]
            Device::Metal(d) => {
                use objc2_metal::MTLDevice;
                Some(crate::NativeMemory {
                    used_bytes: d.device.currentAllocatedSize() as u64,
                    budget_bytes: d.device.recommendedMaxWorkingSetSize(),
                })
            }
        }
    }

    pub(crate) fn features(&self) -> (bool, bool) {
        match &*self.0.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => (true, d.timestamps_supported()),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => (d.graphics_supported(), d.timestamps_supported()),
            #[cfg(feature = "metal")]
            Device::Metal(_) => (true, true),
        }
    }
    #[cfg_attr(
        feature = "metal",
        allow(
            clippy::unnecessary_wraps,
            reason = "Metal uses command timing directly. Other adapters allocate fallible query resources."
        )
    )]
    pub(crate) fn timer(&self) -> Result<super::Timer> {
        match &*self.0.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => d.timer(),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => d.timer(),
            #[cfg(feature = "metal")]
            Device::Metal(_) => Ok(super::Timer::default()),
        }
    }
    pub(crate) fn upload_geometry(
        &self,
        vertices: &[u8],
        indices: &[u8],
    ) -> Result<super::graphics::Geometry> {
        match &*self.0.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(device) => device.upload_geometry(vertices, indices),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(device) => device.upload_geometry(vertices, indices),
            #[cfg(feature = "metal")]
            Device::Metal(device) => device.upload_geometry(vertices, indices),
        }
    }
    /// The exact mesh already owns all vertices referenced by the simplifier.
    /// A page only needs its own immutable, independently retired index stream.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(crate) fn upload_indices(
        &self,
        source: &super::graphics::Geometry,
        indices: &[u8],
    ) -> Result<super::graphics::Geometry> {
        match &*self.0.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(device) => device.upload_indices(source, indices),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(device) => device.upload_indices(source, indices),
        }
    }
    pub(crate) fn supports_samples(&self, samples: u32) -> bool {
        match &*self.0.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => d.supports_samples(samples),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => d.supports_samples(samples),
            #[cfg(feature = "metal")]
            Device::Metal(d) => d.supports_samples(samples),
        }
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) fn graphics_compiler(
        &self,
    ) -> impl Fn(super::graphics::SurfaceKey) -> Result<super::graphics::Pipeline> + Send + use<>
    {
        match &*self.0.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(device) => device.graphics_compiler(),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(device) => device.graphics_compiler(),
        }
    }
    pub(crate) fn graphics_surface(
        &self,
        key: super::graphics::SurfaceKey,
        cache: &super::graphics::Pipelines,
    ) -> Result<super::graphics::Surface> {
        match &*self.0.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(device) => device.graphics_surface(key, cache),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(device) => device.graphics_surface(key, cache),
            #[cfg(feature = "metal")]
            Device::Metal(device) => device.graphics_surface(key, cache),
        }
    }
    #[cfg(feature = "dx12")]
    pub fn import_dx12_texture(
        &self,
        descriptor: crate::native::interop::dx12::TextureDescriptor,
    ) -> Result<(super::texture::Allocation, [u32; 2])> {
        match &*self.0.borrow() {
            Device::Dx12(device) => device.import_texture(descriptor),
            #[cfg(feature = "vulkan")]
            _ => Err("DX12 image requires a DX12 context".into()),
        }
    }

    #[cfg(feature = "vulkan")]
    pub(in crate::native) fn from_vulkan(
        descriptor: crate::native::interop::vulkan::ContextDescriptor,
        enabled: super::vulkan::device::Enabled,
    ) -> Result<Self> {
        Ok(Self(Rc::new(RefCell::new(Device::Vulkan(Box::new(
            super::vulkan::Vulkan::from_imported(descriptor, enabled)?,
        ))))))
    }

    #[cfg(feature = "vulkan")]
    pub(in crate::native) fn ngx_extensions(&self) -> bool {
        let Device::Vulkan(device) = &*self.0.borrow();
        device.enabled.lighting.ngx
    }

    #[cfg(feature = "dx12")]
    pub fn from_dx12(descriptor: crate::native::interop::dx12::ContextDescriptor) -> Result<Self> {
        Ok(Self(Rc::new(RefCell::new(Device::Dx12(Box::new(
            super::dx12::Dx12::from_imported(descriptor)?,
        ))))))
    }

    pub fn same_device(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
    pub fn allocate_buffer(&self, size: usize) -> Result<super::buffer::Allocation> {
        match &*self.0.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(device) => device.allocate_buffer(size),
            #[cfg(feature = "metal")]
            Device::Metal(device) => device.allocate_buffer(size),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(device) => device.allocate_buffer(size),
        }
    }
    #[allow(
        clippy::unnecessary_wraps,
        reason = "Metal has no native reconstruction bridge"
    )]
    pub(in crate::native) fn reconstruction_device(&self) -> Option<super::reconstruction::Device> {
        match &*self.0.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => Some(d.reconstruction_device()),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => Some(d.reconstruction_device()),
            #[cfg(feature = "metal")]
            Device::Metal(_) => None,
        }
    }
    pub(in crate::native) fn ray_queries(&self) -> bool {
        match &*self.0.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => d.ray_queries(),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => d.ray_queries(),
            #[cfg(feature = "metal")]
            Device::Metal(d) => d.ray_queries(),
        }
    }
    pub(in crate::native) fn acceleration(
        &self,
        data: &super::ray::Build,
    ) -> Result<super::ray::Acceleration> {
        if !self.ray_queries()
            || data.instances.is_empty()
            || data.instances.len() > 0x100_0000
            || data.meshes.iter().any(|r| {
                r.is_empty() || !r.len().is_multiple_of(3) || r.end as usize > data.vertices.len()
            })
            || data.instances.iter().any(|p| {
                p.mesh >= data.meshes.len() || p.transform.iter().flatten().any(|x| !x.is_finite())
            })
        {
            return Err("unsupported device or invalid ray geometry".into());
        }
        let native = match &*self.0.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => d.acceleration(data)?,
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => d.acceleration(data)?,
            #[cfg(feature = "metal")]
            Device::Metal(d) => d.acceleration(data)?,
        };
        Ok(super::ray::Acceleration {
            native: Rc::new(native),
            built: Rc::default(),
            adapter: self.clone(),
        })
    }
    #[cfg(feature = "vulkan")]
    pub fn import_vulkan_texture(
        &self,
        descriptor: crate::native::interop::vulkan::TextureDescriptor,
    ) -> Result<super::texture::Allocation> {
        match &*self.0.borrow() {
            Device::Vulkan(device) => device.import_texture(descriptor),
            #[cfg(feature = "dx12")]
            _ => Err("Vulkan image requires a Vulkan context".into()),
        }
    }
    pub fn supports_blocks(&self, format: crate::scene3d::pbr::BlockFormat) -> bool {
        match &*self.0.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(device) => device.supports_blocks(format),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(device) => device.supports_blocks(format),
            #[cfg(feature = "metal")]
            Device::Metal(device) => device.supports_blocks(format),
        }
    }
    pub fn allocate_texture(
        &self,
        size: [u32; 2],
        layers: u32,
        array: bool,
        format: crate::ShaderTextureFormat,
        blocks: Option<crate::scene3d::pbr::BlockFormat>,
    ) -> Result<super::texture::Allocation> {
        match &*self.0.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(device) => device.allocate_texture(size, layers, array, format, blocks),
            #[cfg(feature = "metal")]
            Device::Metal(device) => device.allocate_texture(size, layers, array, format, blocks),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(device) => device.allocate_texture(size, layers, array, format, blocks),
        }
    }
    pub fn with_options(
        backend: NativeBackend,
        options: &crate::native::NativeContextOptions,
    ) -> Result<Self> {
        let device = match backend {
            #[cfg(feature = "metal")]
            NativeBackend::Metal => {
                Device::Metal(Box::new(super::metal::Metal::with_options(options)?))
            }
            #[cfg(feature = "dx12")]
            NativeBackend::Dx12 => {
                Device::Dx12(Box::new(super::dx12::Dx12::with_options(options)?))
            }
            #[cfg(feature = "vulkan")]
            NativeBackend::Vulkan => {
                Device::Vulkan(Box::new(super::vulkan::Vulkan::with_options(options)?))
            }
            #[cfg(not(all(feature = "dx12", feature = "vulkan")))]
            _ => return Err("native API feature is disabled".into()),
        };
        Ok(Self(Rc::new(RefCell::new(device))))
    }
    pub fn limits(&self) -> super::renderer::recording::Limits {
        match &*self.0.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(device) => device.limits(),
            #[cfg(feature = "metal")]
            Device::Metal(device) => device.limits(),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(device) => device.limits(),
        }
    }
    pub fn submit_compute(
        &self,
        batch: &super::compute::ComputeBatch,
    ) -> std::result::Result<Receipt, SubmitError> {
        for resource in batch.resources() {
            if let super::compute::Resource::Acceleration(map) = resource
                && !self.same_device(&map.adapter)
            {
                return Err(SubmitError::Rejected(
                    "foreign acceleration structure".into(),
                ));
            }
            if let super::compute::Resource::PersistentBuffer(upload) = resource
                && !self.same_device(&upload.buffer.adapter)
            {
                return Err(SubmitError::Rejected(
                    "persistent buffer belongs to another logical device".into(),
                ));
            }
            if let super::compute::Resource::Texture(texture) = resource
                && let Some(texture) = &texture.persistent
                && !self.same_device(&texture.context.adapter)
            {
                return Err(SubmitError::Rejected(
                    "persistent texture belongs to another logical device".into(),
                ));
            }
        }
        let mut device = self.0.borrow_mut();
        let (result, unconfirmed) = match &mut *device {
            #[cfg(feature = "dx12")]
            Device::Dx12(device) => (device.submit_compute(batch), device.unconfirmed()),
            #[cfg(feature = "metal")]
            Device::Metal(device) => (device.submit_compute(batch), device.unconfirmed()),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(device) => (device.submit_compute(batch), device.unconfirmed()),
        };
        result
            .map(|ticket| {
                batch.confirm_submission();
                Receipt {
                    timer: batch.timer.get().cloned(),
                    owner: self.clone(),
                    ticket,
                }
            })
            .map_err(|error| {
                if unconfirmed {
                    SubmitError::Unconfirmed(error)
                } else {
                    SubmitError::Rejected(error)
                }
            })
    }
    pub fn readback(&self, receipt: &Receipt) -> Result<Vec<Vec<u8>>> {
        if !Rc::ptr_eq(&self.0, &receipt.owner.0) {
            return Err("receipt belongs to another device generation".into());
        }
        let ticket = &receipt.ticket;
        match &mut *self.0.borrow_mut() {
            #[cfg(feature = "dx12")]
            Device::Dx12(device) => device.readback_batch(ticket),
            #[cfg(feature = "metal")]
            Device::Metal(device) => device.readback_batch(ticket),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(device) => device.readback_batch(ticket),
        }
    }
    pub fn pending_count(&self) -> usize {
        match &*self.0.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(device) => device.pending_count(),
            #[cfg(feature = "metal")]
            Device::Metal(device) => device.pending_count(),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(device) => device.pending_count(),
        }
    }
    pub fn assert_valid(&self) -> Result<()> {
        match &*self.0.borrow() {
            #[cfg(feature = "metal")]
            Device::Metal(device) => device.assert_valid(),
            #[cfg(feature = "dx12")]
            Device::Dx12(device) => super::dx12::assert_valid(&device.validation_queue()),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(device) => {
                let messages = device.validation_messages();
                let messages = messages
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let result = if messages.is_empty() {
                    Ok(())
                } else {
                    Err(format!("Vulkan validation: {messages:?}").into())
                };
                drop(messages);
                result
            }
        }
    }
}

#[cfg(all(test, any(feature = "dx12", feature = "vulkan")))]
impl Adapter {
    pub(crate) fn import_context_for_test(
        host: &crate::NativeContext,
    ) -> Result<crate::NativeContext> {
        // SAFETY: The test retains the host adapter and imports clones of its live native device/queue handles.
        unsafe {
            match &*host.adapter.0.borrow() {
                #[cfg(feature = "dx12")]
                Device::Dx12(device) => {
                    Ok(crate::NativeContext::from_dx12(device.import_descriptor())?)
                }
                #[cfg(feature = "vulkan")]
                Device::Vulkan(device) => Ok(crate::NativeContext::from_vulkan(
                    device.import_descriptor(Rc::new(host.clone())),
                )?),
            }
        }
    }
}

#[cfg(all(test, feature = "dx12"))]
impl Adapter {
    pub(crate) fn dx12_device_for_test(
        &self,
    ) -> windows::Win32::Graphics::Direct3D12::ID3D12Device {
        match &*self.0.borrow() {
            Device::Dx12(device) => device.import_descriptor().device,
        }
    }
}

#[cfg(all(test, feature = "vulkan"))]
impl Adapter {
    pub(crate) fn vulkan_descriptor_for_test(
        host: &crate::NativeContext,
    ) -> crate::native::interop::vulkan::ContextDescriptor {
        match &*host.adapter.0.borrow() {
            Device::Vulkan(device) => device.import_descriptor(Rc::new(host.clone())),
        }
    }
}

#[cfg(all(test, feature = "dx12"))]
impl Adapter {
    pub(crate) fn inject_dx12_signal_failure_for_test(&self) {
        match &mut *self.0.borrow_mut() {
            Device::Dx12(device) => device.inject_signal_failure_for_test(),
        }
    }
}
