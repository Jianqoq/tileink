use super::{BackendUnavailable, BackendUnavailableReason, NativeBackend};
use std::{error::Error, fmt};

/// Device creation policy. An explicit physical identity never selects a different GPU.
#[derive(Clone, Debug, Default)]
pub struct NativeContextOptions {
    /// Windows LUID or Metal registry ID as sixteen lowercase hexadecimal digits;
    /// None selects a GPU. An explicit identity never falls back to another device.
    pub physical_adapter: Option<String>,
    /// Require API validation. DX12's process-wide layer must already be enabled
    /// by the host or `NativeContext::enable_dx12_validation` before device creation.
    pub validation: bool,
}

#[derive(Debug)]
pub enum NativeError {
    Unavailable(BackendUnavailable),
    Initialization(Box<dyn Error>),
    Recording(Box<dyn Error>),
    SubmissionRejected(Box<dyn Error>),
    SubmissionUnconfirmed(Box<dyn Error>),
    Completion(Box<dyn Error>),
    Readback(Box<dyn Error>),
    Validation(Box<dyn Error>),
}

impl fmt::Display for NativeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (stage, error): (&str, &dyn Error) = match self {
            Self::Unavailable(error) => return fmt::Display::fmt(error, f),
            Self::Initialization(error) => ("initialization", error.as_ref()),
            Self::Recording(error) => ("recording", error.as_ref()),
            Self::SubmissionRejected(error) => ("rejected submission", error.as_ref()),
            Self::SubmissionUnconfirmed(error) => ("unconfirmed submission", error.as_ref()),
            Self::Readback(error) => ("readback", error.as_ref()),
            Self::Completion(error) => ("completion", error.as_ref()),
            Self::Validation(error) => ("validation", error.as_ref()),
        };
        write!(f, "native {stage}: {error}")
    }
}

impl Error for NativeError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(match self {
            Self::Unavailable(error) => error,
            Self::Initialization(error)
            | Self::Recording(error)
            | Self::SubmissionRejected(error)
            | Self::SubmissionUnconfirmed(error)
            | Self::Completion(error)
            | Self::Readback(error)
            | Self::Validation(error) => error.as_ref(),
        })
    }
}

/// Controls optional per-submission timestamps for one family of context handles.
/// See [`NativeContext::gpu_timing_control`].
#[cfg(tileink_native_runtime)]
#[derive(Clone, Debug)]
pub struct NativeGpuTiming(std::rc::Rc<std::cell::Cell<bool>>);

#[cfg(tileink_native_runtime)]
impl NativeGpuTiming {
    /// Change timing for subsequent submissions. Outstanding tickets keep their
    /// original timestamps. Explicit pass profiling and internal clocks are independent.
    pub fn set_enabled(&self, enabled: bool) {
        self.0.set(enabled);
    }
}

/// A shared native device and serialized queue owner. Clones preserve logical device identity.
#[derive(Clone)]
pub struct NativeContext {
    backend: NativeBackend,
    #[cfg(tileink_native_runtime)]
    timing: Option<NativeGpuTiming>,
    #[cfg(all(tileink_native_runtime, any(feature = "dx12", feature = "vulkan")))]
    pub(super) profile: bool,
    #[cfg(tileink_native_runtime)]
    // Cached Vulkan handles must release before the device. Queue receipts
    // retain any in-flight pipeline independently through their pass leases.
    pub(super) pipelines: std::rc::Rc<super::runtime::graphics::Pipelines>,
    #[cfg(tileink_native_runtime)]
    pub(super) fsr: std::rc::Rc<std::cell::OnceCell<bool>>,
    pub(super) ray_ngx: std::rc::Rc<
        std::cell::OnceCell<Option<std::rc::Rc<super::runtime::reconstruction::ray_sdk::Runtime>>>,
    >,
    #[cfg(tileink_native_runtime)]
    pub(super) ngx: std::rc::Rc<
        std::cell::OnceCell<Option<std::rc::Rc<super::runtime::reconstruction::Runtime>>>,
    >,
    #[cfg(tileink_native_runtime)]
    pub(super) adapter: super::runtime::adapter::Adapter,
    #[cfg(all(tileink_native_runtime, any(feature = "dx12", feature = "vulkan")))]
    pub(super) geometry_pool: std::rc::Rc<super::scene3d::pbr::virtual_geometry::streamed::Pool>,
    #[cfg(all(tileink_native_runtime, any(feature = "dx12", feature = "vulkan")))]
    pub(super) mega_geometry: std::rc::Rc<super::scene3d::mega::State>,
}

/// A driver sample for the process on the current adapter.
///
/// DXGI and Vulkan
/// report local heaps, Metal reports allocated resources and its recommended
/// working set. Values include other users of the device within this process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeMemory {
    pub used_bytes: u64,
    /// A changing driver estimate. Usage can exceed this value.
    pub budget_bytes: u64,
}

/// Limits for the active queue and the RGBA8 rendering paths.
#[derive(Debug, Clone, Copy)]
pub struct NativeCapabilities {
    pub max_texture_dimension: u32,
    pub max_array_layers: u32,
    pub max_canvas_textures: u32,
    pub max_dispatch_dimension: u32,
    pub graphics_3d: bool,
    pub gpu_timestamps: bool,
}

#[cfg_attr(
    not(tileink_native_runtime),
    allow(
        clippy::missing_const_for_fn,
        reason = "Unavailable-backend stubs retain the runtime API; native implementations are checked on Windows/macOS"
    )
)]
impl NativeContext {
    /// Whether persistent resources and submissions can be shared without
    /// import. Two independent devices on one adapter are not interchangeable.
    #[cfg(tileink_native_runtime)]
    #[must_use]
    pub fn shares_device(&self, other: &Self) -> bool {
        self.adapter.same_device(&other.adapter)
    }

    #[cfg(tileink_native_runtime)]
    #[must_use]
    pub fn capabilities(&self) -> NativeCapabilities {
        let limits = self.adapter.limits();
        let (graphics_3d, gpu_timestamps) = self.adapter.features();
        NativeCapabilities {
            max_texture_dimension: limits.image_dimension,
            max_array_layers: limits.atlas_pages,
            max_canvas_textures: limits.texture_table_len,
            max_dispatch_dimension: limits.dispatch_dimension,
            graphics_3d,
            gpu_timestamps,
        }
    }

    /// Sample memory without waiting on the queue. Returns `None` if the driver
    /// cannot report usage. Sample outside timed regions to avoid skewing CPU
    /// results. Short-lived peaks between observations can be missed.
    #[cfg(tileink_native_runtime)]
    #[must_use]
    pub fn memory_usage(&self) -> Option<NativeMemory> {
        self.adapter.memory_usage()
    }

    /// Enable per-submission GPU timestamps for this handle and future clones.
    /// # Errors
    /// Returns an error when the selected queue cannot measure GPU time.
    #[cfg(tileink_native_runtime)]
    pub fn set_gpu_timing(&mut self, enabled: bool) -> Result<(), NativeError> {
        if enabled && !self.capabilities().gpu_timestamps {
            return Err(NativeError::Initialization(
                "GPU timestamps unavailable".into(),
            ));
        }
        self.timing =
            enabled.then(|| NativeGpuTiming(std::rc::Rc::new(std::cell::Cell::new(true))));
        Ok(())
    }

    /// Start an independently switchable timestamp group, initially disabled.
    ///
    /// Call before constructing renderers and textures. They inherit this handle's
    /// control, as do future clones. Older clones (e.g. a presentation context)
    /// keep their own timing policy. Calling [`Self::set_gpu_timing`] detaches
    /// only that handle and its future clones from the group.
    ///
    /// # Errors
    /// Returns an error if the queue has no GPU timestamps.
    #[cfg(tileink_native_runtime)]
    pub fn gpu_timing_control(&mut self) -> Result<NativeGpuTiming, NativeError> {
        if !self.capabilities().gpu_timestamps {
            return Err(NativeError::Initialization(
                "GPU timestamps unavailable".into(),
            ));
        }
        let timing = NativeGpuTiming(std::rc::Rc::default());
        self.timing = Some(timing.clone());
        Ok(timing)
    }
    #[cfg(all(tileink_native_runtime, any(feature = "dx12", feature = "vulkan")))]
    /// Enable per-command diagnostics on this handle and future clones.
    /// Adds timestamp queries even when submission timing is off. Use only
    /// for diagnosis because these markers can reduce GPU overlap.
    /// # Errors
    /// Requires a queue with timestamp support.
    pub fn set_pass_profiling(&mut self, enabled: bool) -> Result<(), NativeError> {
        if enabled && !self.capabilities().gpu_timestamps {
            return Err(NativeError::Initialization(
                "GPU timestamps unavailable".into(),
            ));
        }
        self.profile = enabled;
        Ok(())
    }
    #[cfg(tileink_native_runtime)]
    pub(super) fn from_adapter(
        backend: NativeBackend,
        adapter: super::runtime::adapter::Adapter,
    ) -> Self {
        Self {
            backend,
            adapter,
            pipelines: std::rc::Rc::default(),
            fsr: std::rc::Rc::default(),
            ray_ngx: std::rc::Rc::default(),
            ngx: std::rc::Rc::default(),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            geometry_pool: std::rc::Rc::default(),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            mega_geometry: std::rc::Rc::default(),
            timing: None,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            profile: false,
        }
    }

    #[cfg(tileink_native_runtime)]
    pub(super) fn submit_compute(
        &self,
        batch: &super::runtime::compute::ComputeBatch,
    ) -> Result<super::NativeSubmission, NativeError> {
        use crate::native::runtime::adapter::SubmitError;
        let timed =
            self.timing.as_ref().is_some_and(|timer| timer.0.get()) || batch.clock_output.is_some();
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let timed = timed || self.profile;
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if self.profile {
            let profile = super::runtime::profile::Capture::new(&self.adapter, batch)
                .map_err(NativeError::Recording)?;
            batch
                .profile
                .set(std::rc::Rc::new(profile))
                .map_err(|_| NativeError::Recording("profiled batch already submitted".into()))?;
        }
        if timed {
            let timer = self.adapter.timer().map_err(NativeError::Recording)?;
            batch
                .timer
                .set(std::rc::Rc::new(timer))
                .map_err(|_| NativeError::Recording("timed batch already submitted".into()))?;
        }
        self.adapter
            .submit_compute(batch)
            .map(|receipt| super::NativeSubmission::new(self.backend(), receipt).profiled(batch))
            .map_err(|error| match error {
                SubmitError::Rejected(error) => NativeError::SubmissionRejected(error),
                SubmitError::Unconfirmed(error) => NativeError::SubmissionUnconfirmed(error),
            })
    }
    #[cfg(tileink_native_runtime)]
    pub(crate) fn create_texture_kind(
        &self,
        size: [u32; 2],
        layers: u32,
        array: bool,
    ) -> Result<super::NativeTexture, NativeError> {
        self.create_texture_format(size, layers, array, crate::ShaderTextureFormat::Rgba8Unorm)
    }
    #[cfg(tileink_native_runtime)]
    pub(crate) fn create_texture_format(
        &self,
        size: [u32; 2],
        layers: u32,
        array: bool,
        format: crate::ShaderTextureFormat,
    ) -> Result<super::NativeTexture, NativeError> {
        self.allocate_image(size, layers, array, format, None)
    }

    #[cfg(tileink_native_runtime)]
    pub(super) fn allocate_image(
        &self,
        size: [u32; 2],
        layers: u32,
        array: bool,
        format: crate::ShaderTextureFormat,
        blocks: Option<crate::scene3d::pbr::BlockFormat>,
    ) -> Result<super::NativeTexture, NativeError> {
        let [width, height] = size;
        if layers == 0
            || layers > self.adapter.limits().atlas_pages
            || (!array && layers != 1)
            || (width as usize)
                .checked_mul(height as usize)
                .and_then(|n| n.checked_mul(layers as usize))
                .and_then(|n| n.checked_mul(format.bytes_per_pixel()))
                .is_none()
        {
            return Err(NativeError::Recording(
                "invalid native texture layers or byte extent".into(),
            ));
        }
        super::renderer::validate_size((width, height), self.adapter.limits().image_dimension)?;
        Ok(super::NativeTexture {
            state: std::rc::Rc::new(super::runtime::texture::State {
                blocks,
                allocation: self
                    .adapter
                    .allocate_texture([width, height], layers, array, format, blocks)
                    .map_err(NativeError::Initialization)?,
                initialized: std::cell::Cell::new(false),
                content_version: std::cell::Cell::new(0),
            }),
            context: self.clone(),
            size: [width, height],
            format,
            layers,
            array,
        })
    }

    /// Allocate a persistent RGBA8 target. Its first submitted use clears it on
    /// the GPU; subsequent submissions preserve untouched pixels without upload.
    ///
    /// # Errors
    /// Returns an error for an unavailable backend, invalid/device-exceeding dimensions, or native allocation failure.
    pub fn create_texture(
        &self,
        width: u32,
        height: u32,
    ) -> Result<super::NativeTexture, NativeError> {
        #[cfg(tileink_native_runtime)]
        {
            self.create_texture_kind([width, height], 1, false)
        }
        #[cfg(not(tileink_native_runtime))]
        {
            let _ = (width, height);
            Err(NativeError::Unavailable(self.backend.unavailable()))
        }
    }
    /// Enable the process-wide DX12 layer before creating devices. Repeated calls
    /// after a successful call are no-ops; late Tileink-owned creation is rejected.
    ///
    /// # Safety
    /// Before the first successful call, no DX12 device created outside Tileink may
    /// exist, and external device creation must not run concurrently with this call.
    ///
    /// # Errors
    /// Returns an error if DX12 is unavailable, validation cannot be enabled, or a Tileink device was already created.
    #[allow(
        clippy::missing_const_for_fn,
        reason = "The Windows implementation enables driver validation through runtime API calls"
    )]
    pub unsafe fn enable_dx12_validation() -> Result<(), NativeError> {
        #[cfg(all(target_os = "windows", feature = "dx12"))]
        {
            // SAFETY: The caller guarantees validation is enabled before external device creation; this forwards that contract.
            unsafe { super::runtime::enable_dx12_validation().map_err(NativeError::Initialization) }
        }
        #[cfg(not(all(target_os = "windows", feature = "dx12")))]
        {
            Err(NativeError::Unavailable(NativeBackend::Dx12.unavailable()))
        }
    }
    ///
    /// # Errors
    /// Returns an error if the backend/adapter is unavailable, device creation or required validation fails, or device limits do not support the renderer.
    pub fn new(
        backend: NativeBackend,
        options: &NativeContextOptions,
    ) -> Result<Self, NativeError> {
        let unavailable = backend.unavailable();
        if unavailable.reason != BackendUnavailableReason::AdapterNotImplemented {
            return Err(NativeError::Unavailable(unavailable));
        }
        #[cfg(tileink_native_runtime)]
        {
            let adapter = super::runtime::adapter::Adapter::with_options(backend, options)
                .map_err(NativeError::Initialization)?;
            validate_texture_table_capacity(adapter.limits().texture_table_len)?;
            Ok(Self::from_adapter(backend, adapter))
        }
        #[cfg(not(tileink_native_runtime))]
        {
            let _ = options;
            Err(NativeError::Unavailable(unavailable))
        }
    }

    #[must_use]
    pub const fn backend(&self) -> NativeBackend {
        self.backend
    }

    /// Check enabled native validation after completion. All DX12 warnings and errors fail.
    ///
    /// # Errors
    /// Returns an error for unavailable backends or messages reported by enabled native API validation.
    pub fn check_validation(&self) -> Result<(), NativeError> {
        #[cfg(tileink_native_runtime)]
        {
            self.adapter.assert_valid().map_err(NativeError::Validation)
        }
        #[cfg(not(tileink_native_runtime))]
        {
            Err(NativeError::Unavailable(self.backend.unavailable()))
        }
    }
}

#[cfg(any(test, tileink_native_runtime))]
fn validate_texture_table_capacity(capacity: u32) -> Result<(), NativeError> {
    let required = crate::shared::gpu_constants::NATIVE_TEXTURE_TABLE_CAPACITY;
    if capacity < required {
        return Err(NativeError::Initialization(
            format!(
                "native renderer requires a non-uniform sampled-image table with {required} entries"
            )
            .into(),
        ));
    }
    Ok(())
}

impl fmt::Debug for NativeContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NativeContext")
            .field("backend", &self.backend)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incomplete_texture_table_support_is_rejected_before_a_renderer_exists() {
        let required = crate::shared::gpu_constants::NATIVE_TEXTURE_TABLE_CAPACITY;
        assert!(validate_texture_table_capacity(0).is_err());
        assert!(validate_texture_table_capacity(required - 1).is_err());
        assert!(validate_texture_table_capacity(required).is_ok());
    }
}
