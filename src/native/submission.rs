use super::{NativeBackend, NativeError};
use crate::Image;
#[cfg(tileink_native_runtime)]
use std::rc::Rc;

/// Submission-local logical resource footprints, collected only when
/// timing is enabled.
///
/// Persistent IDs are opaque and frame-local. These
/// extents do not include allocator alignment or driver overhead.
#[derive(Clone, Debug, Default)]
pub struct PassResources {
    pub images: u64,
    pub buffers: u64,
    pub uploads: u64,
    pub transient: u64,
    pub reads: Vec<ResourceKey>,
    pub writes: Vec<ResourceKey>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct ResourceKey(bool, u64);
#[cfg(tileink_native_runtime)]
mod resources;

/// Owns the context generation through GPU completion. Dropping it surrenders
/// unread results without cancelling work.
///
/// Later submissions and waits reclaim
/// completed leases. Wait explicitly to observe errors or reuse external memory.
#[must_use = "wait explicitly to observe completion and retire this submission"]
#[derive(Debug)]
pub struct NativeSubmission {
    #[cfg(tileink_native_runtime)]
    pub(super) query: Option<Box<super::scene3d::sampling::scene::schedule::Feedback>>,
    #[cfg(tileink_native_runtime)]
    pub(super) water: Option<Box<super::scene3d::pbr::ocean::Feedback>>,
    backend: NativeBackend,
    resources: Option<Box<PassResources>>,
    #[cfg(all(tileink_native_runtime, any(feature = "dx12", feature = "vulkan")))]
    feedback: Vec<super::scene3d::pbr::virtual_geometry::Feedback>,
    #[cfg(tileink_native_runtime)]
    pass: Option<(&'static str, std::time::Instant, std::time::Duration, usize)>,
    #[cfg(tileink_native_runtime)]
    receipt: Option<super::runtime::adapter::Receipt>,
    #[cfg(tileink_native_runtime)]
    completed: std::rc::Rc<std::cell::Cell<bool>>,
}

#[cfg_attr(
    not(tileink_native_runtime),
    allow(
        clippy::missing_const_for_fn,
        reason = "Unavailable-backend stubs retain the runtime API; native implementations are checked on Windows/macOS"
    )
)]
impl NativeSubmission {
    /// Transfer the captured dependencies without cloning the resource lists.
    pub fn take_resources(&mut self) -> Option<PassResources> {
        self.resources.take().map(|p| *p)
    }
    #[cfg(tileink_native_runtime)]
    pub(super) fn profiled(mut self, batch: &super::runtime::compute::ComputeBatch) -> Self {
        if batch.timer.get().is_some() {
            self.resources = Some(Box::new(PassResources::capture(batch)));
        }
        self
    }
    #[cfg(all(tileink_native_runtime, any(feature = "dx12", feature = "vulkan")))]
    pub(super) fn with_page_feedback(
        mut self,
        feedback: Option<super::scene3d::pbr::virtual_geometry::Feedback>,
    ) -> Self {
        // A merged visibility/graphics list can produce both streamed and
        // indexed geometry requests. Their output indices share this receipt.
        if let Some(feedback) = feedback {
            self.feedback.push(feedback);
        }
        self
    }
    #[must_use]
    pub const fn backend(&self) -> NativeBackend {
        self.backend
    }

    #[cfg(tileink_native_runtime)]
    pub(super) fn measured(
        mut self,
        name: &'static str,
        start: std::time::Instant,
        draws: usize,
    ) -> Self {
        self.pass = Some((name, start, start.elapsed(), draws));
        self
    }

    /// Pass label, host recording start and duration, and actual indexed command
    /// count. Indirect commands with zero surviving instances are still commands.
    #[cfg(tileink_native_runtime)]
    #[must_use]
    pub const fn pass_info(
        &self,
    ) -> Option<(&'static str, std::time::Instant, std::time::Duration, usize)> {
        self.pass
    }

    #[cfg(tileink_native_runtime)]
    pub(super) fn belongs_to(&self, context: &super::NativeContext) -> bool {
        self.receipt
            .as_ref()
            .is_some_and(|receipt| receipt.belongs_to(&context.adapter))
    }

    /// Inspect the submission fence without waiting, mapping pixels or releasing
    /// resources. Call `wait` (or image `readback`) to retire the completed work.
    ///
    /// # Errors
    /// Returns an error if the backend is unavailable or querying GPU completion fails.
    pub fn is_complete(&self) -> Result<bool, NativeError> {
        #[cfg(tileink_native_runtime)]
        {
            self.receipt.as_ref().map_or(Ok(true), |receipt| {
                receipt.is_complete().map_err(NativeError::Completion)
            })
        }
        #[cfg(not(tileink_native_runtime))]
        {
            Err(NativeError::Unavailable(self.backend.unavailable()))
        }
    }
    #[cfg(tileink_native_runtime)]
    pub(super) fn new(backend: NativeBackend, receipt: super::runtime::adapter::Receipt) -> Self {
        Self {
            backend,
            pass: None,
            resources: None,
            #[cfg(all(tileink_native_runtime, any(feature = "dx12", feature = "vulkan")))]
            feedback: Vec::new(),
            #[cfg(tileink_native_runtime)]
            water: None,
            query: None,
            receipt: Some(receipt),
            completed: Rc::default(),
        }
    }

    #[cfg(tileink_native_runtime)]
    pub(super) fn completion(&self) -> std::rc::Rc<std::cell::Cell<bool>> {
        std::rc::Rc::clone(&self.completed)
    }

    #[cfg(tileink_native_runtime)]
    pub(super) fn already_completed(
        backend: NativeBackend,
        completed: std::rc::Rc<std::cell::Cell<bool>>,
    ) -> Self {
        assert!(completed.get(), "empty work requires observed completion");
        Self {
            backend,
            pass: None,
            resources: None,
            #[cfg(all(tileink_native_runtime, any(feature = "dx12", feature = "vulkan")))]
            feedback: Vec::new(),
            #[cfg(tileink_native_runtime)]
            water: None,
            query: None,
            receipt: None,
            completed,
        }
    }

    /// Wait explicitly, with the backend's bounded completion wait, and retire resources.
    ///
    /// # Errors
    /// Returns an error if completion/readback fails, including the backend completion timeout.
    pub fn wait(self) -> Result<(), NativeError> {
        self.readback().map(|_| ())
    }

    /// Wait and return the queue timestamp interval. Disabled measurements
    /// and completed empty frames have no interval.
    /// # Errors
    /// Propagates completion and timestamp query failures.
    #[cfg(tileink_native_runtime)]
    pub fn wait_with_gpu_time(self) -> Result<Option<std::time::Duration>, NativeError> {
        self.readback()?;
        if let Some(timer) = self.receipt.as_ref().and_then(|r| r.timer.as_ref()) {
            return timer.elapsed().map(Some).map_err(NativeError::Readback);
        }
        Ok(None)
    }

    pub(super) fn readback(&self) -> Result<Vec<Vec<u8>>, NativeError> {
        #[cfg(tileink_native_runtime)]
        {
            let pixels = self.receipt.as_ref().map_or_else(
                || Ok(Vec::new()),
                |receipt| receipt.readback().map_err(NativeError::Readback),
            )?;
            #[cfg(all(tileink_native_runtime, any(feature = "dx12", feature = "vulkan")))]
            for feedback in &self.feedback {
                feedback.apply(&pixels);
            }
            if let Some(w) = &self.water {
                w.apply(&pixels);
            }
            if let Some(query) = &self.query {
                let time = self
                    .receipt
                    .as_ref()
                    .and_then(|r| r.timer.as_ref())
                    .and_then(|t| t.elapsed().ok());
                query.apply(&pixels, time);
            }
            self.completed.set(true);
            Ok(pixels)
        }
        #[cfg(not(tileink_native_runtime))]
        Err(NativeError::Unavailable(self.backend.unavailable()))
    }
}

/// A submitted explicit copy. `readback` waits and returns tightly packed premultiplied RGBA8.
#[must_use = "read back explicitly to retrieve pixels and retire this submission"]
#[derive(Debug)]
pub struct NativeImageSubmission {
    submission: NativeSubmission,
    size: (u32, u32),
}

impl NativeImageSubmission {
    /// Inspect GPU progress without consuming this image or mapping its readback.
    ///
    /// # Errors
    /// Returns an error if the backend is unavailable or querying GPU completion fails.
    pub fn is_complete(&self) -> Result<bool, NativeError> {
        self.submission.is_complete()
    }
    pub(super) const fn new(submission: NativeSubmission, size: (u32, u32)) -> Self {
        Self { submission, size }
    }

    ///
    /// # Errors
    /// Returns an error if completion or readback fails, or the returned image byte count is invalid.
    pub fn readback(self) -> Result<Image, NativeError> {
        decode_image(self.size, self.submission.readback()?)
    }
}

fn decode_image(size: (u32, u32), outputs: Vec<Vec<u8>>) -> Result<Image, NativeError> {
    let [bytes]: [Vec<u8>; 1] = outputs.try_into().map_err(|_| {
        NativeError::Readback("native image submission has an invalid output count".into())
    })?;
    let expected = (u64::from(size.0) * u64::from(size.1)).checked_mul(4);
    if expected.is_none() || u64::try_from(bytes.len()).ok() != expected {
        return Err(NativeError::Readback(
            "native image readback has an invalid byte count".into(),
        ));
    }
    Ok(Image {
        width: size.0,
        height: size.1,
        // Preserve already-premultiplied bytes; Image::from_rgba8 would multiply alpha again.
        pixels: bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&pixel| u32::from_le_bytes(pixel))
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readback_preserves_premultiplied_and_transparent_channels_exactly() {
        let bytes = vec![70, 30, 10, 128, 0, 0, 0, 0];
        let image = decode_image((2, 1), vec![bytes.clone()]).unwrap();
        assert_eq!((image.width, image.height), (2, 1));
        assert_eq!(bytemuck::cast_slice::<_, u8>(&image.pixels), bytes);
    }

    #[test]
    fn readback_rejects_extra_outputs_padding_and_incomplete_pixels() {
        for outputs in [
            vec![],
            vec![vec![0; 4], vec![]],
            vec![vec![0; 3]],
            vec![vec![0; 8]],
        ] {
            assert!(decode_image((1, 1), outputs).is_err());
        }
        assert!(decode_image((u32::MAX, u32::MAX), vec![vec![]]).is_err());
    }
}
