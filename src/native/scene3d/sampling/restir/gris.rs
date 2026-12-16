//! Generalized resampled importance sampling (GRIS).
//!
//! Each input carries
//! its own reciprocal-density estimate. The partition weights sum to one
//! **at a common evaluation point**, not across the different selected points.
use super::{Result, invalid};

#[derive(Debug, Clone, Copy)]
pub struct Sample<T> {
    pub value: T,
    pub target: f32,
    /// Unbiased contribution weight in the source domain.
    pub ucw: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Stream<T> {
    selected: Option<Sample<T>>,
    total: f32,
}
impl<T> Default for Stream<T> {
    fn default() -> Self {
        Self {
            selected: None,
            total: 0.,
        }
    }
}
impl<T> Stream<T> {
    /// Offer a shifted value with destination target, source UCW,
    /// absolute forward Jacobian and MIS weight at that value.
    /// # Errors
    /// Rejects invalid densities, draws and overflow without mutation.
    pub fn offer(&mut self, x: Sample<T>, jacobian: f32, mis: f32, u: f32) -> Result<bool> {
        let weight = mis * x.target * x.ucw * jacobian;
        let sum = self.total + weight;
        if !((0.0..=1.).contains(&mis)
            && (0.0..1.).contains(&u)
            && jacobian >= 0.
            && x.target >= 0.
            && x.ucw >= 0.
            && sum.is_finite())
        {
            return invalid("invalid GRIS update");
        }
        let take = weight > 0. && (self.total == 0. || u * sum < weight);
        if take {
            self.selected = Some(x);
        }
        self.total = sum;
        Ok(take)
    }
    #[must_use]
    pub fn finish(self) -> Option<Sample<T>> {
        let mut selected = self.selected?;
        selected.ucw = self.total / selected.target;
        selected.ucw.is_finite().then_some(selected)
    }
}

/// A source's unnormalized density at the same destination sample.
/// The Jacobian maps from the destination **back to** this source.
#[derive(Clone, Copy, Debug)]
pub struct Support {
    pub confidence: f32,
    pub target: f32,
    pub inverse_jacobian: f32,
}
impl Support {
    fn mass(self) -> Option<f64> {
        let m =
            f64::from(self.confidence) * f64::from(self.target) * f64::from(self.inverse_jacobian);
        (self.confidence >= 0. && self.target >= 0. && self.inverse_jacobian >= 0. && m.is_finite())
            .then_some(m)
    }
}
/// Multi-source balance correction. Unsupported donors get zero weight.
#[must_use]
pub fn balance(index: usize, terms: &[Support]) -> Option<f32> {
    let choice = terms.get(index)?.mass()?;
    let sum = terms.iter().try_fold(0., |sum, t| Some(sum + t.mass()?))?;
    (sum > 0.).then(|| (choice / sum) as f32)
}

/// Generalized pairwise partition. The canonical proposal has full support.
///
/// Each pair receives a share proportional to the donor confidence. An
/// optional defensive fraction reserves extra mass for the canonical input.
/// Returns the canonical weight and writes the donor weights in order.
/// # Errors
/// Missing canonical support, invalid densities, or wrong output length.
pub fn pairwise(
    center: Support,
    others: &[Support],
    defensive: f32,
    out: &mut [f32],
) -> Result<f32> {
    let Some(base) = center.mass().filter(|&x| x > 0.) else {
        return invalid("missing canonical support");
    };
    if !(0.0..=1.).contains(&defensive)
        || out.len() != others.len()
        || others.iter().any(|s| s.mass().is_none())
    {
        return invalid("invalid pairwise inputs");
    }
    let n = others.iter().map(|s| f64::from(s.confidence)).sum::<f64>();
    let mut canonical = f64::from(defensive);
    if n == 0. {
        out.fill(0.);
        return Ok(1.);
    }
    for (s, dst) in others.iter().zip(out) {
        let mass = n * f64::from(s.target) * f64::from(s.inverse_jacobian);
        let piece = f64::from(1. - defensive) * f64::from(s.confidence) / n;
        *dst = (piece * mass / (base + mass)) as f32;
        canonical += piece * base / (base + mass);
    }
    Ok(canonical as f32)
}

// Specialize one pair, evaluated separately at both candidate locations.
// Confidence is never multiplied into the UCW a second time.
pub(super) fn share(here: f32, there: f32, a: f32, b: f32, defensive: f32, central: bool) -> f32 {
    if here <= 0. {
        return 0.;
    }
    // Normalize before multiplying by confidence. Even finite HDR
    // values can overflow after several rounds of spatial reuse.
    let scale = here.max(there);
    let x = (here / scale) * a;
    let ratio = x / (x + (there / scale) * b);
    (if central { defensive } else { 0. }) + (1. - defensive) * ratio
}
