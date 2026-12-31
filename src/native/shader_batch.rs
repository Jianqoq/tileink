//! Public zero-copy native invocations for the same pipeline interface as filters.
use super::runtime::compute::{ComputeBatch, ResourceId, SamplerFilter, SurfacePool};
use super::{NativeContext, NativeError, NativeSubmission, NativeTexture};
use crate::{ShaderPipeline, ShaderSampler};
use std::{cell::RefCell, rc::Rc};

/// Opaque batch-owned GPU resource. Foreign-batch handles are rejected at record
/// time; command submissions retain allocations until completion.
#[derive(Clone, Copy, Debug)]
pub struct NativeShaderResource(pub(crate) ResourceId);

/// Explicit native resource invocation.
///
/// Use External descriptors with these
/// handles for buffers, arbitrary uniforms, arrays and descriptor tables. Canvas
/// filters instead resolve Input/Output/Config automatically. Both use exactly
/// the same `ShaderPipeline` descriptors, validator and pass executor.
pub struct NativeShaderBatch {
    pub(super) context: NativeContext,
    pub(crate) batch: ComputeBatch,
}
impl NativeShaderBatch {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(crate) fn profile_group(&mut self, name: &'static str) {
        if self.context.profile {
            self.batch.begin_profile_group(name);
        }
    }
    pub(crate) fn prewarm(&mut self, pipeline: &ShaderPipeline, partitioned: bool) {
        super::runtime::program_shader::pipeline::prewarm(&mut self.batch, pipeline, partitioned);
    }
    #[must_use]
    pub fn new(context: &NativeContext) -> Self {
        Self {
            context: context.clone(),
            batch: ComputeBatch::with_surfaces(Rc::new(RefCell::new(SurfacePool::new(context)))),
        }
    }
    ///
    /// # Errors
    /// Returns an error if the buffer byte extent is invalid or exceeds native addressing limits.
    pub fn buffer(&mut self, bytes: Vec<u8>) -> Result<NativeShaderResource, NativeError> {
        self.batch
            .buffer(bytes)
            .map(NativeShaderResource)
            .map_err(NativeError::Recording)
    }
    ///
    /// # Errors
    /// Returns an error if the dimensions or RGBA8 byte count are invalid.
    pub fn texture_rgba8(
        &mut self,
        size: [u32; 2],
        bytes: Vec<u8>,
    ) -> Result<NativeShaderResource, NativeError> {
        self.batch
            .texture_rgba8(size, bytes)
            .map(NativeShaderResource)
            .map_err(NativeError::Recording)
    }
    ///
    /// # Errors
    /// Returns an error if the dimensions, layer count, or RGBA8 byte count are invalid.
    pub fn texture_array_rgba8(
        &mut self,
        size: [u32; 3],
        bytes: Vec<u8>,
    ) -> Result<NativeShaderResource, NativeError> {
        self.batch
            .texture_array_rgba8(size, bytes)
            .map(NativeShaderResource)
            .map_err(NativeError::Recording)
    }
    /// Import a persistent image without uploading or copying its pixels.
    ///
    /// # Errors
    /// Returns an error if the texture belongs to another device or its import contract is invalid.
    pub fn import_texture(
        &mut self,
        texture: &NativeTexture,
    ) -> Result<NativeShaderResource, NativeError> {
        if !self.context.adapter.same_device(&texture.context.adapter) {
            return Err(NativeError::Recording(
                "shader texture belongs to another device".into(),
            ));
        }
        self.batch
            .import_texture(texture)
            .map(NativeShaderResource)
            .map_err(NativeError::Recording)
    }
    /// Internal full-extent writes may initialize a private HDR attachment
    /// without an RGBA8 clear. Callers must overwrite every readable texel.
    pub(crate) fn overwrite_texture(
        &mut self,
        texture: &NativeTexture,
    ) -> Result<NativeShaderResource, NativeError> {
        if !self.context.adapter.same_device(&texture.context.adapter) {
            return Err(NativeError::Recording(
                "shader texture belongs to another device".into(),
            ));
        }
        self.batch
            .import_texture_inner(texture, false)
            .map(NativeShaderResource)
            .map_err(NativeError::Recording)
    }
    ///
    /// # Errors
    /// Returns an error for invalid/foreign handles, incompatible texture kinds, or an unsupported table length.
    pub fn texture_table(
        &mut self,
        images: &[NativeShaderResource],
    ) -> Result<NativeShaderResource, NativeError> {
        self.batch
            .texture_table(&images.iter().map(|r| r.0).collect::<Vec<_>>())
            .map(NativeShaderResource)
            .map_err(NativeError::Recording)
    }
    /// Record an immutable descriptor. Native allocation errors are returned by submit.
    pub fn sampler(&mut self, filter: ShaderSampler) -> NativeShaderResource {
        NativeShaderResource(self.batch.sampler(match filter {
            ShaderSampler::Nearest => SamplerFilter::Nearest,
            ShaderSampler::Linear => SamplerFilter::Linear,
        }))
    }
    /// Record explicit compute dispatches with external resources and optional
    /// fixed-size scratch textures. Scratch is local to this invocation and must
    /// be initialized by a shader before reading it.
    ///
    /// # Errors
    /// Returns an error for missing/foreign resources, binding/type mismatches, invalid extents, or uninitialized reads.
    pub fn record(
        &mut self,
        pipeline: &ShaderPipeline,
        resources: &[NativeShaderResource],
    ) -> Result<(), NativeError> {
        super::runtime::program_shader::pipeline::record_bindings(
            &mut self.batch,
            pipeline,
            &resources.iter().map(|r| r.0).collect::<Vec<_>>(),
        )
        .map_err(NativeError::Recording)
    }
    /// Private full-overwrite sky resources are independent of the atlas.
    /// Other shader batches must keep the normal submission order.
    pub(in crate::native) fn submit_sky(
        mut self,
        after_ocean: bool,
    ) -> Result<(NativeSubmission, bool), NativeError> {
        self.batch.overlap.after_ocean = after_ocean;
        let work = self.context.submit_compute(&self.batch)?;
        Ok((work, self.batch.overlap.submitted.get()))
    }
    /// Submit ordered passes without CPU waits or readbacks between passes.
    ///
    /// # Errors
    /// Returns an error if native allocation, encoding, or queue submission fails; unconfirmed submissions are reported separately.
    pub fn submit(self) -> Result<NativeSubmission, NativeError> {
        self.context.submit_compute(&self.batch)
    }
}
