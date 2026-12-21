//! Producer-neutral handoff from a native compute batch to an animated mesh.
use super::{
    NativeError, NativeShaderBatch, NativeShaderResource, NativeSubmission, Stream, invalid,
};
use glam::Vec3;

/// One compact pose destination and its conservative local-space bounds.
pub struct GpuOutput<'a> {
    pub stream: &'a Stream,
    pub bounds: [[f32; 3]; 2],
}

/// Write a group of GPU-generated poses without a CPU readback or a second upload.
///
/// Use streams from [`Stream::from_evaluated_vertices`]. The callback receives
/// one writable `RGBA32Float` texture per output, in the same order. Each row
/// contains 256 vertices. At column `2 * (index % 256)` write `(position, 1)`
/// and `(normal, 0)` in adjacent texels. Write the entire image including
/// padding. Positions and nonzero normals must be finite and stay in bind
/// vertex order. UVs and indices stay on the mesh. Record all passes here
/// and submit draws afterwards on the same context. The renderer tracks the
/// previous pose for motion vectors.
///
/// # Errors
/// Rejects missing writers, empty or duplicate outputs, mismatched contexts,
/// non-compact streams and invalid bounds. Host-tracked adaptive geometry
/// requires evaluated host samples and cannot be written by this function.
pub fn evaluate_gpu(
    outputs: &[GpuOutput<'_>],
    record: impl FnOnce(&mut NativeShaderBatch, &[NativeShaderResource]) -> Result<(), NativeError>,
) -> Result<NativeSubmission, NativeError> {
    submit(outputs, false, |batch, targets| {
        let images: Vec<_> = targets.iter().map(|t| t.resource()).collect();
        record(batch, &images)
    })
}

/// Storage offered for this frame. Every destination covers a whole compact
/// stream, including the last row padded to a multiple of 256 vertices.
#[derive(Clone, Copy, Debug)]
pub enum GpuDestination {
    /// Adjacent position and normal texels in the layout of [`evaluate_gpu`].
    Atlas(NativeShaderResource),
    /// A writable byte-address buffer. Store the same two float4 values at
    /// byte offsets `index * 32` and `index * 32 + 16` in bind vertex order.
    Vertices(NativeShaderResource),
}

impl GpuDestination {
    const fn resource(self) -> NativeShaderResource {
        match self {
            Self::Atlas(r) | Self::Vertices(r) => r,
        }
    }
}

/// Like [`evaluate_gpu`], with a producer that can also write native ray
/// vertices directly.
///
/// Match the destination on every invocation and for
/// every output. Do not retain a handle between batches. Raster consumers
/// and CPU snapshots remain valid for both layouts.
///
/// # Errors
/// Same validation as [`evaluate_gpu`]. An incompatible shader binding or
/// missing writer rejects the entire batch before publishing any pose.
pub fn evaluate_gpu_resident(
    outputs: &[GpuOutput<'_>],
    record: impl FnOnce(&mut NativeShaderBatch, &[GpuDestination]) -> Result<(), NativeError>,
) -> Result<NativeSubmission, NativeError> {
    submit(outputs, true, record)
}

fn submit(
    outputs: &[GpuOutput<'_>],
    resident: bool,
    record: impl FnOnce(&mut NativeShaderBatch, &[GpuDestination]) -> Result<(), NativeError>,
) -> Result<NativeSubmission, NativeError> {
    let mut writes = Vec::with_capacity(outputs.len());
    let first = outputs
        .first()
        .ok_or_else(|| invalid("empty GPU pose batch"))?;
    let ctx = &first.stream.context;
    let mut batch = NativeShaderBatch::new(ctx);
    let mut destinations = Vec::with_capacity(outputs.len());
    let mut streams = std::collections::HashSet::with_capacity(outputs.len());
    for output in outputs {
        let s = output.stream;
        let [a, b] = output.bounds.map(Vec3::from);
        if !a.is_finite() || !b.is_finite() || a.cmpgt(b).any() {
            return Err(invalid("invalid GPU pose bounds"));
        }
        if !ctx.shares_device(&s.context)
            || s.storage.size[0] != super::EVALUATED_WIDTH
            || !streams.insert(std::ptr::from_ref(s))
        {
            return Err(invalid("expected unique compact GPU pose streams"));
        }
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if s.refinement.is_some() {
            return Err(invalid("cannot overwrite a host-tracked LOD pose"));
        }
        let (dst, target) = s.gpu_target(&mut batch, resident)?;
        destinations.push(dst);
        writes.push(target);
    }
    record(&mut batch, &destinations)?;
    if destinations
        .iter()
        .any(|s| !batch.batch.has_shader_writer(s.resource().0))
    {
        return Err(invalid("GPU pose batch did not write every destination"));
    }
    let submission = batch.submit()?;
    for (output, target) in outputs.iter().zip(writes) {
        output.stream.storage.publish(target);
        output
            .stream
            .bounds
            .set(Some(output.bounds.map(Vec3::from)));
    }
    Ok(submission)
}

impl Stream {
    pub(super) fn gpu_target(
        &self,
        batch: &mut NativeShaderBatch,
        resident: bool,
    ) -> Result<
        (
            GpuDestination,
            Option<crate::native::runtime::buffer::Buffer>,
        ),
        NativeError,
    > {
        if resident && let Some(buffer) = self.storage.destination(&self.context) {
            let dst = batch
                .batch
                .overwrite_buffer(&buffer)
                .map_err(NativeError::Recording)?;
            Ok((
                GpuDestination::Vertices(NativeShaderResource(dst)),
                Some(buffer),
            ))
        } else {
            let dst = batch.overwrite_texture(&self.storage.target(&self.context)?)?;
            Ok((GpuDestination::Atlas(dst), None))
        }
    }
}
