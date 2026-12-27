//! Opt-in application shader capture and background compilation for one queue.
use super::super::warmup::{Capture, Manifest};
use super::{Device, Result};
use crate::{NativeContext, NativeError};

impl NativeContext {
    /// Choose a persistent directory for the application's runtime shaders and
    /// driver pipelines. Call once before creating devices. The setting is shared
    /// by all contexts and background compilation workers in this linked runtime.
    /// The two `TILEINK_NATIVE_*_CACHE_DIR` overrides take precedence individually.
    /// Use a trusted, user-writable local directory independent of scene assets.
    ///
    /// # Errors
    /// The path is relative, a different root has been selected, or a required
    /// subdirectory cannot be created or written.
    pub fn set_runtime_cache_directory(root: &std::path::Path) -> std::io::Result<()> {
        super::super::cache_directory::configure(root)
    }

    /// Collect dynamic compute layouts from successful submissions on this
    /// device, including submissions through context clones. No GPU work is added.
    /// # Errors
    /// A capture is already active on this device.
    pub fn begin_pipeline_capture(&self) -> std::result::Result<(), NativeError> {
        let mut capture = self.adapter.0.capture.borrow_mut();
        if capture.is_some() {
            return Err(NativeError::Recording(
                "pipeline capture already active".into(),
            ));
        }
        *capture = Some(Capture::default());
        Ok(())
    }

    /// Finish capture. The returned bytes contain application shader sources.
    /// Store these as a trusted build artifact per backend and scene variant.
    /// # Errors
    /// No active capture or the manifest could not be encoded.
    pub fn finish_pipeline_capture(&self) -> std::result::Result<Vec<u8>, NativeError> {
        self.adapter
            .0
            .capture
            .take()
            .ok_or_else(|| NativeError::Recording("no active pipeline capture".into()))?
            .encode(&format!("{:?}", self.backend()))
            .map_err(NativeError::Recording)
    }

    /// Start loading a trusted manifest. Returns the number of missing layouts.
    /// Never accept manifests from untrusted assets. They contain executable
    /// shader sources. Compilation overlaps scene setup. The first submission
    /// using pending layouts waits only for those layouts. DX12 validation
    /// joins immediately to isolate debug messages.
    /// # Errors
    /// A worker is active, the manifest is incompatible or thread creation fails.
    pub fn start_pipeline_warmup(&self, bytes: &[u8]) -> std::result::Result<usize, NativeError> {
        self.start_pipeline_warmup_prioritized(bytes, &[])
    }

    /// Schedule matching layout keys or entry names first, in the order
    /// given. Submission demand takes precedence over queued work.
    /// # Errors
    /// Same conditions as `start_pipeline_warmup`. Use trusted input only.
    pub fn start_pipeline_warmup_prioritized(
        &self,
        bytes: &[u8],
        first: &[&str],
    ) -> std::result::Result<usize, NativeError> {
        self.load_kernels(bytes, first)
            .map_err(NativeError::Recording)
    }

    /// Nonblocking. Returns None after publication or if no work is pending.
    #[must_use]
    pub fn pipeline_warmup_progress(&self) -> Option<crate::PipelineWarmupProgress> {
        match &*self.adapter.0.device.borrow() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => d.warmup.progress(),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => d.warmup.progress(),
        }
    }
    fn load_kernels(&self, bytes: &[u8], first: &[&str]) -> Result<usize> {
        let mut plan = Manifest::read(bytes, &format!("{:?}", self.backend()))?;
        plan.first = first.iter().map(|s| (*s).to_owned()).collect();
        plan.compatible(
            self.adapter.ray_queries(),
            self.adapter.partition_limit() != 0,
            self.capabilities().max_canvas_textures != 0,
        )?;
        match &mut *self.adapter.0.device.borrow_mut() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => d.start_warmup(plan),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => d.start_warmup(plan),
        }
    }

    /// Publish completed native pipelines at the loading boundary and return
    /// the number installed now. A repeated call returns zero.
    /// # Errors
    /// Background validation or compilation failed. Layouts already used by earlier submissions remain valid. The remaining set is not partially published.
    pub fn finish_pipeline_warmup(&self) -> std::result::Result<usize, NativeError> {
        match &mut *self.adapter.0.device.borrow_mut() {
            #[cfg(feature = "dx12")]
            Device::Dx12(d) => d.finish_warmup(),
            #[cfg(feature = "vulkan")]
            Device::Vulkan(d) => d.finish_warmup(),
        }
        .map_err(NativeError::Recording)
    }
}
