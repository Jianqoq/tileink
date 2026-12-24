use super::super::resident::{params, texture};
use super::{QueryKernel, QueryKind, QueryView, Result, SamplingDevice, invalid};
use crate::{NativeShaderBatch, NativeSubmission, NativeTexture, ShaderTextureFormat};
/// Standalone closest-hit batch. Inputs and outputs stay on the device.
pub struct GpuQueries {
    d: SamplingDevice,
    size: [u32; 2],
    kernel: QueryKernel,
    dst: NativeTexture,
}
impl GpuQueries {
    /// # Errors
    /// Requires inline query support and space for three RGBA32F planes.
    pub fn new(d: &SamplingDevice, size: [u32; 2]) -> Result<Self> {
        let [w, h] = size;
        if !d.supports_ray_queries()
            || size.contains(&0)
            || h > d.context.capabilities().max_texture_dimension / 3
        {
            return Err(invalid("unsupported ray grid"));
        }
        Ok(Self {
            d: d.clone(),
            size,
            kernel: QueryKernel::new(QueryKind::Direct),
            dst: texture(d, [w, h * 3])?,
        })
    }
    /// Two stacked RGBA32F planes hold origin/t-min and direction/t-max.
    /// # Errors
    /// Invalid grid, device mismatch or failed hardware dispatch.
    pub fn run(
        &mut self,
        scene: &QueryView,
        rays: &NativeTexture,
        mask: u8,
    ) -> Result<NativeSubmission> {
        self.dispatch(scene, rays, mask, false)
    }
    /// Fraction transmitted through the open ray interval, replicated to RGB
    /// in the first plane. Alpha is 1 for valid input, -1 for invalid rays.
    /// # Errors
    /// Invalid grid, device mismatch or failed hardware dispatch.
    pub fn transmittance(
        &mut self,
        scene: &QueryView,
        rays: &NativeTexture,
        mask: u8,
    ) -> Result<NativeSubmission> {
        self.dispatch(scene, rays, mask, true)
    }
    fn dispatch(
        &mut self,
        scene: &QueryView,
        rays: &NativeTexture,
        mask: u8,
        transmission: bool,
    ) -> Result<NativeSubmission> {
        let [w, h] = self.size;
        if rays.size() != (w, h * 2) || rays.format != ShaderTextureFormat::Rgba32Float {
            return Err(invalid("invalid ray input planes"));
        }
        let mut b = NativeShaderBatch::new(&self.d.context);
        let mut cfg = params(self.size);
        cfg[0][2] = u32::from(mask);
        cfg[0][3] = u32::from(transmission);
        let mut args = vec![
            b.buffer(bytemuck::bytes_of(&cfg).to_vec())?,
            b.import_texture(rays)?,
        ];
        args.extend(scene.bind(&mut b)?);
        args.push(b.overwrite_texture(&self.dst)?);
        b.record(self.kernel.get(scene, self.size)?, &args)?;
        b.submit()
    }
    /// Planes hold (one-based instance, one-based primitive, t, hit status),
    /// facing world normal and barycentric UV. Status is -1 for invalid rays.
    #[must_use]
    pub const fn texture(&self) -> &NativeTexture {
        &self.dst
    }
}
