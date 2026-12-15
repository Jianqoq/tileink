use super::{NativeBackend, NativeContext};

/// A persistent, single-mip premultiplied RGBA8 GPU allocation.
/// Clones refer to the same image and logical device, not copied pixels.
#[derive(Clone)]
pub struct NativeTexture {
    // Allocation drops before its last device owner. Submitted frames separately
    // retain the raw allocation without creating a context/queue ownership cycle.
    #[cfg(tileink_native_runtime)]
    pub(super) state: std::rc::Rc<super::runtime::texture::State>,
    pub(super) context: NativeContext,
    pub(super) size: [u32; 2],
    pub(crate) format: crate::ShaderTextureFormat,
    pub(super) layers: u32,
    pub(super) array: bool,
}

impl NativeTexture {
    /// Upload a complete premultiplied sRGB material or image without a Canvas.
    ///
    /// Supply tightly packed RGBA8 rows, top row first. Submit once for a
    /// static asset. Accepted writes also invalidate tracked Canvas inputs.
    /// # Errors
    /// Rejects incompatible textures, incorrect byte counts and submission failures.
    #[cfg(tileink_native_runtime)]
    pub fn upload_rgba8(
        &self,
        bytes: Vec<u8>,
    ) -> Result<super::NativeSubmission, super::NativeError> {
        if self.format != crate::ShaderTextureFormat::Rgba8Unorm {
            return Err(super::NativeError::Recording(
                "expected RGBA8 upload target".into(),
            ));
        }
        let batch = super::runtime::compute::ComputeBatch::with_texture_upload(self, bytes)
            .map_err(super::NativeError::Recording)?;
        self.context.submit_compute(&batch)
    }

    /// Copy one raw RGBA8 texel for inspection. Only the 1×1 scratch image
    /// needs to cross the GPU/host boundary, even for a 4K viewport.
    ///
    /// # Errors
    /// Rejects arrays, other formats, out-of-bounds coordinates and recording
    /// or submission failures.
    #[cfg(tileink_native_runtime)]
    pub fn readback_pixel(
        &self,
        [x, y]: [u32; 2],
    ) -> Result<super::NativeImageSubmission, super::NativeError> {
        use super::{
            NativeError::Recording,
            runtime::compute::{ComputeBatch, TextureCopy},
        };
        if self.array
            || self.format != crate::ShaderTextureFormat::Rgba8Unorm
            || x >= self.size[0]
            || y >= self.size[1]
        {
            return Err(Recording(
                "pixel readback requires a point inside an RGBA8 image".into(),
            ));
        }
        let mut batch = ComputeBatch::new();
        let source = batch.import_texture(self).map_err(Recording)?;
        let destination = batch.texture_rgba8([1, 1], vec![0; 4]).map_err(Recording)?;
        batch
            .copy_texture(TextureCopy {
                source,
                destination,
                source_origin: [x, y, 0],
                destination_origin: [0; 3],
                extent: [1; 3],
            })
            .map_err(Recording)?;
        batch.readback(destination).map_err(Recording)?;
        Ok(super::NativeImageSubmission::new(
            self.context.submit_compute(&batch)?,
            (1, 1),
        ))
    }

    /// Submit an explicit GPU readback copy. The returned receipt waits/maps only
    /// when its `readback` method is called; normal rendering does not read pixels.
    ///
    /// # Errors
    /// Returns an error for an unavailable backend, an array texture, or failure to record/submit the readback copy.
    pub fn readback(&self) -> Result<super::NativeImageSubmission, super::NativeError> {
        if self.array {
            return Err(super::NativeError::Recording(
                "array texture is not a two-dimensional output image".into(),
            ));
        }

        #[cfg(tileink_native_runtime)]
        {
            let mut batch = super::runtime::compute::ComputeBatch::new();
            let image = batch
                .import_texture(self)
                .map_err(super::NativeError::Recording)?;
            batch
                .readback(image)
                .map_err(super::NativeError::Recording)?;
            Ok(super::NativeImageSubmission::new(
                self.context.submit_compute(&batch)?,
                self.size(),
            ))
        }
        #[cfg(not(tileink_native_runtime))]
        {
            Err(super::NativeError::Unavailable(
                self.backend().unavailable(),
            ))
        }
    }
    #[must_use]
    pub const fn size(&self) -> (u32, u32) {
        (self.size[0], self.size[1])
    }
    #[must_use]
    pub const fn backend(&self) -> NativeBackend {
        self.context.backend()
    }
}

impl std::fmt::Debug for NativeTexture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeTexture")
            .field("backend", &self.backend())
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}
