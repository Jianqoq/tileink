//! A view-local spectral ocean. Repeated views of one simulation instant
//! reuse the same fields. The simulation never advances on render or readback.
use super::{NativeContext, NativeError, NativeShaderBatch, NativeTexture, invalid};
use crate::{
    ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel, ShaderPass,
    ShaderPipeline, ShaderResource, ShaderResourceKind as R, ShaderSources,
    ShaderTextureFormat as F,
};

/// World XZ stern and horizontal velocity in metres per second. A stationary
/// source emits no foam. View-local input is independent of the wave FFT.
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct Wake {
    pub stern: [f32; 2],
    pub velocity: [f32; 2],
}

/// Y-up, metres and seconds. The caller supplies simulation time, including
/// any initial offset, so pausing and seeking reproduce exactly the same sea.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ocean {
    pub enabled: bool,
    pub level: f32,
    pub time: f32,
    pub wind_speed: f32,
    pub direction: f32,
    pub fetch: f32,
    pub choppiness: f32,
    /// RGB absorption in inverse metres.
    pub absorption: [f32; 3],
    pub wakes: [Wake; 4],
}
impl Default for Ocean {
    fn default() -> Self {
        Self {
            enabled: false,
            level: 0.,
            time: 0.,
            wind_speed: 7.,
            direction: 0.45,
            fetch: 12000.,
            choppiness: 1.1,
            absorption: [0.42, 0.105, 0.075],
            wakes: [Wake::default(); 4],
        }
    }
}
impl Ocean {
    #[must_use]
    pub fn valid(self) -> bool {
        self.wakes.iter().all(|w| {
            w.stern
                .iter()
                .chain(&w.velocity)
                .all(|v| v.is_finite() && v.abs() <= 1e8)
        }) && self.time.is_finite()
            && self.time.abs() <= 1e8
            && self.level.is_finite()
            && self.direction.is_finite()
            && (0.0..=40.).contains(&self.wind_speed)
            && (100.0..=1e6).contains(&self.fetch)
            && (0.0..=2.).contains(&self.choppiness)
            && self.absorption.iter().all(|c| (0.0..=80.).contains(c))
    }

    fn spectrum(self) -> [[f32; 4]; 2] {
        // JONSWAP fetch-limited peak and dimensionless energy scale.
        let speed = self.wind_speed.max(0.01);
        let alpha = if self.wind_speed == 0. {
            0.
        } else {
            0.076 * (9.81 * self.fetch / speed.powi(2)).powf(-0.22)
        };
        let peak = 22. * (9.81_f32.powi(2) / (speed * self.fetch)).cbrt();
        let (z, x) = self.direction.sin_cos();
        [[alpha, peak, x, z], [self.time, self.choppiness, 0., 0.]]
    }
}
pub(crate) struct Field {
    current: Option<[[f32; 4]; 2]>,
    rows: NativeTexture,
    displacement: NativeTexture,
    pub(super) surface: NativeTexture,
    pipeline: ShaderPipeline,
}
pub(super) const BYTES: u64 = 3 * 256 * 768 * 16;
impl Field {
    pub(super) fn new(ctx: &NativeContext) -> Result<Self, NativeError> {
        let create = || ctx.create_texture_format([256, 768], 1, false, F::Rgba32Float);
        Ok(Self {
            current: None,
            rows: create()?,
            displacement: create()?,
            surface: create()?,
            pipeline: pipeline().map_err(|e| invalid(&e.to_string()))?,
        })
    }
    pub(super) fn update(
        &mut self,
        ctx: &NativeContext,
        settings: Ocean,
    ) -> Result<Option<crate::NativeSubmission>, NativeError> {
        let spectrum = settings.spectrum();
        if self.current == Some(spectrum) {
            return Ok(None);
        }
        let started = std::time::Instant::now();
        let mut batch = NativeShaderBatch::new(ctx);
        let args = [
            batch.buffer(bytemuck::cast_slice(&spectrum).to_vec())?,
            batch.overwrite_texture(&self.rows)?,
            batch.overwrite_texture(&self.displacement)?,
            batch.overwrite_texture(&self.surface)?,
        ];
        batch.record(&self.pipeline, &args)?;
        let receipt = batch.submit()?.measured("Ocean FFT", started, 0);
        self.current = Some(spectrum);
        Ok(Some(receipt))
    }
}
fn pipeline() -> Result<ShaderPipeline, crate::ShaderError> {
    let source = |s: &str| {
        s.replace("/* WAVES */", include_str!("../../../shaders/waves.hlsli"))
            .replace("/* FFT */", include_str!("../../../shaders/ifft.hlsli"))
    };
    let src = ShaderSources {
        hlsl: Some(source(include_str!("../../../shaders/waves.hlsl"))),
        metal: Some(source(include_str!("../../../shaders/waves.metal"))),
    };
    let tex = R::Texture(F::Rgba32Float);
    let pass = |entry, index: usize, shape, groups| -> Result<_, crate::ShaderError> {
        let first = if index == 0 {
            (0, "wind", B::Uniform(32))
        } else {
            (1, "field", B::Texture)
        };
        let kernel = ShaderKernel::new(
            src.clone(),
            entry,
            shape,
            [first, (2, "result_map", B::WriteTexture(F::Rgba32Float))]
                .into_iter()
                .map(|(slot, name, kind)| ShaderBinding {
                    slot,
                    name: name.into(),
                    kind,
                })
                .collect(),
        )?;
        Ok(ShaderPass {
            kernel,
            bindings: vec![(first.0, index), (2, index + 1)],
            dispatch: ShaderDispatch::Groups(groups),
        })
    };
    ShaderPipeline::new(
        [R::Buffer, tex, tex, tex]
            .into_iter()
            .enumerate()
            .map(|(index, kind)| ShaderResource::External { index, kind })
            .collect(),
        vec![
            pass("wave_rows", 0, [256, 1, 1], [1, 768, 1])?,
            pass("wave_columns", 1, [256, 1, 1], [1, 768, 1])?,
            pass("wave_surface", 2, [8, 8, 1], [32, 96, 1])?,
        ],
    )
}

#[test]
fn calm_water_and_finite_fetch_have_bounded_energy() {
    let mut w = Ocean::default();
    let peak = w.spectrum()[0][1];
    w.fetch *= 8.;
    assert!((w.spectrum()[0][1] * 2. - peak).abs() < 1e-5);
    w.wind_speed = 0.;
    assert_eq!(w.spectrum()[0][0], 0.);
    assert!(w.spectrum().iter().flatten().all(|x| x.is_finite()));
    w.absorption[1] = -1.;
    assert!(!w.valid());
}

#[cfg(test)]
mod tests;
