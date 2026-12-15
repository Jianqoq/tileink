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
pub struct CloudLayer {
    /// Fractional sky coverage. Zero disables cloud integration.
    pub coverage: f32,
    /// Kilometres above sea level.
    pub base: f32,
    pub thickness: f32,
    /// Extinction coefficient per kilometre.
    pub extinction: f32,
    /// Horizontal advection in kilometres along world X and Z.
    pub drift: [f32; 2],
}
impl Default for CloudLayer {
    fn default() -> Self {
        Self {
            coverage: 0.,
            base: 1.2,
            thickness: 1.8,
            extinction: 3.,
            drift: [0.; 2],
        }
    }
}
impl crate::scene3d::Renderer3D {
    /// Opt in to overlapping a sky refresh with the shadow atlas. The
    /// renderer keeps a single ordered timeline if the device is busy or
    /// the embedding host did not provide a suitable secondary queue.
    pub const fn set_async_sky(&mut self, enabled: bool) {
        self.async_sky = enabled;
    }
    /// The sky, diffuse environment and specular lobes see the same layer.
    /// # Errors
    /// Rejects nonphysical dimensions and non-finite cloud parameters.
    pub fn set_clouds(&mut self, layer: CloudLayer) -> Result<(), NativeError> {
        if !layer.valid() {
            return Err(invalid("invalid cloud layer"));
        }
        self.clouds = layer;
        Ok(())
    }
}
impl CloudLayer {
    #[must_use]
    pub fn valid(self) -> bool {
        (0.0..=1.).contains(&self.coverage)
            && (0.05..=25.).contains(&self.base)
            && (0.05..=12.).contains(&self.thickness)
            && (0.0..=40.).contains(&self.extinction)
            && self.drift.iter().all(|v| v.is_finite())
    }
}
#[test]
fn cloud_limits_preserve_a_finite_shell() {
    let layer = CloudLayer::default();
    assert!(layer.valid());
    assert!(
        !CloudLayer {
            thickness: 0.,
            ..layer
        }
        .valid()
    );
    assert!(
        !CloudLayer {
            drift: [f32::NAN, 0.],
            ..layer
        }
        .valid()
    );
    assert!(
        !CloudLayer {
            coverage: 1.01,
            ..layer
        }
        .valid()
    );
}
#[derive(Copy, Clone, PartialEq)]
pub(super) struct Key {
    pub clouds: CloudLayer,
    pub atmosphere: Atmosphere,
    pub toward: Vec3,
    pub intensity: Vec3,
}
/// Camera-facing radiance is sampled on a separate grid. At a 45 degree
/// field of view only 64 rows of the lighting panorama cover the screen.
/// Exclude translation and subpixel reconstruction jitter from the cache key.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Window([Vec3; 3]);
impl Window {
    pub(super) fn new(view: super::View, size: [u32; 2]) -> Self {
        let world = view.camera.inverse();
        let y = (0.5 * view.vertical_fov).tan();
        let x = y * size[0] as f32 / size[1] as f32;
        Self([
            world.x_axis.truncate() * x,
            world.y_axis.truncate() * y,
            -world.z_axis.truncate(),
        ])
    }
}
const WINDOW: [u32; 2] = [640, 360];
pub(super) const WINDOW_BYTES: u64 = WINDOW[0] as u64 * WINDOW[1] as u64 * 16;
struct Background {
    image: NativeTexture,
    pipeline: ShaderPipeline,
    current: Option<(Key, Window)>,
}
pub(crate) struct Cache {
    background: Option<Background>,
    radiance: NativeTexture,
    pub(super) map: NativeTexture,
    current: Option<Key>,
    pipeline: ShaderPipeline,
}
impl Cache {
    pub(super) fn new(ctx: &NativeContext) -> Result<Self, NativeError> {
        Ok(Self {
            background: None,
            radiance: ctx.create_texture_format([512, 256], 1, false, F::Rgba32Float)?,
            map: ctx.create_texture_format([512, 512], 1, false, F::Rgba32Float)?,
            current: None,
            pipeline: pipeline().map_err(|e| invalid(&e.to_string()))?,
        })
    }
    pub(super) fn window(
        &mut self,
        ctx: &NativeContext,
        active: bool,
    ) -> Result<Option<NativeTexture>, NativeError> {
        if !active {
            self.background = None;
            return Ok(None);
        }
        if self.background.is_none() {
            self.background = Some(Background {
                image: ctx.create_texture_format(WINDOW, 1, false, F::Rgba32Float)?,
                pipeline: window_pipeline().map_err(|e| invalid(&e.to_string()))?,
                current: None,
            });
        }
        Ok(self.background.as_ref().map(|bg| bg.image.clone()))
    }
    pub(super) fn update(
        &mut self,
        ctx: &NativeContext,
        key: Key,
        window: Option<Window>,
        after_shadow: bool,
    ) -> Result<Option<crate::NativeSubmission>, NativeError> {
        let update_environment = self.current != Some(key);
        let update_view = match (window, self.background.as_ref()) {
            (Some(w), Some(bg)) => bg.current != Some((key, w)),
            (None, None) => false,
            _ => return Err(invalid("cloud view allocation mismatch")),
        };
        if !update_environment && !update_view {
            return Ok(None);
        }
        let started = std::time::Instant::now();
        let data = [
            key.toward.extend(key.atmosphere.haze).to_array(),
            key.intensity.extend(0.).to_array(),
            Vec3::from(key.atmosphere.ground).extend(0.).to_array(),
            [
                key.clouds.coverage,
                key.clouds.base,
                key.clouds.thickness,
                key.clouds.extinction,
            ],
            [key.clouds.drift[0], key.clouds.drift[1], 0., 0.],
        ];
        let mut batch = NativeShaderBatch::new(ctx);
        if update_environment {
            let args = [
                batch.buffer(bytemuck::cast_slice(&data).to_vec())?,
                batch.overwrite_texture(&self.radiance)?,
                batch.overwrite_texture(&self.map)?,
            ];
            batch.record(&self.pipeline, &args)?;
        }
        if update_view && let (Some(w), Some(bg)) = (window, &self.background) {
            let mut words = data.to_vec();
            words.extend(w.0.map(|v| v.extend(0.).to_array()));
            words.push([WINDOW[0] as f32, WINDOW[1] as f32, 0., 0.]);
            let args = [
                batch.buffer(bytemuck::cast_slice(&words).to_vec())?,
                batch.overwrite_texture(&bg.image)?,
            ];
            batch.record(&bg.pipeline, &args)?;
        }
        let (work, overlap) = batch.submit_sky(after_shadow)?;
        let receipt = work.measured(
            if overlap {
                "Sky and IBL (async)"
            } else {
                "Sky and IBL"
            },
            started,
            0,
        );
        self.current = Some(key);
        if let Some(bg) = &mut self.background {
            bg.current = window.map(|w| (key, w));
        }
        Ok(Some(receipt))
    }
}
fn sources() -> ShaderSources {
    let common = include_str!("../../../shaders/sky.hlsli");
    ShaderSources {
        hlsl: Some(include_str!("../../../shaders/sky.hlsl").replace("/* COMMON */", common)),
        metal: Some(include_str!("../../../shaders/sky.metal").replace("/* COMMON */", common)),
    }
}
fn window_pipeline() -> Result<ShaderPipeline, crate::ShaderError> {
    let kernel = ShaderKernel::new(
        sources(),
        "cloud_view",
        [8, 8, 1],
        vec![
            ShaderBinding {
                slot: 3,
                name: "window_cfg".into(),
                kind: B::Uniform(144),
            },
            ShaderBinding {
                slot: 2,
                name: "output_map".into(),
                kind: B::WriteTexture(F::Rgba32Float),
            },
        ],
    )?;
    ShaderPipeline::new(
        vec![
            ShaderResource::External {
                index: 0,
                kind: R::Buffer,
            },
            ShaderResource::External {
                index: 1,
                kind: R::Texture(F::Rgba32Float),
            },
        ],
        vec![ShaderPass {
            kernel,
            bindings: vec![(3, 0), (2, 1)],
            dispatch: ShaderDispatch::Groups([WINDOW[0] / 8, WINDOW[1] / 8, 1]),
        }],
    )
}
fn pipeline() -> Result<ShaderPipeline, crate::ShaderError> {
    let source = sources();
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
            pass("sky_radiance", 0, "solar", B::Uniform(80), 32)?,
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

#[test]
fn oblique_cloud_rays_do_not_alias_into_horizontal_bands() -> Result<(), NativeError> {
    use crate::native::runtime::compute::ComputeBatch;
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let mut cache = Cache::new(&ctx)?;
    let image = cache.window(&ctx, true)?.unwrap();
    let view = super::View {
        camera: glam::Mat4::from_rotation_x(0.22),
        vertical_fov: std::f32::consts::FRAC_PI_4,
        ..Default::default()
    };
    let key = Key {
        clouds: CloudLayer {
            coverage: 0.47,
            ..CloudLayer::default()
        },
        toward: Vec3::new(0.57, 0.71, -0.41).normalize(),
        intensity: Vec3::splat(6.5),
        atmosphere: Atmosphere::default(),
    };
    cache
        .update(&ctx, key, Some(Window::new(view, [1920, 1080])), false)?
        .unwrap()
        .wait()?;
    let mut read = ComputeBatch::new();
    let id = read
        .import_texture(&image)
        .map_err(NativeError::Recording)?;
    read.readback(id).map_err(NativeError::Recording)?;
    let bytes = ctx.submit_compute(&read)?.readback()?;
    let width = WINDOW[0] as usize;
    let red: Vec<_> = bytes[0]
        .as_chunks::<16>()
        .0
        .iter()
        .map(|word| {
            let r = bytemuck::pod_read_unaligned::<[f32; 4]>(word)[0];
            assert!(r.is_finite() && r >= 0.);
            r / (1. + r)
        })
        .collect();
    // Adjacent rows in the upper 10% cover 0.1–0.17 radians of elevation.
    // A regular integration lattice used to generate alternating stripes.
    let mut curvature = 0.;
    for i in width..35 * width {
        curvature += (2. * red[i] - red[i - width] - red[i + width]).abs();
    }
    let average = curvature / (34 * width) as f32;
    assert!(average < 0.006, "vertical curvature {average}");
    ctx.check_validation()
}

#[test]
fn cloudy_twilight_without_solar_power_cannot_create_energy() -> Result<(), NativeError> {
    use crate::native::runtime::compute::ComputeBatch;
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let mut c = Cache::new(&ctx)?;
    let image = c.window(&ctx, true)?.unwrap();
    let key = Key {
        clouds: CloudLayer {
            coverage: 1.,
            ..Default::default()
        },
        toward: Vec3::new(1., 0.01, 0.).normalize(),
        intensity: Vec3::ZERO,
        atmosphere: Atmosphere::default(),
    };
    c.update(
        &ctx,
        key,
        Some(Window::new(super::View::default(), [640, 480])),
        false,
    )?
    .unwrap()
    .wait()?;
    let mut batch = ComputeBatch::new();
    let r = batch
        .import_texture(&image)
        .map_err(NativeError::Recording)?;
    batch.readback(r).map_err(NativeError::Recording)?;
    let result = ctx.submit_compute(&batch)?.readback()?;
    assert!(result[0].chunks_exact(16).all(|px| {
        let rgb = bytemuck::pod_read_unaligned::<[f32; 4]>(px);
        rgb[..3] == [0.; 3]
    }));
    ctx.check_validation()
}
