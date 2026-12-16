//! Probability measures are part of the type.
//!
//! Combining a PMF with a
//! conditional solid-angle density requires an explicit product. Converting
//! an area density to a solid angle also requires the geometric Jacobian.
use std::marker::PhantomData;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Discrete {}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Area {}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SolidAngle {}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Probability<M>(pub(super) f32, PhantomData<M>);
pub type Pmf = Probability<Discrete>;
pub type Pdf = Probability<SolidAngle>;
pub type AreaPdf = Probability<Area>;
impl<M> Probability<M> {
    pub(super) const fn known(x: f32) -> Self {
        Self(x, PhantomData)
    }
    #[must_use]
    pub const fn value(&self) -> f32 {
        self.0
    }
    #[must_use]
    pub fn weighted(self, selection: Pmf) -> Self {
        Self::known(self.0 * selection.0)
    }
}
impl Pmf {
    #[must_use]
    pub fn new(p: f32) -> Option<Self> {
        (0.0..=1.0).contains(&p).then_some(Self::known(p))
    }
}
macro_rules! density {
    ($ty:ty) => {
        impl $ty {
            #[must_use]
            pub fn new(p: f32) -> Option<Self> {
                (p.is_finite() && p >= 0.).then_some(Self::known(p))
            }
        }
    };
}
density!(AreaPdf);
density!(Pdf);
impl AreaPdf {
    #[must_use]
    pub fn solid_angle(self, distance2: f32, abs_cos: f32) -> Option<Pdf> {
        if !(distance2 > 0. && abs_cos > 0. && abs_cos <= 1.) {
            return None;
        }
        Pdf::new(self.0 * distance2 / abs_cos)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Draw<T, M> {
    pub value: T,
    pub probability: Probability<M>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mis {
    Balance,
    #[default]
    Power,
}

impl Mis {
    /// Each entry gives the number of independent draws and the density
    /// evaluated at the *same* point. A disabled technique contributes zero.
    /// A zero total has no supported sample.
    #[must_use]
    pub fn weight<M>(self, index: usize, techniques: &[(u32, Probability<M>)]) -> Option<f32> {
        let factor = |(n, p): &(u32, Probability<M>)| {
            let v = f64::from(*n) * f64::from(p.value());
            match self {
                Self::Balance => v,
                Self::Power => v * v,
            }
        };
        let selected = factor(techniques.get(index)?);
        let sum: f64 = techniques.iter().map(factor).sum();
        (sum > 0.).then(|| (selected / sum) as f32)
    }
}

/// Russian roulette with unbiased survival compensation. A caller chooses
/// the probability (for instance from throughput) and an independent draw.
/// A zero probability is valid only for a zero contribution.
#[must_use]
pub fn roulette(p: Pmf, u: f32) -> Option<f32> {
    if !(0.0..1.0).contains(&u) {
        return None;
    }
    let weight = if u < p.0 { p.0.recip() } else { 0. };
    weight.is_finite().then_some(weight)
}
