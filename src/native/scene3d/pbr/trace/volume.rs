//! Budgeted diffuse global illumination. A complete probe stores incident
//! radiance, six diffuse lobes and six normalized distance moments. A sweep
//! samples the previous one, so light cannot propagate faster along +X.
use super::*;
use crate::scene3d::pbr::probes::DYNAMIC_TEXELS as STRIDE;
use std::f32::consts::PI;
const AXES: [Vec3; 6] = [
    Vec3::X,
    Vec3::NEG_X,
    Vec3::Y,
    Vec3::NEG_Y,
    Vec3::Z,
    Vec3::NEG_Z,
];

pub struct Volume {
    min: Vec3,
    max: Vec3,
    side: usize,
    cursor: usize,
    samples: Vec<(Vec3, f32)>,
    current: Vec<[f32; 4]>,
    previous: Vec<[f32; 4]>,
}
impl Volume {
    /// # Errors
    /// Requires a finite non-empty box and 2–8 probes per axis.
    pub fn new(min: Vec3, max: Vec3, side: u32) -> Result<Self, NativeError> {
        if !(2..=8).contains(&side) || !min.cmplt(max).all() || !(max - min).length().is_finite() {
            return Err(invalid("invalid probe volume"));
        }
        let current = vec![[0.; 4]; STRIDE * side.pow(3) as usize];
        Ok(Self {
            min,
            max,
            side: side as usize,
            cursor: 0,
            samples: rays(),
            previous: current.clone(),
            current,
        })
    }
    #[must_use]
    pub fn grid(&self, diffuse: f32, reflections: f32) -> ProbeGrid<'_> {
        ProbeGrid {
            min: self.min,
            max: self.max,
            side: self.side as u32,
            texels: &self.current,
            diffuse,
            reflections,
        }
    }
    fn bounce(&self, point: Vec3, n: Vec3) -> Vec3 {
        let last = self.side - 1;
        let q =
            ((point - self.min) / (self.max - self.min)).clamp(Vec3::ZERO, Vec3::ONE) * last as f32;
        let mut energy = Vec3::ZERO;
        let mut total = 0.;
        let base = q.floor().min(Vec3::splat((last - 1) as f32));
        let get = |p: Vec3| p.x as usize + self.side * (p.y as usize + self.side * p.z as usize);
        for i in 0..8 {
            let p = base + Vec3::new((i & 1) as f32, ((i >> 1) & 1) as f32, ((i >> 2) & 1) as f32);
            let f = Vec3::ONE - (p - q).abs();
            let data = &self.previous[get(p) * STRIDE..];
            let delta = (q - p) * (self.max - self.min) / last as f32;
            let w = f.x * f.y * f.z * visibility(data, delta, (self.max - self.min).length(), n);
            total += w;
            for (j, axis) in AXES.iter().enumerate() {
                energy += Vec3::from_slice(&data[384 + j]) * n.dot(*axis).max(0.).powi(2) * w;
            }
        }
        energy / total.max(1e-4)
    }
    /// Cast up to one sweep. Misses leave coverage for the view's sky.
    /// The budget counts entire probes to avoid partially updated lobes.
    pub fn update(&mut self, scene: &Scene<'_>, lights: &[Light], budget: usize) {
        let count = self.side.pow(3);
        for _ in 0..budget.min(count) {
            let id = self.cursor;
            let p = Vec3::new(
                (id % self.side) as f32,
                (id / self.side % self.side) as f32,
                (id / self.side.pow(2)) as f32,
            );
            let o = self.min + (self.max - self.min) * p / (self.side - 1) as f32;
            let span = (self.max - self.min).length();
            let mut incident = [Vec4::ZERO; 6];
            let mut moments = [glam::Vec2::ZERO; 6];
            let mut weights = [0.; 6];
            let offset = id * STRIDE;
            for (index, &(d, area)) in self.samples.iter().enumerate() {
                let (distance, ray) = if let Some(hit) = scene.hit(o, d, f32::INFINITY) {
                    let distance = (hit.t / span).min(1.);
                    let n = hit.normal;
                    let origin = o + d * hit.t + n * (span * 0.00001);
                    let mat = hit.material;
                    let color = Vec3::from_slice(&mat.color);
                    let radiance = if mat.workflow == Workflow::Unlit {
                        color
                    } else {
                        let mut incoming = self.bounce(origin, n);
                        for &light in lights {
                            if let Some((l, range, power)) = sample(light, origin) {
                                let cos = l.dot(n);
                                if cos > 0. && !scene.blocked(origin, l, range) {
                                    incoming += power * (cos / PI);
                                }
                            }
                        }
                        Vec3::from(mat.emissive) * mat.emissive_strength
                            + incoming * color * (1. - mat.metallic)
                    };
                    (
                        distance,
                        radiance.clamp(Vec3::ZERO, Vec3::splat(65504.)).extend(1.),
                    )
                } else {
                    (1., Vec4::ZERO)
                };
                self.current[offset + index] = ray.to_array();
                for (j, axis) in AXES.iter().enumerate() {
                    let w = area * axis.dot(d).max(0.);
                    incident[j] += ray * w;
                    weights[j] += w;
                    moments[j] += glam::vec2(distance, distance * distance) * w;
                }
            }
            for j in 0..6 {
                self.current[offset + 384 + j] = (incident[j] / weights[j])
                    .clamp(Vec4::ZERO, Vec4::new(65504., 65504., 65504., 1.))
                    .to_array();
                let m = moments[j] / weights[j];
                self.current[offset + 390 + j] = [m.x, m.y, 0., 1.];
            }
            self.cursor = (id + 1) % count;
            if self.cursor == 0 {
                self.previous.copy_from_slice(&self.current);
            }
        }
    }
}
// Blend all six distance lobes continuously. A dominant-axis switch
// created a visible seam near diagonals. The receiver's back hemisphere
// must not import radiance from a probe across a thin wall.
fn visibility(data: &[[f32; 4]], delta: Vec3, span: f32, normal: Vec3) -> f32 {
    let distance = delta.length();
    let dir = delta / distance.max(1e-10);
    let mut moments = Vec4::ZERO;
    for axis in 0..3 {
        let tap = data[390 + axis * 2 + usize::from(delta[axis] < 0.)];
        moments += Vec4::from(tap) * dir[axis].powi(2);
    }
    if distance < 1e-10 {
        return data[390][3];
    }
    let excess = (distance / span - moments.x).max(0.);
    let variance = (moments.y - moments.x * moments.x).max(1e-6);
    let facing = (1. - dir.dot(normal)).max(0.) * 0.5;
    (variance / (variance + excess * excess)).powi(3) * moments.w * facing * facing
}
#[test]
fn probe_visibility_rejects_backfaces_and_crosses_diagonal_continuously() {
    let mut data = [[1.; 4]; STRIDE];
    data[390] = [0.1, 0.01, 0., 1.];
    let sample = |d| visibility(&data, d, 2., Vec3::Z);
    assert_eq!(sample(Vec3::Z), 0.);
    assert_eq!(sample(Vec3::NEG_Z), 1.);
    assert_eq!(sample(Vec3::ZERO), 1.);
    assert!(sample(Vec3::X) < 1.0e-6);
    assert!(
        (sample(Vec3::new(1., 0.99999, 0.)) - sample(Vec3::new(1., 1.00001, 0.))).abs() < 0.0001
    );
}
fn rays() -> Vec<(Vec3, f32)> {
    let mut result = Vec::with_capacity(384);
    for axis in AXES {
        let up = if axis.y == 0. { Vec3::Y } else { Vec3::Z };
        for y in 0..8 {
            for x in 0..8 {
                let ray =
                    axis + axis.cross(up) * ((x as f32 - 3.5) / 4.) - up * ((y as f32 - 3.5) / 4.);
                let len = ray.length();
                result.push((ray / len, len.powi(-3)));
            }
        }
    }
    result
}
pub(super) fn sample(light: Light, p: Vec3) -> Option<(Vec3, f32, Vec3)> {
    match light {
        Light::Directional { toward, irradiance } => {
            Some((toward.try_normalize()?, f32::INFINITY, irradiance))
        }
        Light::Point {
            position,
            intensity,
            range,
        }
        | Light::Spot {
            position,
            intensity,
            range,
            ..
        } => {
            let delta = position - p;
            let dist = delta.length();
            if dist >= range || dist <= 1e-6 {
                return None;
            }
            let l = delta / dist;
            let mut power =
                intensity * (1. - (dist / range).powi(4)).max(0.).powi(2) / dist.powi(2);
            if let Light::Spot {
                axis, inner, outer, ..
            } = light
            {
                let t = ((-l.dot(axis.try_normalize()?) - outer.cos())
                    / (inner.cos() - outer.cos()))
                .clamp(0., 1.);
                power *= t * t;
            }
            Some((l, dist, power))
        }
    }
}
