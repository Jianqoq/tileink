//! Sample in a canonical local frame (+Z is the pole). Discrete and sliced
//! tables are built once per distribution and can also be uploaded verbatim.
use super::{
    SamplingError,
    importance::{Area, AreaPdf, Discrete, Draw, Pdf, Pmf, SolidAngle},
};
use std::f32::consts::{PI, TAU};
mod discrete;
mod slices;
pub use discrete::{AliasTable, Cdf, Grid};
pub use slices::Slices;

fn valid(u: f32) -> bool {
    (0.0..1.0).contains(&u)
}
fn polar([u, v]: [f32; 2], r: f32) -> Option<[f32; 2]> {
    if !valid(u) || !valid(v) {
        return None;
    }
    let (s, c) = (TAU * v).sin_cos();
    Some([r * c, r * s])
}
#[must_use]
pub fn disk(uv: [f32; 2]) -> Option<Draw<[f32; 2], Area>> {
    Some(Draw {
        value: polar(uv, uv[0].sqrt())?,
        probability: AreaPdf::known(1. / PI),
    })
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Direction {
    Sphere,
    Hemisphere,
    Cosine,
}
impl Direction {
    #[must_use]
    pub fn sample(self, uv: [f32; 2]) -> Option<Draw<[f32; 3], SolidAngle>> {
        let u = uv[0];
        let z = match self {
            Self::Sphere => 1. - 2. * u,
            Self::Hemisphere => u,
            Self::Cosine => (1. - u).sqrt(),
        };
        let [x, y] = polar(
            uv,
            if self == Self::Cosine {
                u.sqrt()
            } else {
                (1. - z * z).max(0.).sqrt()
            },
        )?;
        Some(Draw {
            value: [x, y, z],
            probability: self.pdf(z)?,
        })
    }
    /// Evaluate using the cosine with the pole, including the lower hemisphere.
    #[must_use]
    pub fn pdf(self, z: f32) -> Option<Pdf> {
        if !(-1.0..=1.0).contains(&z) {
            return None;
        }
        Some(Pdf::known(match self {
            Self::Sphere => 0.25 / PI,
            Self::Hemisphere if z >= 0. => 0.5 / PI,
            Self::Hemisphere => 0.,
            Self::Cosine => z.max(0.) / PI,
        }))
    }
}

fn total(weights: &[f32]) -> Result<f64, SamplingError> {
    let sum = weights.iter().copied().map(f64::from).sum::<f64>();
    if !sum.is_finite() || sum <= 0. || weights.len() > 1 << 24 || weights.iter().any(|&x| x < 0.) {
        return Err(SamplingError("invalid distribution weights or size"));
    }
    Ok(sum)
}

fn shape([w, h]: [usize; 2], weights: &[f32]) -> Result<f64, SamplingError> {
    if w.checked_mul(h) != Some(weights.len()) {
        return Err(SamplingError("distribution size mismatch"));
    }
    total(weights)
}
