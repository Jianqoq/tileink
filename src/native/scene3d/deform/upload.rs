//! Host-evaluated poses share a queue submission, never a history image.
use super::{ComputeBatch, NativeError, NativeSubmission, Stream, Vertex, invalid};
use glam::{Vec3, Vec4};
use std::rc::Rc;

/// Reusable CPU staging for a frame of fixed-topology, externally evaluated poses.
///
/// Keep one per producer. Buffers are reused by batch slot, independently of
/// the stream's identity. Drop the uploader to release the host staging space.
#[derive(Default)]
pub struct VertexUploads {
    words: Vec<Rc<Vec<u32>>>,
}

impl VertexUploads {
    /// Upload each changed stream once, regardless of its number of instances.
    /// Both compact and full streams are supported. The queue owns its GPU
    /// staging after submission. The next call can immediately reuse this uploader.
    ///
    /// # Errors
    /// Rejects empty batches, duplicate outputs, foreign streams, invalid
    /// poses, and device failures. No stream is published on validation failure.
    pub fn submit(
        &mut self,
        updates: &[(&Stream, &[Vertex])],
    ) -> Result<NativeSubmission, NativeError> {
        let &(first, _) = updates
            .first()
            .ok_or_else(|| invalid("empty pose upload"))?;
        let ctx = &first.context;
        let mut batch = ComputeBatch::new();
        let mut writes = Vec::with_capacity(updates.len());
        self.words.resize_with(updates.len(), Rc::default);
        for (&(stream, vertices), words) in updates.iter().zip(&mut self.words) {
            if !ctx.shares_device(&stream.context) || vertices.len() != stream.count {
                return Err(invalid("pose vertex count or device mismatch"));
            }
            let [width, height] = stream.storage.size;
            let dst = Rc::make_mut(words);
            dst.resize((width * height * 4) as usize, 0);
            let extent = if width == super::FULL_WIDTH {
                pack::<12>(vertices, dst)?
            } else {
                pack::<8>(vertices, dst)?
            };
            let target = stream.storage.destination(ctx);
            if let Some(buffer) = &target {
                batch
                    .upload_buffer_words(buffer, Rc::clone(words))
                    .map_err(NativeError::Recording)?;
            } else {
                batch
                    .add_upload(&stream.storage.target(ctx)?, Rc::clone(words))
                    .map_err(NativeError::Recording)?;
            }
            writes.push((extent, target));
        }
        let upload = ctx.submit_compute(&batch)?;
        for (&(stream, vertices), (extent, target)) in updates.iter().zip(writes) {
            #[cfg(not(any(feature = "dx12", feature = "vulkan")))]
            let _ = vertices;
            stream.storage.publish(target);
            stream.bounds.set(Some(extent));
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            if let Some(tracker) = &stream.refinement {
                tracker.update(stream, vertices);
            }
        }
        Ok(upload)
    }
}

fn pack<const WORDS: usize>(
    vertices: &[Vertex],
    dst: &mut [u32],
) -> Result<[Vec3; 2], NativeError> {
    let mut min = Vec4::splat(f32::INFINITY);
    let mut max = Vec4::splat(f32::NEG_INFINITY);
    // The fourth reduction lane validates all normal lengths. A separate
    // NaN flag is needed because SIMD min/max can discard a NaN operand.
    let mut any_nan = false;
    let (rows, padding) = dst.split_at_mut(vertices.len() * WORDS);
    for (v, row) in vertices.iter().zip(rows.as_chunks_mut::<WORDS>().0) {
        let position = Vec3::from(v.position).extend(1.);
        let normal = Vec3::from(v.normal);
        let sample = position.with_w(normal.length_squared());
        any_nan |= sample.is_nan();
        min = min.min(sample);
        max = max.max(sample);
        row[..4].copy_from_slice(&position.to_array().map(f32::to_bits));
        row[4..8].copy_from_slice(&normal.extend(0.).to_array().map(f32::to_bits));
        row[8..].fill(0);
    }
    if any_nan || !min.is_finite() || !max.is_finite() || min.w <= 0. {
        return Err(invalid("invalid evaluated position or normal"));
    }
    padding.fill(0);
    Ok([min.truncate(), max.truncate()])
}
