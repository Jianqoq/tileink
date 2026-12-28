//! Native device ownership and submission receipts for recorded compute batches.
#[cfg(feature = "metal")]
mod metal;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
mod precompile;
use super::{Result, submissions::Ticket};
use crate::native::NativeBackend;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
};

#[derive(Debug)]
pub(crate) enum SubmitError {
    /// The attempted submission was not accepted; earlier batches may still run.
    Rejected(Box<dyn std::error::Error>),
    /// Work may have been accepted without a usable completion receipt. The
    /// adapter keeps its leases and reports recovery/device loss to the caller.
    Unconfirmed(Box<dyn std::error::Error>),
}

#[derive(Clone)]
pub struct Adapter(Rc<Queue>);

struct Queue {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    capture: RefCell<Option<super::warmup::Capture>>,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    geometry: super::graphics::GeometryPool,
    device: RefCell<Device>,
    // Separate from the device borrow so dropping a receipt never enters a
    // backend, including while unwinding an unsuccessful frame recording.
    abandoned: RefCell<VecDeque<Ticket>>,
}

pub struct Receipt {
    claimed: Cell<bool>,
    pub(crate) timer: Option<Rc<super::Timer>>,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(crate) profile: Option<Rc<super::profile::Capture>>,
    owner: Adapter,
    ticket: Ticket,
}
impl Drop for Receipt {
    fn drop(&mut self) {
        if !self.claimed.get() {
            self.owner
                .0
                .abandoned
                .borrow_mut()
                .push_back(self.ticket.clone());
        }
    }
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
        self.owner.0.device.borrow_mut().is_complete(&self.ticket)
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

impl Device {
    fn is_complete(&mut self, ticket: &Ticket) -> Result<bool> {
        match self {
            #[cfg(feature = "dx12")]
            Self::Dx12(device) => device.is_complete(ticket),
            #[cfg(feature = "metal")]
            Self::Metal(device) => device.is_complete(ticket),
            #[cfg(feature = "vulkan")]
            Self::Vulkan(device) => device.is_complete(ticket),
        }
    }

    fn retire(&mut self, ticket: &Ticket, copy: bool) -> Result<Vec<Vec<u8>>> {
        match self {
            #[cfg(feature = "dx12")]
            Self::Dx12(d) => d.retire_batch(ticket, copy),
            #[cfg(feature = "vulkan")]
            Self::Vulkan(d) => d.retire_batch(ticket, copy),
            #[cfg(feature = "metal")]
            Self::Metal(d) => d.retire_batch(ticket, copy),
        }
    }
}

impl Adapter {
    fn new_queue(device: Device) -> Self {
        Self(Rc::new(Queue {
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            capture: RefCell::default(),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            geometry: super::graphics::GeometryPool::default(),
            device: RefCell::new(device),
            abandoned: RefCell::default(),
        }))
    }

    // A dropped receipt surrenders only its output. Recycle its leases after
    // observing its own fence. Work still owned by a caller is never touched.
    fn reclaim(&self, device: &mut Device) -> Result<()> {
        let mut abandoned = self.0.abandoned.borrow_mut();
        while let Some(ticket) = abandoned.front() {
            if !device.is_complete(ticket)? {
                break;
            }
            device.retire(ticket, false)?;
            abandoned.pop_front();
        }
        Ok(())
    }
    #[cfg_attr(
        feature = "metal",
        allow(
            clippy::unnecessary_wraps,
            reason = "Metal exposes these counters directly. DXGI and Vulkan can lack the optional query."
        )
    )]
    pub(crate) fn memory_usage(&self) -> Option<crate::NativeMemory> {
        match &*self.0.device.borrow() {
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
        match &*self.0.device.borrow() {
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
        match &*self.0.device.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => d.timer(),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => d.timer(),
            #[cfg(feature = "metal")]
            Device::Metal(_) => Ok(super::Timer::default()),
        }
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(in crate::native::runtime) fn counters(
        &self,
        count: u32,
    ) -> Result<Option<super::profile::Counters>> {
        if count == 0 {
            return Ok(None);
        }
        match &*self.0.device.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => d.counters(count).map(Some),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => d.counters(count),
        }
    }
    pub(crate) fn upload_geometry(
        &self,
        vertices: &[u8],
        indices: &[u8],
    ) -> Result<super::graphics::Geometry> {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        return self.pack_geometry(None, vertices, indices);
        #[cfg(feature = "metal")]
        match &*self.0.device.borrow() {
            Device::Metal(device) => device.upload_geometry(vertices, indices),
        }
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(in crate::native) fn upload_fixed_geometry(
        &self,
        vertices: &[u8],
        indices: &[u8],
    ) -> Result<super::graphics::Geometry> {
        self.pack_geometry(Some(&self.0.geometry), vertices, indices)
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    fn pack_geometry(
        &self,
        pool: Option<&super::graphics::GeometryPool>,
        vertices: &[u8],
        indices: &[u8],
    ) -> Result<super::graphics::Geometry> {
        match &*self.0.device.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => {
                super::graphics::Geometry::packed(d.as_ref(), pool, vertices, indices)
            }
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => {
                super::graphics::Geometry::packed(d.as_ref(), pool, vertices, indices)
            }
        }
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(in crate::native) fn reserve_upload(
        &self,
        cache: &RefCell<super::graphics::UploadCache>,
        vertices: usize,
        indices: usize,
    ) -> Result<(super::graphics::Transfer, bool)> {
        match &*self.0.device.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => {
                super::graphics::Transfer::reserve(d.as_ref(), cache, vertices, indices)
            }
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => {
                super::graphics::Transfer::reserve(d.as_ref(), cache, vertices, indices)
            }
        }
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(in crate::native) fn finish_upload(
        &self,
        cache: &Rc<RefCell<super::graphics::UploadCache>>,
        upload: super::graphics::Filled,
    ) -> Result<super::graphics::Geometry> {
        match &*self.0.device.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => upload.finish(d.as_ref(), cache),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => upload.finish(d.as_ref(), cache),
        }
    }

    /// The index layout of a shared page can change while the vertex stream
    /// survives. Give each its own lifetime even on combined-buffer backends.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(in crate::native) fn upload_page_geometry(
        &self,
        vertices: &[u8],
        indices: &[u8],
        streams: Option<&[super::graphics::GeometryPool; 2]>,
    ) -> Result<super::graphics::Geometry> {
        match &*self.0.device.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => {
                super::graphics::Geometry::split(d.as_ref(), vertices, indices, streams)
            }
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => {
                super::graphics::Geometry::split(d.as_ref(), vertices, indices, streams)
            }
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
        match &*self.0.device.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => source.reindex(d.as_ref(), indices),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => source.reindex(d.as_ref(), indices),
        }
    }
    pub(crate) fn supports_samples(&self, samples: u32) -> bool {
        match &*self.0.device.borrow() {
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
        match &*self.0.device.borrow() {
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
        match &*self.0.device.borrow() {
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
        match &*self.0.device.borrow() {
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
        Ok(Self::new_queue(Device::Vulkan(Box::new(
            super::vulkan::Vulkan::from_imported(descriptor, enabled)?,
        ))))
    }

    #[cfg(feature = "vulkan")]
    pub(in crate::native) fn ngx_extensions(&self) -> bool {
        let Device::Vulkan(device) = &*self.0.device.borrow();
        device.enabled.ngx
    }
    #[cfg(feature = "vulkan")]
    pub(in crate::native) fn nrc_extensions(&self) -> bool {
        let Device::Vulkan(device) = &*self.0.device.borrow();
        device.enabled.nrc
    }
    #[cfg(feature = "dx12")]
    pub fn from_dx12(descriptor: crate::native::interop::dx12::ContextDescriptor) -> Result<Self> {
        Ok(Self::new_queue(Device::Dx12(Box::new(
            super::dx12::Dx12::from_imported(descriptor)?,
        ))))
    }

    pub fn same_device(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
    pub fn allocate_buffer(&self, size: usize) -> Result<super::buffer::Allocation> {
        match &*self.0.device.borrow() {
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
        match &*self.0.device.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => Some(d.reconstruction_device()),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => Some(d.reconstruction_device()),
            #[cfg(feature = "metal")]
            Device::Metal(_) => None,
        }
    }
    pub(in crate::native) fn denoiser_io(&self) -> bool {
        match &*self.0.device.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(_) => true,
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => d.enabled.denoiser_io,
            #[cfg(feature = "metal")]
            Device::Metal(_) => false,
        }
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(in crate::native) fn raster_primitive_id(&self) -> bool {
        match &*self.0.device.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(_) => true,
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => d.enabled.primitive_id,
        }
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(in crate::native) fn opacity_micromaps(&self) -> bool {
        match &*self.0.device.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => d.opacity_micromaps(),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => d.enabled.opacity_micromaps,
        }
    }
    pub(in crate::native) fn ray_queries(&self) -> bool {
        match &*self.0.device.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => d.ray_queries(),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => d.ray_queries(),
            #[cfg(feature = "metal")]
            Device::Metal(_) => false,
        }
    }
    pub(in crate::native) fn mega_geometry(&self) -> bool {
        match &*self.0.device.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => d.mega_geometry(),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => d.enabled.clusters.is_some(),
            #[cfg(feature = "metal")]
            Device::Metal(_) => false,
        }
    }
    pub(in crate::native) fn partition_limit(&self) -> u32 {
        match &*self.0.device.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => d.partition_limit(),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => d.enabled.partition_limit,
            #[cfg(feature = "metal")]
            Device::Metal(_) => 0,
        }
    }
    pub(in crate::native) fn acceleration(
        &self,
        data: &super::ray::Build,
    ) -> Result<super::ray::Acceleration> {
        let meshes = data.meshes.len();
        if data
            .reuse
            .as_ref()
            .is_some_and(|a| !a.adapter.same_device(self) || !a.built.get())
        {
            return Err("invalid ray geometry reuse".into());
        }
        if !self.ray_queries()
            || meshes == 0
            || data.count == 0
            || data.count > 0x100_0000
            || data.instances.windows(2).any(|p| p[0].index >= p[1].index)
            || ((data.instances.len() != data.count || data.refit)
                && data.reuse.as_ref().is_none_or(|a| a.count != data.count))
            || data.meshes.iter().any(|m| {
                m.vertices == 0
                    || m.indices == 0
                    || !m.indices.is_multiple_of(3)
                    || m.previous
                        .is_some_and(|i| data.reuse.as_ref().is_none_or(|a| i >= a.meshes))
            })
            || data
                .instances
                .iter()
                .any(|p| p.index >= data.count || p.mesh >= meshes)
        {
            return Err("unsupported device or invalid ray geometry".into());
        }
        let native = match &*self.0.device.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => d.acceleration(data)?,
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => d.acceleration(data)?,
            #[cfg(feature = "metal")]
            Device::Metal(_) => return Err("inline ray queries unavailable".into()),
        };
        let regroup = data.partition.as_ref().is_some_and(|g| !g.updating(data));
        let mut assignment = data
            .reuse
            .as_ref()
            .filter(|v| data.partition.is_some() && v.count == data.count)
            .and_then(|v| v.assignment.clone());
        if regroup && assignment.is_none() {
            let buf = super::buffer::Buffer::new(self, data.count * 4)?;
            buf.state.initialized.set(true);
            assignment = Some(buf);
        }
        Ok(super::ray::Acceleration {
            groups: data.groups.clone(),
            assignment,
            regroup,
            native: Rc::new(native),
            partition: data.partition.clone(),
            meshes,
            count: data.count,
            built: Rc::default(),
            adapter: self.clone(),
        })
    }
    #[cfg(feature = "vulkan")]
    pub fn import_vulkan_texture(
        &self,
        descriptor: crate::native::interop::vulkan::TextureDescriptor,
    ) -> Result<super::texture::Allocation> {
        match &*self.0.device.borrow() {
            Device::Vulkan(device) => device.import_texture(descriptor),
            #[cfg(feature = "dx12")]
            _ => Err("Vulkan image requires a Vulkan context".into()),
        }
    }
    pub fn supports_blocks(&self, format: crate::scene3d::pbr::BlockFormat) -> bool {
        match &*self.0.device.borrow() {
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
        match &*self.0.device.borrow() {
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
        Ok(Self::new_queue(device))
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(in crate::native) fn supports_local_ray_generation(&self, dims: [u32; 2]) -> bool {
        match &*self.0.device.borrow() {
            #[cfg(feature = "vulkan")]
            Device::Vulkan(device) => device.supports_local_ray_generation(dims),
            #[cfg(feature = "dx12")]
            Device::Dx12(device) => device.supports_local_ray_generation(dims),
            #[cfg(feature = "metal")]
            Device::Metal(_) => false,
        }
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(in crate::native) fn supports_hit_execution(&self) -> bool {
        match &*self.0.device.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(device) => {
                device.reorders_threads() && super::program_shader::dxc::has_hit_compiler()
            }
            #[cfg(feature = "vulkan")]
            Device::Vulkan(device) => device.enabled.hit_execution,
            #[cfg(feature = "metal")]
            Device::Metal(_) => false,
        }
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(in crate::native) fn supports_ray_reordering(&self) -> bool {
        match &*self.0.device.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(device) => device.reorders_threads(),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(_) => false,
            #[cfg(feature = "metal")]
            Device::Metal(_) => false,
        }
    }
    #[cfg(feature = "vulkan")]
    pub(in crate::native) fn supports_shader_objects(&self) -> bool {
        matches!(&*self.0.device.borrow(), Device::Vulkan(device) if device.enabled.shader_objects)
    }
    pub(in crate::native) fn streaming_geometry_slots(&self) -> u32 {
        match &*self.0.device.borrow() {
            #[cfg(feature = "vulkan")]
            Device::Vulkan(device) => device.streaming_geometry_slots(),
            #[cfg(feature = "dx12")]
            Device::Dx12(_) => 0,
            #[cfg(feature = "metal")]
            Device::Metal(_) => 0,
        }
    }

    pub fn limits(&self) -> super::renderer::recording::Limits {
        match &*self.0.device.borrow() {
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
        let mut device = self.0.device.borrow_mut();
        self.reclaim(&mut device)
            .map_err(SubmitError::Unconfirmed)?;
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
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                if let Some(capture) = self.0.capture.borrow_mut().as_mut() {
                    capture.observe(batch);
                }
                Receipt {
                    claimed: Cell::new(false),
                    timer: batch.timer.get().cloned(),
                    #[cfg(any(feature = "dx12", feature = "vulkan"))]
                    profile: batch.profile.get().cloned(),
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
        let mut device = self.0.device.borrow_mut();
        receipt.claimed.set(true);
        let outputs = device.retire(&receipt.ticket, true)?;
        self.reclaim(&mut device)?;
        Ok(outputs)
    }
    pub fn pending_count(&self) -> usize {
        match &*self.0.device.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(device) => device.pending_count(),
            #[cfg(feature = "metal")]
            Device::Metal(device) => device.pending_count(),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(device) => device.pending_count(),
        }
    }
    pub fn assert_valid(&self) -> Result<()> {
        match &*self.0.device.borrow() {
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
            match &*host.adapter.0.device.borrow() {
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
        match &*self.0.device.borrow() {
            Device::Dx12(device) => device.import_descriptor().device,
        }
    }
}

#[cfg(all(test, feature = "vulkan"))]
impl Adapter {
    pub(crate) fn vulkan_descriptor_for_test(
        host: &crate::NativeContext,
    ) -> crate::native::interop::vulkan::ContextDescriptor {
        match &*host.adapter.0.device.borrow() {
            Device::Vulkan(device) => device.import_descriptor(Rc::new(host.clone())),
        }
    }
}

#[cfg(all(test, feature = "dx12"))]
impl Adapter {
    pub(crate) fn inject_dx12_signal_failure_for_test(&self) {
        match &mut *self.0.device.borrow_mut() {
            Device::Dx12(device) => device.inject_signal_failure_for_test(),
        }
    }
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
impl crate::NativeContext {
    /// Observe allocations created after this call. Device-local allocation
    /// requirements and process residency are different measurements.
    #[must_use]
    pub fn track_allocations(&self) -> crate::NativeAllocationTracker {
        let key = match &*self.adapter.0.device.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => d.allocation_key(),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => d.allocation_key(),
        };
        crate::NativeAllocationTracker::new(self.adapter.clone(), key)
    }
}
