//! GPU-resident inputs, distribution tables and temporal control.
//! Only the initial upload and explicit diagnostic readback cross the CPU boundary.
use super::super::invalid;
use super::{SamplingDevice, Sequence, gpu, restir::program::kernel};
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
pub(super) fn prelude(extra: &str) -> String {
    format!(
        "#define TI_SPARSE 0\n{}\n{}\n{}\n",
        Sequence::Pcg.shader_library(),
        concat!(
            include_str!("../../../shaders/sampling/history.hlsli"),
            "\n",
            include_str!("../../../shaders/sampling/restir/records.hlsli")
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
        let kernel = build(
            size,
            &["raw_data"],
            "",
            "",
            "if(all(p<settings.region.xy)){ TI_STORE(p,TI_F4(TI_RAW(p.x+p.y*settings.region.x))); } }",
        )?;
        let dst = texture(self, size)?;
        let mut b = NativeShaderBatch::new(&self.context);
        let cfg = b.buffer(bytemuck::bytes_of(&params(size)).to_vec())?;
        let raw = b.buffer(bytemuck::cast_slice(values).to_vec())?;
        let output = b.overwrite_texture(&dst)?;
        b.record(&kernel, &[cfg, raw, output])?;
        let _job = b.submit()?;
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
}
pub(super) fn texture(d: &SamplingDevice, size: [u32; 2]) -> Result<NativeTexture> {
    d.context
        .create_texture_format(size, 1, false, F::Rgba32Float)
}
pub(super) const fn params([w, h]: [u32; 2]) -> Params {
    let mut v = [[0; 4]; 6];
    v[0] = [w, h, 0, 0];
    v
}
fn step(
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
