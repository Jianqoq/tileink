//! GPU latitude/longitude distribution. Store conditional column CDFs
//! next to linear RGB, then a marginal column and optional search intervals.
use super::super::resident;
use super::{GpuLights, Result, SamplingDevice, invalid};
use crate::{NativeContext, NativeShaderBatch, NativeTexture};
use glam::Quat;
use std::{
    cell::{Cell, OnceCell},
    rc::Rc,
};

mod daylight;
pub use daylight::Daylight;
pub(super) use daylight::SolarDisk;
mod quadrants;
pub(super) use quadrants::{PATCH_COUNT, PATCH_DEFINES};

// All orientations share one resident distribution. Only a change between
// standalone draws and compensated MIS requires another pair of scans.
struct SkyProposal {
    scale: f32,
    square_scale: f32,
    cutoff: f32,
    compensated: Cell<bool>,
    patches: OnceCell<NativeTexture>,
}

#[derive(Clone)]
pub struct GpuEnvironment {
    device: SamplingDevice,
    table: NativeTexture,
    proposal: Rc<SkyProposal>,
    pub(super) mean: f32,
    pub(super) active: bool,
    pub(super) cosine_mix: f32,
    rotation: Quat,
    pub(super) extent: [u32; 4],
    daylight: Option<Rc<DaylightParts>>,
}

struct DaylightParts {
    sun: SolarDisk,
    first_row: u32,
    sky_rows: Box<[[f32; 3]]>,
    sky_stats: SkyRadiometry,
    ambient: OnceCell<GpuEnvironment>,
}

#[derive(Clone, Copy)]
enum SkyInput<'a> {
    Panorama(&'a NativeTexture),
    Daylight {
        panorama: &'a NativeTexture,
        sky_rows: &'a NativeTexture,
        first_row: u32,
    },
    Reweight,
}

#[derive(Default)]
struct SkyRadiometry {
    peak: f32,
    first: f64,
    second: f64,
}
impl SkyRadiometry {
    fn measure(
        [w, h]: [u32; 2],
        pixels: &[[f32; 3]],
        mut upload: impl FnMut([f32; 4]),
    ) -> Result<Self> {
        let mut stats = Self::default();
        let pitch = std::f64::consts::PI / f64::from(h);
        let mut north = 1.;
        for (y, row) in pixels.chunks_exact(w as usize).enumerate() {
            let south = (pitch * (y + 1) as f64).cos();
            let mut sum = 0.;
            let mut squares = 0.;
            for &[r, g, b] in row {
                if [r, g, b].iter().any(|v| !v.is_finite() || *v < 0.) {
                    return Err(invalid("invalid environment radiance"));
                }
                stats.peak = stats.peak.max(r).max(g).max(b);
                upload([r, g, b, 0.]);
                let luma = 0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b);
                sum += luma;
                squares += luma * luma;
            }
            stats.first += (north - south) * sum;
            stats.second += (north - south) * squares;
            north = south;
        }
        Ok(stats)
    }
}

// Two inclusive 14-bit endpoints fit in the mantissa and low exponent
// bits of a finite float. Power-of-two buckets keep the CDF edges exact.
// The marginal index reuses the last channel except for the power row.
// Each extra RGBA column holds four conditional search intervals per row.
fn sky_extent(w: u32, h: u32, limit: u32) -> [u32; 4] {
    let rows = if (4..=16384).contains(&h) {
        1 << h.ilog2()
    } else {
        0
    };
    let columns = if (256..=16384).contains(&w) && w + 33 <= limit {
        // Target a four-texel average search instead of a fixed number
        // of bins. A power of two keeps bucket boundaries exact in FP32.
        let available = (limit - w - 1).min(w) * 4;
        1 << (w / 4).max(128).min(available).ilog2()
    } else {
        0
    };
    [w, h, rows, columns]
}

#[test]
fn sky_search_layout_respects_device_limits() {
    assert_eq!(sky_extent(1, 1, 16384), [1, 1, 0, 0]);
    assert_eq!(sky_extent(257, 7, 289), [257, 7, 4, 0]);
    assert_eq!(sky_extent(257, 7, 290), [257, 7, 4, 128]);
    assert_eq!(sky_extent(8192, 4096, 16384), [8192, 4096, 4096, 2048]);
    assert_eq!(sky_extent(8192, 4096, 8448), [8192, 4096, 4096, 512]);
    assert_eq!(sky_extent(16383, 16384, 16384), [16383, 16384, 16384, 0]);
    assert_eq!(sky_extent(32767, 32768, 32768), [32767, 32768, 0, 0]);
}

// Normalized effective solid angle, E[Y]^2 / E[Y^2]. The BSDF already
// samples the receiver hemisphere. Spend fewer NEE draws on a duplicate
// cosine proposal when narrow highlights carry the incident energy.
fn cosine_weight(first: f64, second: f64, width: u32) -> f32 {
    if second == 0. {
        return 0.25;
    }
    let fraction = first * first / (second * 2. * f64::from(width));
    if fraction < 1. / 64. {
        // The CDF itself still contains a uniform component of this size.
        0.
    } else {
        fraction.min(0.25) as f32
    }
}

#[test]
fn sky_proposal_tracks_concentration_and_is_invariant_to_exposure() {
    assert_eq!(cosine_weight(2., 2., 1), 0.25);
    assert_eq!(cosine_weight(0., 0., 16), 0.25);
    assert_eq!(cosine_weight(2., 16., 1), 0.125);
    assert_eq!(cosine_weight(20., 1600., 1), 0.125);
    assert_eq!(cosine_weight(2., 512., 1), 0.);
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
        let stats = SkyRadiometry::measure([w, h], pixels, |pixel| values.push(pixel))?;
        let input = device.upload([w, h], &values)?;
        let environment = Self::allocate(device, [w, h], &stats)?;
        environment.build_cdf(SkyInput::Panorama(&input), false)?;
        Ok(environment)
    }

    fn allocate(device: &SamplingDevice, [w, h]: [u32; 2], stats: &SkyRadiometry) -> Result<Self> {
        let limit = device.context.capabilities().max_texture_dimension;
        let &SkyRadiometry {
            peak,
            first,
            second,
        } = stats;
        let extent = sky_extent(w, h, limit);
        let table = resident::texture(device, [w + 1 + extent[3] / 4, h])?;
        let cosine_mix = cosine_weight(first, second, w);
        let scale = peak.max(f32::MIN_POSITIVE);
        // "first" omits the common longitude step of 2*pi/w. Keep actual
        // emitter power independent of the CDF used to draw a direction.
        let mean = first / (2. * f64::from(w));
        let (square_scale, cutoff) = if cosine_mix == 0. {
            // Standalone draws mix Y with Y^2 of equal integrated mass.
            // For MIS, remove the broad component sampled by continuation:
            // the incident flux spread over one hemisphere, in scaled units.
            (
                (first * f64::from(scale) / second) as f32,
                (2. * mean / f64::from(scale)) as f32,
            )
        } else {
            (0., 0.)
        };
        Ok(Self {
            device: device.clone(),
            table,
            extent,
            proposal: Rc::new(SkyProposal {
                scale,
                square_scale,
                cutoff,
                compensated: Cell::new(false),
                patches: OnceCell::new(),
            }),
            mean: mean as f32,
            active: peak > 0.,
            cosine_mix,
            rotation: Quat::IDENTITY,
            daylight: None,
        })
    }

    pub(super) fn daylight_sun(&self) -> Option<SolarDisk> {
        self.daylight.as_ref().map(|parts| SolarDisk {
            toward: self.rotation * parts.sun.toward,
            ..parts.sun
        })
    }

    // H30. Residual sky is built only when a hybrid view needs it. The
    // original panorama and its CDF stay available to all other passes.
    pub(super) fn daylight_ambient(&self) -> Result<(&NativeTexture, f32)> {
        let parts = self
            .daylight
            .as_ref()
            .ok_or_else(|| invalid("missing daylight components"))?;
        if parts.ambient.get().is_none() {
            let [w, h, ..] = self.extent;
            let rows: Vec<_> = parts
                .sky_rows
                .iter()
                .map(|&[r, g, b]| [r, g, b, 0.])
                .collect();
            let source = self.device.upload([w, rows.len() as u32 / w], &rows)?;
            let ambient = Self::allocate(&self.device, [w, h], &parts.sky_stats)?;
            ambient.build_cdf(
                SkyInput::Daylight {
                    panorama: &self.table,
                    sky_rows: &source,
                    first_row: parts.first_row,
                },
                false,
            )?;
            let _ = parts.ambient.set(ambient);
        }
        let sky = parts
            .ambient
            .get()
            .ok_or_else(|| invalid("missing daylight sky"))?;
        Ok((&sky.table, (sky.mean / self.mean).clamp(0., 1.)))
    }

    fn build_cdf(&self, input: SkyInput<'_>, compensated: bool) -> Result<()> {
        let [w, h, rows_index, columns] = self.extent;
        let mut cfg = resident::params([w, h]);
        cfg[1][0] = rows_index;
        cfg[1][1] = columns;
        cfg[2][0] = self.proposal.scale.to_bits();
        if compensated {
            cfg[2][2] = self.proposal.cutoff.to_bits();
        } else {
            cfg[2][1] = self.proposal.square_scale.to_bits();
        }
        let mut batch = NativeShaderBatch::new(&self.device.context);
        let (names, define): (&[&str], _) = match input {
            SkyInput::Panorama(_) => (&["radiance"], ""),
            SkyInput::Daylight {
                sky_rows,
                first_row,
                ..
            } => {
                cfg[0][2] = first_row;
                cfg[0][3] = sky_rows.size[1];
                (
                    &["radiance", "ambient_rows"],
                    "#define TI_DAYLIGHT_ROWS 1\n",
                )
            }
            SkyInput::Reweight => (&[], "#define TI_REWEIGHT_SKY 1\n"),
        };
        let settings = batch.buffer(bytemuck::bytes_of(&cfg).to_vec())?;
        let dst = if matches!(input, SkyInput::Reweight) {
            batch.import_texture(&self.table)?
        } else {
            batch.overwrite_texture(&self.table)?
        };
        let rows = resident::build(
            [1, h],
            names,
            define,
            "",
            include_str!("../../../../shaders/sampling/scene/env_rows.hlsli"),
        )?;
        let mut args = vec![settings];
        match input {
            SkyInput::Panorama(panorama) => args.push(batch.import_texture(panorama)?),
            SkyInput::Daylight {
                panorama, sky_rows, ..
            } => {
                args.extend([
                    batch.import_texture(panorama)?,
                    batch.import_texture(sky_rows)?,
                ]);
            }
            SkyInput::Reweight => (),
        }
        args.push(dst);
        batch.record(&rows, &args)?;
        let marginal = resident::build(
            [1, 1],
            &[],
            "",
            "",
            include_str!("../../../../shaders/sampling/scene/env_marginal.hlsli"),
        )?;
        batch.record(&marginal, &[settings, dst])?;
        let _job = batch.submit()?;
        self.proposal.compensated.set(compensated);
        Ok(())
    }

    pub(super) fn distribution(&self, compensated: bool) -> Result<&NativeTexture> {
        if self.proposal.cutoff > 0. && self.proposal.compensated.get() != compensated {
            // Ordered on the same GPU queue as the previous user of the table.
            self.build_cdf(SkyInput::Reweight, compensated)?;
        }
        Ok(&self.table)
    }

    /// Set the absolute map-to-world orientation (quaternion XYZW).
    /// Shares the uploaded radiance and both CDFs. Rotation preserves solid
    /// angle, so the proposal and its inverse PDF need no new weights.
    /// # Errors
    /// The quaternion cannot be normalized.
    pub fn rotated(&self, xyzw: [f32; 4]) -> Result<Self> {
        let q = Quat::from_array(xyzw);
        if !q.length_squared().is_normal() {
            return Err(invalid("invalid environment orientation"));
        }
        Ok(Self {
            rotation: q.normalize(),
            ..self.clone()
        })
    }

    pub(crate) fn on_device(&self, context: &NativeContext) -> bool {
        self.device.context.shares_device(context)
    }

    pub(crate) fn matches(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.table.state, &other.table.state)
            && (self.rotation == other.rotation || self.rotation == -other.rotation)
    }
}
impl GpuLights {
    pub(in crate::native::scene3d) fn set_viewport_environment(
        &mut self,
        environment: Option<GpuEnvironment>,
        fallback: [f32; 3],
    ) -> Result<()> {
        let sky = match environment {
            None if fallback != [0.; 3] => Some(GpuEnvironment::from_latlong(
                &self.base.device,
                [1, 1],
                &[fallback],
            )?),
            other => other,
        };
        self.set_environment(sky)
    }

    pub(super) fn lighting_params(&self, size: [u32; 2]) -> [[u32; 4]; 8] {
        let mut cfg = [[0; 4]; 8];
        cfg[..6].copy_from_slice(&resident::params(size));
        if let Some(env) = &self.extra.environment {
            cfg[6] = env.rotation.to_array().map(f32::to_bits);
            cfg[7] = env.extent;
        }
        cfg
    }

    /// The sky follows all analytic and mesh emitters in public light IDs.
    /// # Errors
    /// The environment was uploaded to another device.
    pub fn set_environment(&mut self, environment: Option<GpuEnvironment>) -> Result<()> {
        if environment
            .as_ref()
            .is_some_and(|e| !e.on_device(&self.base.device.context))
        {
            return Err(invalid("environment belongs to another device"));
        }
        let next = environment.filter(|e| e.active);
        match (&self.extra.environment, &next) {
            (None, None) => return Ok(()),
            (Some(a), Some(b)) if a.matches(b) => return Ok(()),
            (Some(a), Some(b)) if Rc::ptr_eq(&a.table.state, &b.table.state) => {
                // The hierarchy contains only integrated sky power. Move it
                // to a fresh identity so weak history keys reject old lighting
                // without rebuilding any GPU resources for a rotation.
                let prepared = self.extra.prepared.get_mut();
                *prepared = prepared.take().and_then(|(view, set)| {
                    Rc::try_unwrap(set).ok().map(|set| (view, Rc::new(set)))
                });
            }
            _ => {
                self.release_analytic_cache();
                self.extra.invalidate();
            }
        }
        self.extra.environment = next;
        Ok(())
    }
}
