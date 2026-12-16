//! Streaming reservoir importance resampling (RIS).
//!
//! The caller supplies a
//! target function and fresh independent replacement variates. Reuse across
//! different supports or correlated donors may be biased. Rejection and
//! capping do not implement a transport-specific bias correction.
use super::{SamplingError, importance::Probability};

#[derive(Debug, Clone, Copy)]
pub struct Reservoir<T> {
    selected: Option<T>,
    target: f32,
    sum: f64,
    count: u32,
}
impl<T> Default for Reservoir<T> {
    fn default() -> Self {
        Self {
            selected: None,
            target: 0.,
            sum: 0.,
            count: 0,
        }
    }
}
impl<T> Reservoir<T> {
    #[must_use]
    pub const fn sample(&self) -> Option<&T> {
        self.selected.as_ref()
    }
    #[must_use]
    pub const fn count(&self) -> u32 {
        self.count
    }
    #[must_use]
    pub const fn weight_sum(&self) -> f64 {
        self.sum
    }
    /// Multiply the selected integrand by this weight, once.
    #[must_use]
    pub fn normalization(&self) -> Option<f64> {
        self.selected.as_ref()?;
        Some(self.sum / (f64::from(self.target) * f64::from(self.count)))
    }

    fn append(
        &mut self,
        value: Option<T>,
        target: f32,
        weight: f64,
        n: u32,
        u: f32,
    ) -> Result<bool, SamplingError> {
        let sum = self.sum + weight;
        let count = self
            .count
            .checked_add(n)
            .ok_or(SamplingError("reservoir count overflow"))?;
        if !target.is_finite() || target < 0. || !sum.is_finite() || !(0.0..1.0).contains(&u) {
            return Err(SamplingError("invalid reservoir update"));
        }
        let replace = f64::from(u) * sum < weight;
        if replace {
            self.target = target;
            self.selected = value;
        }
        self.sum = sum;
        self.count = count;
        Ok(replace)
    }
    /// A valid candidate with zero target still contributes to the count.
    /// # Errors
    /// Invalid probabilities, targets, random draws or arithmetic overflow
    /// leave the previous reservoir intact.
    pub fn offer<M: Copy>(
        &mut self,
        value: T,
        target: f32,
        proposal: Probability<M>,
        u: f32,
    ) -> Result<bool, SamplingError> {
        self.append(
            Some(value),
            target,
            f64::from(target) / f64::from(proposal.value()),
            1,
            u,
        )
    }
    /// Re-evaluate the donor's selected item at the recipient. No source
    /// samples are generated again. A cap truncates mass and count together.
    /// # Errors
    /// Invalid updates are rejected transactionally as for offer.
    pub fn merge(
        &mut self,
        donor: &Self,
        limit: u32,
        u: f32,
        target: impl FnOnce(&T) -> f32,
    ) -> Result<bool, SamplingError>
    where
        T: Clone,
    {
        let n = donor.count.min(limit);
        if n == 0 {
            return Ok(false);
        }
        let p = donor.sample().map_or(0., target);
        let w = f64::from(p) * donor.normalization().unwrap_or_default() * f64::from(n);
        self.append(donor.selected.clone(), p, w, n, u)
    }
}

/// Compatibility data in the same space for both frames. Use positive linear
/// depth and a unit normal. Identity can be a surface or a history generation.
#[derive(Clone, Copy, Debug)]
pub struct Surface {
    pub id: u32,
    pub depth: f32,
    pub normal: [f32; 3],
}

#[derive(Clone, Copy, Debug)]
pub struct Gate {
    pub relative_depth: f32,
    pub min_cosine: f32,
}
impl Default for Gate {
    fn default() -> Self {
        Self {
            relative_depth: 0.02,
            min_cosine: 0.9,
        }
    }
}
impl Gate {
    #[must_use]
    pub fn accepts(self, a: Surface, b: Surface) -> bool {
        let dot = |x: [f32; 3], y: [f32; 3]| x[0] * y[0] + x[1] * y[1] + x[2] * y[2];
        a.id == b.id
            && a.depth > 0.
            && b.depth > 0.
            && a.depth.is_finite()
            && b.depth.is_finite()
            && self.relative_depth.is_finite()
            && (-1.0..=1.).contains(&self.min_cosine)
            && (a.depth - b.depth).abs() <= self.relative_depth * a.depth.min(b.depth)
            && (dot(a.normal, a.normal) - 1.).abs() < 0.001
            && (dot(b.normal, b.normal) - 1.).abs() < 0.001
            && dot(a.normal, b.normal) >= self.min_cosine
    }
}

/// Nearest previous pixel for a current-to-previous displacement in pixels.
/// Missing or invalid history must be skipped, never clamped to a border.
#[must_use]
pub fn reproject(size: [u32; 2], pixel: [u32; 2], motion: [f32; 2]) -> Option<usize> {
    let coord = |i: usize| {
        let x = (pixel[i] as f32 + 0.5 + motion[i]).floor();
        (pixel[i] < size[i] && x >= 0. && x < size[i] as f32).then_some(x as usize)
    };
    coord(1)?
        .checked_mul(size[0] as usize)?
        .checked_add(coord(0)?)
}

#[derive(Debug, Clone, Copy)]
pub struct Donor<T> {
    pub surface: Surface,
    pub reservoir: Reservoir<T>,
}
impl<T: Clone> Donor<T> {
    /// Read only from a previous or frozen spatial pass. Caller chooses the
    /// donor once per source and avoids merging its own spatial center.
    /// # Errors
    /// Propagates invalid RIS input without modifying the recipient.
    pub fn reuse(
        &mut self,
        other: &Self,
        gate: Gate,
        limit: u32,
        u: f32,
        target: impl FnOnce(&T) -> f32,
    ) -> Result<bool, SamplingError> {
        if !gate.accepts(self.surface, other.surface) {
            return Ok(false);
        }
        self.reservoir.merge(&other.reservoir, limit, u, target)
    }
}
