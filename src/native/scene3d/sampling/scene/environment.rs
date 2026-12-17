//! GPU latitude/longitude distribution. Store conditional column CDFs
//! next to linear RGB and a marginal row CDF in the final column.
use super::super::resident;
use super::{GpuLights, Result, SamplingDevice, invalid};
use crate::{NativeShaderBatch, NativeTexture};

#[derive(Clone)]
pub struct GpuEnvironment {
    device: SamplingDevice,
    pub(super) table: NativeTexture,
    pub(super) active: bool,
}
impl GpuEnvironment {
    /// Decode a Radiance RGBE panorama without a display transform or 8-bit conversion.
    /// # Errors
    /// Invalid HDR stream, extent, radiance, or device failure.
    pub fn from_hdr(device: &SamplingDevice, bytes: &[u8]) -> Result<Self> {
        let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Hdr)
            .map_err(|_| invalid("invalid Radiance HDR panorama"))?
            .into_rgb32f();
        Self::from_latlong(
            device,
            [image.width(), image.height()],
            bytemuck::cast_slice(image.as_raw()),
        )
    }
    /// Row zero faces +Y. Longitude increases from +X towards +Z.
    /// Each texel is constant over its exact solid angle.
    /// # Errors
    /// Incompatible shape, negative or non-finite linear radiance, or GPU failure.
    pub fn from_latlong(
        device: &SamplingDevice,
        [w, h]: [u32; 2],
        pixels: &[[f32; 3]],
    ) -> Result<Self> {
        let limit = device.context.capabilities().max_texture_dimension;
        if w == 0
            || h == 0
            || w >= limit
            || h > limit
            || w.checked_mul(h).map(|n| n as usize) != Some(pixels.len())
        {
            return Err(invalid("invalid latlong extent"));
        }
        let mut values = Vec::with_capacity(pixels.len());
        let mut peak = 0.0_f32;
        for &[r, g, b] in pixels {
            if [r, g, b].iter().any(|v| !v.is_finite() || *v < 0.) {
                return Err(invalid("invalid environment radiance"));
            }
            peak = peak.max(r).max(g).max(b);
            values.push([r, g, b, 0.]);
        }
        let input = device.upload([w, h], &values)?;
        let table = resident::texture(device, [w + 1, h])?;
        let rows = resident::build(
            [1, h],
            &["radiance"],
            "",
            "",
            include_str!("../../../../shaders/sampling/scene/env_rows.hlsli"),
        )?;
        let marginal = resident::build(
            [1, 1],
            &[],
            "",
            "",
            include_str!("../../../../shaders/sampling/scene/env_marginal.hlsli"),
        )?;
        let mut cfg = resident::params([w, h]);
        cfg[2][0] = peak.max(f32::MIN_POSITIVE).to_bits();
        let mut batch = NativeShaderBatch::new(&device.context);
        let settings = batch.buffer(bytemuck::bytes_of(&cfg).to_vec())?;
        let src = batch.import_texture(&input)?;
        let dst = batch.overwrite_texture(&table)?;
        batch.record(&rows, &[settings, src, dst])?;
        batch.record(&marginal, &[settings, dst])?;
        let _job = batch.submit()?;
        Ok(Self {
            device: device.clone(),
            table,
            active: peak > 0.,
        })
    }
}
impl GpuLights {
    /// The sky follows all analytic and mesh emitters in public light IDs.
    /// # Errors
    /// The environment was uploaded to another device.
    pub fn set_environment(&mut self, environment: Option<GpuEnvironment>) -> Result<()> {
        if environment
            .as_ref()
            .is_some_and(|e| !e.device.context.shares_device(&self.base.device.context))
        {
            return Err(invalid("environment belongs to another device"));
        }
        let next = environment.filter(|e| e.active);
        match (&self.extra.environment, &next) {
            (None, None) => return Ok(()),
            (Some(a), Some(b)) if std::rc::Rc::ptr_eq(&a.table.state, &b.table.state) => {
                return Ok(());
            }
            _ => {}
        }
        self.extra.environment = next;
        self.release_analytic_cache();
        self.extra.invalidate();
        Ok(())
    }
}
