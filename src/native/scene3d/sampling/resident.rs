//! GPU-resident inputs, distribution tables and temporal control.
//! Only the initial upload and explicit diagnostic readback cross the CPU boundary.
use super::super::invalid;
use super::{SamplingDevice, Sequence, gpu, program::kernel};
use crate::{
    NativeError, NativeShaderBatch, NativeSubmission, NativeTexture, ShaderPipeline,
    ShaderTextureFormat as F,
};
mod table;
mod tiles;
pub use tiles::GpuTiles;
mod control;
pub use control::GpuController;
pub use table::{GpuDistribution, Table};
type Result<T> = std::result::Result<T, NativeError>;
type Params = [[u32; 4]; 6];

pub(super) fn build(
    size: [u32; 2],
    inputs: &[&'static str],
    extra: &str,
    shared: &str,
    body: &str,
) -> Result<ShaderPipeline> {
    kernel(size, inputs, &prelude(extra), shared, body)
}
pub(in crate::native::scene3d) fn prelude(extra: &str) -> String {
    routed_prelude(super::Sequences::uniform(Sequence::Pcg), extra)
}
pub(super) fn routed_prelude(routes: super::Sequences, extra: &str) -> String {
    format!(
        "#define TI_SPARSE 0\n{}\n{}\n{}\n",
        routes.shader_library(),
        concat!(
            include_str!("../../../shaders/sampling/history.hlsli"),
            "\n",
            include_str!("../../../shaders/sampling/bindings.hlsli")
        ),
        extra
    )
}

impl SamplingDevice {
    /// RGBA32F upload for arbitrary sampling inputs. Subsequent producers
    /// may write the same format directly using native compute.
    /// # Errors
    /// Invalid extent, capacity, or submission.
    pub fn upload(&self, size: [u32; 2], values: &[[f32; 4]]) -> Result<NativeTexture> {
        let [w, h] = size;
        if w.checked_mul(h).map(|v| v as usize) != Some(values.len())
            || values.is_empty()
            || values.len() > u32::MAX as usize / 16
        {
            return Err(invalid("invalid sampling texture size"));
        }
        // A row-pitched copy keeps arbitrary payload bits intact and avoids
        // a temporary storage buffer, a copy kernel and a premature join
        // with scene compilation during loading.
        let dst = texture(self, size)?;
        let batch = super::super::ComputeBatch::with_texture_upload(
            &dst,
            bytemuck::cast_slice(values).to_vec(),
        )
        .map_err(NativeError::Recording)?;
        let _job = self.context.submit_compute(&batch)?;
        Ok(dst)
    }
    /// Upload a read-mostly grid once while loading a scene. Publish the
    /// final image via GPU stores, just like a GPU producer. Some adapters
    /// read a copy-engine destination more slowly on repeated dense queries.
    /// This adds a temporary image and one dispatch. Prefer `upload` for
    /// one-shot inputs and use the original texture for GPU producers.
    /// # Errors
    /// Invalid extent, allocation, compilation or submission failure.
    pub fn upload_reusable(&self, size: [u32; 2], values: &[[f32; 4]]) -> Result<NativeTexture> {
        let staging = self.upload(size, values)?;
        let dst = texture(self, size)?;
        let writer = build(
            size,
            &["uploaded"],
            "",
            "",
            "if(all(p<settings.region.xy)){TI_STORE(p,TI_LOAD(uploaded,p));}}",
        )?;
        let _submission = step(self, &writer, &params(size), &[&staging], &dst)?;
        Ok(dst)
    }
    /// Diagnostic RGBA32F transfer.
    /// # Errors
    /// Wrong format or failed device readback.
    pub fn read_f32(&self, image: &NativeTexture) -> Result<Vec<[f32; 4]>> {
        if image.format != F::Rgba32Float {
            return Err(invalid("expected RGBA32F sampling input"));
        }
        gpu::read(self, image)
    }
    /// Packed RGBA32F transfer for binary consumers without a second frame copy.
    /// # Errors
    /// Wrong format or failed device readback.
    pub fn read_f32_bytes(&self, image: &NativeTexture) -> Result<Vec<u8>> {
        if image.format != F::Rgba32Float {
            return Err(invalid("expected RGBA32F sampling input"));
        }
        gpu::read_bytes(self, image)
    }
}
pub(in crate::native::scene3d) fn texture(
    d: &SamplingDevice,
    size: [u32; 2],
) -> Result<NativeTexture> {
    d.context
        .create_texture_format(size, 1, false, F::Rgba32Float)
}
pub(super) const fn params([w, h]: [u32; 2]) -> Params {
    let mut v = [[0; 4]; 6];
    v[0] = [w, h, 0, 0];
    v
}
pub(super) fn step(
    d: &SamplingDevice,
    k: &ShaderPipeline,
    params: &Params,
    inputs: &[&NativeTexture],
    output: &NativeTexture,
) -> Result<NativeSubmission> {
    let mut batch = NativeShaderBatch::new(&d.context);
    let mut args = vec![batch.buffer(bytemuck::bytes_of(params).to_vec())?];
    for t in inputs {
        args.push(batch.import_texture(t)?);
    }
    args.push(batch.overwrite_texture(output)?);
    batch.record(k, &args)?;
    batch.submit()
}
