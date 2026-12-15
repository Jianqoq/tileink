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
    energy: gpu::SourceEnergy,
    changed: bool,
    last: Vec<(u64, Mat4)>,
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
            energy: gpu::SourceEnergy::default(),
            changed: false,
            last: vec![],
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
        let energy = gpu::SourceEnergy::measure(scene, lights);
        let poses = scene
            .0
            .items
            .iter()
            .map(|p| (p.mesh.1, p.inverse))
            .collect::<Vec<_>>();
        let mut gain = energy.history_gain(self.energy);
        for _ in 0..budget.min(count) {
            if self.cursor == 0 {
                self.changed = poses != self.last;
                self.last.clone_from(&poses);
            }
            let id = self.cursor;
            let p = Vec3::new(
                (id % self.side) as f32,
                (id / self.side % self.side) as f32,
                (id / self.side.pow(2)) as f32,
            );
            let o = self.min + (self.max - self.min) * p / (self.side - 1) as f32;
            let span = (self.max - self.min).length();
            let mut incident = [Vec4::ZERO; 6];
            let mut moments = [Vec3::ZERO; 6];
            let mut weights = [0.; 6];
            let mut depth_weights = [0.; 6];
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
                        let mut incoming = gain * self.bounce(origin, n);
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
                    let radiance = if self.changed {
                        let old = self.previous[offset + index];
                        let moments = self.previous[offset + 390 + index / 64];
                        let bound = radiance * 0.08;
                        radiance
                            + (Vec3::from_slice(&old) * gain - radiance).clamp(-bound, bound)
                                * (0.375 * old[3] * history_support(moments, distance))
                    } else {
                        radiance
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
                    let weight = w * axis.dot(d).powi(12);
                    depth_weights[j] += weight;
                    moments[j] += Vec3::new(distance, distance * distance, ray.w) * weight;
                }
            }
            for j in 0..6 {
                self.current[offset + 384 + j] = (incident[j] / weights[j])
                    .clamp(Vec4::ZERO, Vec4::new(65504., 65504., 65504., 1.))
                    .to_array();
                let m = moments[j] / depth_weights[j];
                self.current[offset + 390 + j] = [m.x, m.y, m.z.clamp(0., 1.), 1.];
            }
            self.cursor = (id + 1) % count;
            if self.cursor == 0 {
                self.previous.copy_from_slice(&self.current);
                self.energy = energy;
                gain = Vec3::ONE;
            }
        }
    }
}
// A miss contributes (1,1) to the pooled moments. Remove that known
// point mass before estimating the spread of actual blocker distances.
fn blocker(m: [f32; 4]) -> [f32; 2] {
    if m[2] <= 1e-4 {
        return [m[0], m[1]];
    }
    let miss = 1. - m[2];
    [m[0], m[1]].map(|v| ((v - miss) / m[2]).clamp(0., 1.))
}
fn history_support(m: [f32; 4], d: f32) -> f32 {
    let m = blocker(m);
    let e = (d - m[0]).powi(2);
    let variance = (m[1] - m[0] * m[0]).max(1e-6);
    (1. - e / (9. * variance)).clamp(0., 1.)
}
// Blend all six distance lobes continuously. A dominant-axis switch
// created a visible seam near diagonals. The receiver's back hemisphere
// must not import radiance from a probe across a thin wall.
fn visibility(data: &[[f32; 4]], delta: Vec3, span: f32, normal: Vec3) -> f32 {
    let distance = delta.length();
    let dir = delta / distance.max(1e-10);
    let mut moments = Vec4::ZERO;
    let mut limit = 1f32;
    for axis in 0..3 {
        let tap = data[390 + axis * 2 + usize::from(delta[axis] < 0.)];
        let weight = dir[axis].powi(2);
        moments += Vec4::from(tap) * weight;
        // Test the axial travel before pooling distance moments. An open
        // lobe beside a wall otherwise inflates the variance across the wall.
        let d = (delta[axis].abs() / span - tap[0]).max(0.);
        let v = (tap[1] - tap[0] * tap[0]).max(1e-6);
        let [mean, square] = blocker(tap);
        let gap = (delta[axis].abs() / span - mean).max(0.).powi(2);
        let occlusion = tap[2].clamp(0., 1.) * gap / ((square - mean * mean).max(1e-6) + gap);
        limit = limit.min(1. - (weight * 3.).min(1.) * (d * d / (v + d * d)).max(occlusion));
    }
    if distance < 1e-10 {
        return data[390][3];
    }
    let excess = (distance / span - moments.x).max(0.);
    let variance = (moments.y - moments.x * moments.x).max(1e-6);
    let facing = (1. - dir.dot(normal)).max(0.) * 0.5;
    (variance / (variance + excess * excess))
        .min(limit)
        .max(0.)
        .powi(3)
        * moments.w
        * facing
        * facing
}
#[test]
fn open_directions_cannot_hide_a_partial_blocker_or_retain_its_old_bounce() {
    let mut data = [[1.; 4]; STRIDE];
    // 75% of this lobe hits a wall at 0.1, the remaining rays miss.
    data[390] = [0.325, 0.2575, 0.75, 1.];
    assert!(visibility(&data, Vec3::X * 0.28, 1., -Vec3::X) < 0.03);
    assert!(visibility(&data, Vec3::X * 0.08, 1., -Vec3::X) > 0.99);
    assert_eq!(history_support(data[390], 0.35), 0.);
    assert!(history_support(data[390], 0.1) > 0.99);
}
#[test]
fn a_diagonal_open_lobe_does_not_hide_a_thin_wall() {
    let mut data = [[1.; 4]; STRIDE];
    data[390] = [0.05, 0.0025, 0., 1.];
    let diagonal = Vec3::new(1., 1., 0.);
    assert!(visibility(&data, diagonal, 4., -diagonal.normalize()) < 0.001);
    assert!(visibility(&data, diagonal * 0.05, 4., -diagonal.normalize()) > 0.99);
    assert_eq!(history_support([0.2, 0.04, 0., 1.], 0.8), 0.);
    assert_eq!(history_support([0.2, 0.04, 0., 1.], 0.2), 1.);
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
