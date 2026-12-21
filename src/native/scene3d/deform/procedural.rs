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
    let first = outputs
        .first()
        .ok_or_else(|| invalid("empty GPU pose batch"))?;
    let ctx = &first.stream.image.context;
    let mut batch = NativeShaderBatch::new(ctx);
    let mut destinations = Vec::with_capacity(outputs.len());
    let mut streams = std::collections::HashSet::with_capacity(outputs.len());
    for output in outputs {
        let s = output.stream;
        let [a, b] = output.bounds.map(Vec3::from);
        if !a.is_finite() || !b.is_finite() || a.cmpgt(b).any() {
            return Err(invalid("invalid GPU pose bounds"));
        }
        if s.image.size[0] != super::EVALUATED_WIDTH || !streams.insert(std::ptr::from_ref(s)) {
            return Err(invalid("expected unique compact GPU pose streams"));
        }
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if s.refinement.is_some() {
            return Err(invalid("cannot overwrite a host-tracked LOD pose"));
        }
        destinations.push(batch.overwrite_texture(&s.image)?);
    }
    record(&mut batch, &destinations)?;
    if destinations
        .iter()
        .any(|s| !batch.batch.has_shader_writer(s.0))
    {
        return Err(invalid("GPU pose batch did not write every destination"));
    }
    let submission = batch.submit()?;
    for output in outputs {
        output
            .stream
            .bounds
            .set(Some(output.bounds.map(Vec3::from)));
    }
    Ok(submission)
}
