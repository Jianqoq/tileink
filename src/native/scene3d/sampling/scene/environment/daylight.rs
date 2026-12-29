//! Earth daylight for the linear environment and light distributions.
//!
//! Four-band coefficients and atmosphere integration adapted from Blender
//! 5.3.1 `intern/sky/source/sky_multiple_scattering.cpp` (D96).
//! Copyright 2022 Fernando García Liñán and 2011–2025 Blender Authors.
//! SPDX-License-Identifier: MIT. See sky-LICENSE-MIT.txt.
//! The lat-long quadrature, orientation and Tileink integration are local.
use super::{DaylightParts, GpuEnvironment, Result, SamplingDevice, SkyRadiometry, invalid};
use glam::{Vec3, Vec4, vec3, vec4};
use rayon::prelude::*;
use std::{
    cell::OnceCell,
    f32::consts::{PI, TAU},
    ops::Range,
    rc::Rc,
};

/// Parameters for a clear sky on Earth. The local horizon lies in the XZ plane.
///
/// The sky is a light source. It does not add aerial perspective to surfaces.
/// Rotate the resulting environment to use another up axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Daylight {
    /// Unit direction **towards** the solar disk. +Y is the local zenith.
    pub toward_sun: Vec3,
    /// Observer height in metres above sea level, from 1 to 99,999.
    pub altitude_m: f32,
    /// Aerosol concentration relative to the model atmosphere, from 0 to 8.
    pub aerosols: f32,
}
impl Default for Daylight {
    fn default() -> Self {
        Self {
            toward_sun: Vec3::Y,
            altitude_m: 100.,
            aerosols: 1.,
        }
    }
}

const R: f32 = 6371.;
const H: f32 = 100.;
const STEPS: u32 = 64;
const WIDTH: usize = 256;
const HEIGHT: usize = 64;
const PHASE: f32 = 0.25 / PI;
// Spectral samples at 630, 560, 490 and 430 nm (Blender, D96).
const SOLAR: Vec4 = vec4(1.679, 1.828, 1.986, 1.307);
const RAYLEIGH: Vec4 = vec4(6.605e-3, 1.067e-2, 1.842e-2, 3.156e-2);
const OZONE: Vec4 = vec4(3.472e-25, 3.914e-25, 1.349e-25, 1.103e-26);
const AEROSOL_LOSS: Vec4 = vec4(2.8722e-24, 4.6168e-24, 7.9706e-24, 1.3578e-23);
const AEROSOL_SCATTER: Vec4 = vec4(1.5908e-22, 1.7711e-22, 2.0942e-22, 2.4033e-22);

fn rgb(l: Vec4) -> Vec3 {
    let xyz = vec3(53.386_917, 22.981_337, 0.) * l.x
        + vec3(43.904_846, 71.347_79, 0.102_506_87) * l.y
        + vec3(1.613_727_8, 18.422_96, 31.742_92) * l.z
        + vec3(20.762_669, 2.361_421_3, 110.480_095) * l.w;
    // CIE XYZ (D65) to linear sRGB, W3C CSS Color 4, sample math.
    (vec3(3.240_97, -0.969_243_65, 0.055_630_08) * xyz.x
        + vec3(-1.537_383_2, 1.875_967_5, -0.203_976_96) * xyz.y
        + vec3(-0.498_610_76, 0.041_555_06, 1.056_971_5) * xyz.z)
        .max(Vec3::ZERO)
}

// Tangent and near-vertical rays must agree on the horizon. Use altitude
// measured from the planet directly to avoid cancelling two squared radii.
fn exit_height(h: f32, mu: f32, ground: bool) -> f32 {
    let projection = (R + h) * mu;
    let d = h * (2. * R + h);
    if ground && projection < 0. && projection * projection >= d {
        return d / (-projection + (projection * projection - d).sqrt());
    }
    let top = (H - h) * (2. * R + H + h);
    let root = (projection * projection + top).sqrt();
    if projection > 0. {
        top / (root + projection)
    } else {
        root - projection
    }
}
fn height_at(h: f32, mu: f32, t: f32) -> f32 {
    let d = h * (2. * R + h) + t * (2. * (R + h) * mu + t);
    d.max(0.) / (R + (R * R + d).max(0.).sqrt())
}
impl Daylight {
    fn validate(self) -> Result<()> {
        if !self.toward_sun.is_normalized()
            || !(1.0..=99999.).contains(&self.altitude_m)
            || !(0.0..=8.).contains(&self.aerosols)
        {
            return Err(invalid("invalid Earth daylight parameters"));
        }
        Ok(())
    }
    fn coefficients(self, h: f32) -> (Vec4, Vec4, Vec4) {
        let air = RAYLEIGH * (-0.077_719_71 * h.powf(1.163_642_4)).exp();
        let logh = h.max(1e-4).ln();
        let ozone = OZONE
            * (334.5 * 3.785_474e20 * (-(logh - 3.222_61).powi(2) * 5.555_555_3 - logh).exp());
        let dust = self.aerosols * (1.3681e20 * (-h / 0.73).exp() + 2e6);
        let aerosol = AEROSOL_SCATTER * dust;
        (air, aerosol, air + aerosol + ozone + AEROSOL_LOSS * dust)
    }
    fn transmission(self, h: f32, mu: f32) -> Vec4 {
        let dt = exit_height(h, mu, false) / STEPS as f32;
        let mut tau = Vec4::ZERO;
        for i in 0..STEPS {
            let altitude = height_at(h, mu, (i as f32 + 0.5) * dt);
            tau += self.coefficients(altitude).2 * dt;
        }
        (-tau).exp()
    }
}

struct AtmosphereTable {
    sky: Daylight,
    transmission: Vec<Vec4>,
}
impl AtmosphereTable {
    fn new(sky: Daylight) -> Self {
        let transmission = (0..WIDTH * HEIGHT)
            .into_par_iter()
            .map(|i| {
                let h = H * (i / WIDTH) as f32 / (HEIGHT - 1) as f32;
                let mu = 2. * (i % WIDTH) as f32 / (WIDTH - 1) as f32 - 1.;
                sky.transmission(h, mu)
            })
            .collect();
        Self { sky, transmission }
    }
    fn lookup(&self, h: f32, mu: f32) -> Vec4 {
        let x = (mu * 0.5 + 0.5).clamp(0., 1.) * (WIDTH - 1) as f32;
        let y = (h / H).clamp(0., 1.) * (HEIGHT - 1) as f32;
        let x0 = x as usize;
        let x1 = (x0 + 1).min(WIDTH - 1);
        let y0 = y as usize;
        let row = |j: usize| {
            self.transmission[j * WIDTH + x0].lerp(self.transmission[j * WIDTH + x1], x.fract())
        };
        row(y0).lerp(row((y0 + 1).min(HEIGHT - 1)), y.fract())
    }

    // The analytical fit models multiple scattering in Earth's atmosphere.
    // It is not valid for arbitrary planetary compositions or terrain.
    fn multiple(&self, h: f32, mu: f32) -> Vec4 {
        let omega = TAU * (1. - (1. - (R / (R + h)).powi(2)).max(0.).sqrt());
        let vertical = self.lookup(0., 1.) / self.lookup(h, 1.).max(Vec4::splat(1e-16));
        let reflected = self.lookup(0., mu) * vertical * (PHASE * omega * 0.3 / PI * mu.max(0.));
        let scatter = 0.02 / (1. + 5. * (-17.92 * mu).exp());
        reflected + scatter * vec4(0.217, 0.347, 0.594, 1.)
    }
    fn sky_radiance(&self, up_cos: f32, sun_cos: f32) -> Vec3 {
        let h = self.sky.altitude_m * 0.001;
        let dt = exit_height(h, up_cos, true) / STEPS as f32;
        let pr = PHASE * 0.75 * (1. + sun_cos * sun_cos);
        let g = 0.8;
        let k = 1. + g * g - 2. * g * sun_cos;
        let pm = PHASE * (1. - g * g) / (k * k.sqrt());
        let mut tr = Vec4::ONE;
        let mut sum = Vec4::ZERO;
        for i in 0..STEPS {
            let t = (i as f32 + 0.5) * dt;
            let a = height_at(h, up_cos, t);
            let mu = ((R + h) * self.sky.toward_sun.y + t * sun_cos) / (R + a);
            let (air, aerosol, ext) = self.sky.coefficients(a);
            let to_sun = self.lookup(a, mu);
            let ms = self.multiple(a, mu);
            let source = air * (pr * to_sun + ms) + aerosol * (pm * to_sun + ms);
            let segment = (-ext * dt).exp();
            // Use the limit at low optical depths instead of subtracting
            // two nearly equal values of the transmittance.
            let length = Vec4::select(
                (ext * dt).cmplt(Vec4::splat(1e-3)),
                dt * (Vec4::ONE - 0.5 * dt * ext),
                (Vec4::ONE - segment) / ext.max(Vec4::splat(1e-16)),
            );
            sum += tr * source * length;
            tr *= segment;
        }
        rgb(SOLAR * sum)
    }
}

const RADIUS: f32 = 0.009_512_044 / 2.;

#[derive(Clone, Copy)]
pub(in super::super) struct SolarDisk {
    pub toward: Vec3,
    pub irradiance: Vec3,
    pub radius: f32,
}

fn horizon(altitude_km: f32) -> f32 {
    -(R / (R + altitude_km)).acos()
}

// Retain only the original rows the solar disk can modify. A partially
// visible disk keeps its baked sampling domain across sunrise/sunset.
fn complete_sun_rows(model: Daylight, h: u32) -> Option<Range<u32>> {
    let elevation = model.toward_sun.y.clamp(-1., 1.).asin();
    if elevation - RADIUS < horizon(model.altitude_m * 0.001) {
        return None;
    }
    let row = |e| (((0.5 - e / PI) * h as f32) as u32).min(h - 1);
    // One guard row accounts for the floating-point direction-to-texel map.
    Some(row(elevation + RADIUS).saturating_sub(1)..(row(elevation - RADIUS) + 2).min(h))
}

// Distribute energy over the lat-long texels subtended by the sun.
// Equal-solid-angle samples on the cap avoid large errors from a sun
// centre falling exactly on a texel edge. Centre and rim follow the same
// atmosphere. Limb darkening follows Cycles' solar disk convention.
fn add_sun(model: Daylight, w: usize, h: usize, pixels: &mut [[f32; 3]]) -> Vec3 {
    let vertical = model.altitude_m * 0.001;
    let sun = model.toward_sun;
    let elevation = sun.y.clamp(-1., 1.).asin();
    let horizon = horizon(vertical);
    if elevation + RADIUS < horizon {
        return Vec3::ZERO;
    }
    let low = model.transmission(vertical, (elevation - RADIUS).sin());
    let high = model.transmission(vertical, (elevation + RADIUS).sin());
    let (tangent, bitangent) = sun.any_orthonormal_pair();
    const RINGS: u32 = 64;
    const SECTORS: u32 = 256;
    let cap = 2. * (0.5 * RADIUS).sin().powi(2);
    let mut normal_power = glam::DVec3::ZERO;
    for j in 0..RINGS {
        let f = (j as f32 + 0.5) / (RINGS as f32);
        let axial = f * cap;
        let r = (axial * (2. - axial)).sqrt();
        let limb = 0.4 + 0.6 * (1. - f).sqrt();
        for k in 0..SECTORS {
            let a = TAU * ((k as f32 + j as f32 * 0.618_034) / SECTORS as f32);
            let (sn, cs) = a.sin_cos();
            let d = sun * (1. - axial) + r * (tangent * cs + bitangent * sn);
            let e = d.y.clamp(-1., 1.).asin();
            if e < horizon {
                continue;
            }
            let u = (d.z.atan2(d.x) / TAU).rem_euclid(1.);
            let x = (u * w as f32) as usize % w;
            let y = (((0.5 - e / PI) * h as f32) as usize).min(h - 1);
            let t = (e - elevation) / (2. * RADIUS) + 0.5;
            let energy = rgb(SOLAR * low.lerp(high, t.clamp(0., 1.))) * limb;
            normal_power += energy.as_dvec3() * f64::from(1. - axial);
            let pixel = &mut pixels[y * w + x];
            let pitch = PI / h as f32;
            let area =
                (TAU / w as f32) * 2. * (pitch * 0.5).sin() * ((y as f32 + 0.5) * pitch).sin();
            *pixel = (Vec3::from(*pixel) + energy / (area * (SECTORS * RINGS) as f32)).to_array();
        }
    }
    (normal_power / f64::from(SECTORS * RINGS)).as_vec3()
}

impl Daylight {
    /// Build one linear panorama for camera rays, specular paths and light
    /// selection. The RGB values use the four-band solar irradiance without
    /// a display transform. Bake again when the atmospheric state or elevation
    /// changes. Use [`GpuEnvironment::rotated`] for azimuth and world orientation.
    ///
    /// # Errors
    /// Rejects invalid parameters or GPU allocation and upload failures.
    pub fn bake(self, device: &SamplingDevice) -> Result<GpuEnvironment> {
        self.validate()?;
        let [w, h] = [2048u32, 1024u32];
        let mut pixels = self.sky_pixels(w as usize, h as usize);
        let day = if let Some(rows) = complete_sun_rows(self, h) {
            let sky_rows = pixels[(rows.start * w) as usize..(rows.end * w) as usize].into();
            let stats = SkyRadiometry::measure([w, h], &pixels, |_| ())?;
            let irradiance = add_sun(self, w as usize, h as usize, &mut pixels);
            (irradiance.max_element() > 0. && stats.peak > 0.).then(|| {
                Rc::new(DaylightParts {
                    sun: SolarDisk {
                        toward: self.toward_sun,
                        irradiance,
                        radius: RADIUS,
                    },
                    first_row: rows.start,
                    sky_rows,
                    sky_stats: stats,
                    ambient: OnceCell::new(),
                })
            })
        } else {
            add_sun(self, w as usize, h as usize, &mut pixels);
            None
        };
        let mut env = GpuEnvironment::from_latlong(device, [w, h], &pixels)?;
        env.daylight = day;
        Ok(env)
    }
    fn sky_pixels(self, w: usize, h: usize) -> Vec<[f32; 3]> {
        let table = AtmosphereTable::new(self);
        let mut pixels = vec![[0.; 3]; w * h];
        let azimuths = (0..w)
            .map(|x| {
                let phi = (x as f32 + 0.5) * TAU / w as f32;
                self.toward_sun.x * phi.cos() + self.toward_sun.z * phi.sin()
            })
            .collect::<Vec<_>>();
        pixels.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            let (sin, cos) = ((y as f32 + 0.5) * PI / h as f32).sin_cos();
            for (pixel, &horiz) in row.iter_mut().zip(&azimuths) {
                *pixel = table
                    .sky_radiance(cos, (cos * self.toward_sun.y + sin * horiz).clamp(-1., 1.))
                    .to_array();
            }
        });
        pixels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daylight_checks_inputs_and_attenuation() {
        let clear = Daylight::default();
        for bad in [
            Daylight {
                toward_sun: Vec3::ZERO,
                ..clear
            },
            Daylight {
                altitude_m: 0.,
                ..clear
            },
            Daylight {
                aerosols: f32::NAN,
                ..clear
            },
        ] {
            assert!(bad.validate().is_err());
        }
        let zenith = clear.transmission(0.1, 1.);
        let low = clear.transmission(0.1, 0.05);
        assert!(zenith.cmpgt(low).all() && zenith.cmple(Vec4::ONE).all());
        let hazy = Daylight {
            aerosols: 4.,
            ..clear
        };
        assert!(low.cmpgt(hazy.transmission(0.1, 0.05)).all());
        assert!(low.x > low.w && low.w >= 0.);
        let table = AtmosphereTable::new(clear);
        let sky = table.sky_radiance(0.5, 0.5);
        let nadir = table.sky_radiance(-1., -1.);
        assert!(sky.is_finite() && sky.cmpgt(nadir).all());
        assert!(nadir.is_finite() && nadir.min_element() >= 0.);
    }

    #[test]
    fn daylight_disc_conserves_power_at_seam_and_hides_below_horizon() {
        let sky = Daylight {
            toward_sun: vec3(1., 0.3, 0.).normalize(),
            ..Daylight::default()
        };
        let w = 256;
        let h = w / 2;
        let mut pixels = vec![[0.; 3]; w * h];
        let projected = add_sun(sky, w, h, &mut pixels);
        let energy = |i: usize| {
            let pitch = PI / h as f32;
            (0..h)
                .map(|y| {
                    Vec3::from(pixels[y * w + i])
                        * (TAU / w as f32)
                        * ((y as f32 * pitch).cos() - ((y + 1) as f32 * pitch).cos())
                })
                .sum::<Vec3>()
        };
        let total = energy(0) + energy(w - 1);
        // Integral of 0.4 + 0.6 sqrt(1 - r²) on a unit disc.
        let expected = rgb(SOLAR * sky.transmission(0.1, sky.toward_sun.y)) * 0.8;
        assert!(((total / expected) - Vec3::ONE).abs().max_element() < 0.01);
        assert!(((projected / total) - Vec3::ONE).abs().max_element() < 1e-4);
        assert!(((energy(0) / total) - Vec3::splat(0.5)).abs().max_element() < 0.01);
        pixels.fill([0.; 3]);
        add_sun(
            Daylight {
                toward_sun: -Vec3::Y,
                ..sky
            },
            w,
            h,
            &mut pixels,
        );
        assert!(pixels.iter().all(|p| *p == [0.; 3]));
    }

    #[test]
    fn daylight_split_retains_all_solar_rows() {
        let [w, h] = [256, 128];
        for toward_sun in [
            Vec3::Y,
            vec3(1., 0.3, 0.).normalize(),
            vec3(-0.01, 0.12, 1.).normalize(),
        ] {
            let day = Daylight {
                toward_sun,
                ..Daylight::default()
            };
            let rows = complete_sun_rows(day, h).unwrap();
            let mut pixels = vec![[0.; 3]; (w * h) as usize];
            let irradiance = add_sun(day, w as usize, h as usize, &mut pixels);
            assert!(irradiance.min_element() > 0.);
            assert!(rows.end - rows.start <= 4);
            for (i, row) in pixels.chunks_exact(w as usize).enumerate() {
                assert!(rows.contains(&(i as u32)) || row.iter().all(|&p| p == [0.; 3]));
            }
        }
        let day = Daylight {
            altitude_m: 1.,
            toward_sun: Vec3::X,
            ..Daylight::default()
        };
        assert!(complete_sun_rows(day, h).is_none());
        let mut pixels = vec![[0.; 3]; (w * h) as usize];
        assert!(add_sun(day, w as usize, h as usize, &mut pixels).max_element() > 0.);
    }
}
