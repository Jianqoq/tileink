//! Offline-friendly split-sum IBL. The CPU result is device independent, so
//! editors can decode and integrate on a worker before a single GPU upload.
use super::{
    ComputeBatch, NativeContext, NativeError, NativeSubmission, NativeTexture, ShaderTextureFormat,
    invalid,
};
use glam::Vec3;
use std::f32::consts::{PI, TAU};

const WIDTH: usize = 512;
const HEIGHT: usize = 256;
const SAMPLES: u32 = 256;
const LOOKUP: usize = 64;

/// Linear RGB, world +Y up. A single float atlas holds a latitude-longitude
/// panorama, five GGX convolutions, diffuse irradiance / pi and the BRDF LUT.
#[derive(Clone)]
pub struct EnvironmentMap {
    // A camera export retains the immutable panorama after the editor
    // has switched environments, without copying its filtered levels.
    atlas: std::sync::Arc<[[f32; 4]]>,
}
/// A prepared environment can be shared across views on the same device.
pub struct Environment(pub(super) NativeTexture);

fn direction(u: f32, v: f32) -> Vec3 {
    let (s, c) = (PI * v).sin_cos();
    let (z, x) = (TAU * (u - 0.5)).sin_cos();
    Vec3::new(s * x, c, s * z)
}
fn read(pixels: &[[f32; 4]], d: Vec3) -> Vec3 {
    let x = (d.z.atan2(d.x) / TAU + 0.5) * WIDTH as f32 - 0.5;
    let y = (d.y.clamp(-1., 1.).acos() / PI * HEIGHT as f32 - 0.5).clamp(0., (HEIGHT - 1) as f32);
    let x0 = (x.floor() as i32).rem_euclid(WIDTH as i32) as usize;
    let y0 = y as usize;
    let row = |j: usize| {
        let pixel = |i: usize| Vec3::from_slice(&pixels[j * WIDTH + i]);
        pixel(x0).lerp(pixel((x0 + 1) % WIDTH), x - x.floor())
    };
    row(y0).lerp(row((y0 + 1).min(HEIGHT - 1)), y.fract())
}
// Hammersley points. Local +Z follows the environment lobe axis.
fn samples(roughness: Option<f32>) -> Vec<Vec3> {
    (0..SAMPLES)
        .map(|i| {
            let xi = (i as f32 + 0.5) / SAMPLES as f32;
            let phi = TAU * i.reverse_bits() as f32 / (1_u64 << 32) as f32;
            let z = roughness.map_or_else(
                || (1. - xi).sqrt(),
                |r| ((1. - xi) / (1. + (r.powi(4) - 1.) * xi)).sqrt(),
            );
            let radius = (1. - z * z).max(0.).sqrt();
            Vec3::new(phi.cos() * radius, phi.sin() * radius, z)
        })
        .collect()
}
fn integrate_brdf(nv: f32, r: f32, half: &[Vec3]) -> [f32; 4] {
    let v = Vec3::new((1. - nv * nv).sqrt(), 0., nv);
    let a2 = r.powi(4);
    let root = |x: f32| (x * x * (1. - a2) + a2).sqrt();
    let mut lut = [0.; 4];
    for &h in half {
        let vh = v.dot(h).max(0.);
        let nl = 2. * vh * h.z - nv;
        if nl > 0. {
            let g = 2. * nl * vh / (h.z * (nl * root(nv) + nv * root(nl)));
            let f = (1. - vh).powi(5);
            lut[0] += (1. - f) * g / SAMPLES as f32;
            lut[1] += f * g / SAMPLES as f32;
        }
    }
    lut
}
impl EnvironmentMap {
    /// Area-filter a linear equirectangular HDR panorama and integrate once.
    /// # Errors
    /// Rejects invalid extents, negative or non-finite radiance and overflow.
    pub fn integrate([w, h]: [u32; 2], pixels: &[[f32; 3]]) -> Result<Self, NativeError> {
        if w == 0
            || h == 0
            || u64::from(w) * u64::from(h) != pixels.len() as u64
            || pixels.iter().flatten().any(|x| !(0.0..=65504.).contains(x))
        {
            return Err(invalid(
                "expected finite non-negative RGB environment radiance",
            ));
        }
        let (w, h) = (w as usize, h as usize);
        let mut atlas = vec![[0.; 4]; WIDTH * WIDTH];
        // Integrate exact pixel overlaps so narrow bright emitters survive reduction.
        for y in 0..HEIGHT {
            let (y0, y1) = (y * h, (y + 1) * h);
            for x in 0..WIDTH {
                let (x0, x1) = (x * w, (x + 1) * w);
                let mut rgb = Vec3::ZERO;
                for j in y0 / HEIGHT..y1.div_ceil(HEIGHT) {
                    let dy = ((j + 1) * HEIGHT).min(y1) - (j * HEIGHT).max(y0);
                    for i in x0 / WIDTH..x1.div_ceil(WIDTH) {
                        let dx = ((i + 1) * WIDTH).min(x1) - (i * WIDTH).max(x0);
                        rgb += Vec3::from(pixels[j * w + i]) * (dx * dy) as f32;
                    }
                }
                atlas[y * WIDTH + x] = (rgb / (w * h) as f32).extend(1.).to_array();
            }
        }
        for level in 1..=6 {
            let diffuse = level == 6;
            let width = if diffuse { 64 } else { WIDTH >> level };
            let origin = if diffuse {
                HEIGHT * WIDTH + 256
            } else {
                (WIDTH - width) * WIDTH
            };
            let mut kernel = samples((!diffuse).then_some(level as f32 / 5.));
            if !diffuse {
                for h in &mut kernel {
                    *h = 2. * h.z * *h - Vec3::Z;
                }
                kernel.retain(|v| v.z > 0.);
            }
            let weight = |v: &Vec3| if diffuse { 1. } else { v.z };
            let normalization = kernel.iter().map(weight).sum::<f32>();
            for y in 0..width / 2 {
                for x in 0..width {
                    let n = direction(
                        (x as f32 + 0.5) / width as f32,
                        (2. * y as f32 + 1.) / width as f32,
                    );
                    let t = if n.y.abs() > 0.999 { Vec3::X } else { Vec3::Y }
                        .cross(n)
                        .normalize();
                    let b = n.cross(t);
                    let mut sum = Vec3::ZERO;
                    for d in &kernel {
                        sum += read(&atlas, t * d.x + b * d.y + n * d.z) * weight(d);
                    }
                    atlas[origin + y * WIDTH + x] = (sum / normalization).extend(1.).to_array();
                }
            }
        }
        for y in 0..LOOKUP {
            let r = (y as f32 + 0.5) / LOOKUP as f32;
            let half = samples(Some(r));
            for x in 0..LOOKUP {
                let nv = (x as f32 + 0.5) / LOOKUP as f32;
                atlas[(HEIGHT + y) * WIDTH + 320 + x] = integrate_brdf(nv, r, &half);
            }
        }
        Ok(Self {
            atlas: atlas.into(),
        })
    }
    /// Upload the float atlas once. Retire the returned receipt after submission.
    /// # Errors
    /// Propagates allocation, recording and device errors.
    pub fn upload(
        &self,
        ctx: &NativeContext,
    ) -> Result<(Environment, NativeSubmission), NativeError> {
        let texture = ctx.create_texture_format(
            [WIDTH as u32; 2],
            1,
            false,
            ShaderTextureFormat::Rgba32Float,
        )?;
        let batch =
            ComputeBatch::with_texture_upload(&texture, bytemuck::cast_slice(&self.atlas).to_vec())
                .map_err(NativeError::Recording)?;
        let receipt = ctx.submit_compute(&batch)?;
        Ok((Environment(texture), receipt))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn constant_radiance_survives_all_levels_and_grazing_lookup() {
        assert!(EnvironmentMap::integrate([2, 1], &[[0.; 3]]).is_err());
        assert!(EnvironmentMap::integrate([1, 1], &[[f32::NAN; 3]]).is_err());
        let map = EnvironmentMap::integrate([3, 1], &[[8., 1., 0.25]; 3]).unwrap();
        for offset in [
            0,
            256 * 512,
            384 * 512,
            448 * 512,
            480 * 512,
            496 * 512,
            256 * 512 + 256,
        ] {
            assert!((map.atlas[offset][0] - 8.).abs() < 1e-4);
        }
        let lookup = |x: usize, y: usize| map.atlas[(256 + y) * WIDTH + 320 + x];
        assert!(lookup(63, 0)[0] > 0.99);
        assert!(lookup(0, 0)[1] > 0.85);
        assert!(lookup(63, 63)[0] < 0.5);
    }
}
