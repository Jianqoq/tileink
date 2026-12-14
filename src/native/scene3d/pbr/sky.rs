//! A procedural HDR environment shares the imported panorama layout. The
//! solar disc is kept out of the convolution because its direct contribution
//! is evaluated with shadow visibility. Both passes run on the render queue.
use super::{NativeContext, NativeError, NativeShaderBatch, NativeTexture, invalid};
use crate::{
    ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel, ShaderPass,
    ShaderPipeline, ShaderResource, ShaderResourceKind as R, ShaderSources,
    ShaderTextureFormat as F,
};
use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Atmosphere {
    /// Aerosol density relative to a clear sea-level atmosphere.
    pub haze: f32,
    /// Lambertian ground reflectance in linear RGB.
    pub ground: [f32; 3],
}
impl Default for Atmosphere {
    fn default() -> Self {
        Self {
            haze: 1.,
            ground: [0.16, 0.145, 0.12],
        }
    }
}
impl Atmosphere {
    #[must_use]
    pub fn valid(self) -> bool {
        (0.0..=8.0).contains(&self.haze) && self.ground.iter().all(|v| (0.0..=1.0).contains(v))
    }

    /// Sea-level solar irradiance after extinction. The spherical path
    /// through each exponential layer remains finite at the horizon.
    #[must_use]
    pub fn sunlight(self, elevation_sine: f32, extraterrestrial: Vec3) -> Vec3 {
        if elevation_sine <= 0. {
            return Vec3::ZERO;
        }
        let mut optical = Vec3::ZERO;
        let d = exit_distance(elevation_sine);
        for i in 0..32 {
            let t = d * (i as f32 + 0.5) / 32.;
            let h = (6360. * 6360. + t * (t + 12720. * elevation_sine)).sqrt() - 6360.;
            optical += Vec3::new(0.0058, 0.0135, 0.0331) * (-h / 8.).exp()
                + Vec3::splat(self.haze * 0.005 * (-h / 1.2).exp());
        }
        extraterrestrial * (-optical * (d / 32.)).exp() * (elevation_sine / 0.00465).min(1.)
    }
}
fn exit_distance(mu: f32) -> f32 {
    let y = 6360. * mu;
    (y * y + 6420. * 6420. - 6360. * 6360.).sqrt() - y
}

#[derive(Copy, Clone, PartialEq)]
pub(super) struct Key {
    pub atmosphere: Atmosphere,
    pub toward: Vec3,
    pub intensity: Vec3,
}
pub(crate) struct Cache {
    radiance: NativeTexture,
    pub(super) map: NativeTexture,
    current: Option<Key>,
    pipeline: ShaderPipeline,
}
impl Cache {
    pub(super) fn new(ctx: &NativeContext) -> Result<Self, NativeError> {
        Ok(Self {
            radiance: ctx.create_texture_format([512, 256], 1, false, F::Rgba32Float)?,
            map: ctx.create_texture_format([512, 512], 1, false, F::Rgba32Float)?,
            current: None,
            pipeline: pipeline().map_err(|e| invalid(&e.to_string()))?,
        })
    }
    pub(super) fn update(
        &mut self,
        ctx: &NativeContext,
        key: Key,
    ) -> Result<Option<crate::NativeSubmission>, NativeError> {
        if self.current == Some(key) {
            return Ok(None);
        }
        let started = std::time::Instant::now();
        let data = [
            key.toward.extend(key.atmosphere.haze).to_array(),
            key.intensity.extend(0.).to_array(),
            Vec3::from(key.atmosphere.ground).extend(0.).to_array(),
        ];
        let mut batch = NativeShaderBatch::new(ctx);
        let args = [
            batch.buffer(bytemuck::cast_slice(&data).to_vec())?,
            batch.overwrite_texture(&self.radiance)?,
            batch.overwrite_texture(&self.map)?,
        ];
        batch.record(&self.pipeline, &args)?;
        let receipt = batch.submit()?.measured("Sky and IBL", started, 0);
        self.current = Some(key);
        Ok(Some(receipt))
    }
}
fn pipeline() -> Result<ShaderPipeline, crate::ShaderError> {
    let common = include_str!("../../../shaders/sky.hlsli");
    let source = ShaderSources {
        hlsl: Some(include_str!("../../../shaders/sky.hlsl").replace("/* COMMON */", common)),
        metal: Some(include_str!("../../../shaders/sky.metal").replace("/* COMMON */", common)),
    };
    let texture = R::Texture(F::Rgba32Float);
    let pass = |entry, slot, name, kind, y| -> Result<_, crate::ShaderError> {
        let bindings = [
            (slot, name, kind),
            (2, "output_map", B::WriteTexture(F::Rgba32Float)),
        ];
        let kernel = ShaderKernel::new(
            source.clone(),
            entry,
            [8, 8, 1],
            bindings
                .into_iter()
                .map(|(slot, name, kind)| ShaderBinding {
                    slot,
                    name: String::from(name),
                    kind,
                })
                .collect(),
        )?;
        Ok(ShaderPass {
            kernel,
            bindings: vec![(slot, slot as usize), (2, slot as usize + 1)],
            dispatch: ShaderDispatch::Groups([64, y, 1]),
        })
    };
    ShaderPipeline::new(
        [R::Buffer, texture, texture]
            .into_iter()
            .enumerate()
            .map(|(index, kind)| ShaderResource::External { index, kind })
            .collect(),
        vec![
            pass("sky_radiance", 0, "solar", B::Uniform(48), 32)?,
            pass("sky_filter", 1, "input_map", B::Texture, 64)?,
        ],
    )
}

#[test]
fn low_sun_warms_and_extinction_increases_with_haze() {
    let sky = Atmosphere::default();
    let noon = sky.sunlight(1., Vec3::ONE);
    let low = sky.sunlight(0.06, Vec3::ONE);
    assert!(noon.min_element() > 0.6 && noon.max_element() < 1.);
    assert!(low.x > 2. * low.z && low.cmplt(noon).all());
    assert!(
        Atmosphere { haze: 3., ..sky }
            .sunlight(0.06, Vec3::ONE)
            .cmplt(low)
            .all()
    );
    assert_eq!(sky.sunlight(-0.1, Vec3::ONE), Vec3::ZERO);
}
