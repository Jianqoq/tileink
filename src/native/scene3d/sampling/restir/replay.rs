//! Compact the random-replay worklist independently of intersection code.
//! Replay only the prefix. Connections, including forced next-event
//! connections, evaluate the fixed suffix from the new receiver.
use super::super::{Address, Domain, Sampler};
use super::{Evaluation, Path, Proposal, Result, Settings, Signature, invalid};

impl Proposal {
    /// Apply external roulette exactly once when generating candidates.
    /// # Errors
    /// Invalid PDF, survival probability, draw, or unrepresentable product.
    pub fn roulette(key: u32, pdf: f32, survival: f32, u: f32) -> Result<Self> {
        let joint = pdf * survival;
        if !(0.0..1.).contains(&u)
            || !(0.0..=1.).contains(&survival)
            || !pdf.is_normal()
            || pdf <= 0.
            || (survival > 0. && !joint.is_normal())
        {
            return invalid("invalid external roulette");
        }
        Ok(if u < survival {
            Self::Draw { key, pdf: joint }
        } else {
            Self::Terminated
        })
    }
}

/// Retain the source frame, pixel and sample number when shifting.
/// Destinations never draw a new BSDF direction or survival decision.
#[derive(Debug, Clone, Copy)]
pub struct Replay {
    pub sampler: Sampler,
    pub pixel: [u32; 2],
    pub sample: u32,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Variates {
    pub lobe: f32,
    pub direction: [f32; 2],
}
impl Replay {
    #[must_use]
    pub fn at(self, bounce: u32) -> Option<Variates> {
        let addr = |domain| Address::new(self.pixel, domain).at(bounce, 0);
        Some(Variates {
            lobe: self
                .sampler
                .sample_1d(addr(Domain::ScatterChoice), self.sample)?,
            direction: self
                .sampler
                .sample_2d(addr(Domain::ScatterDirection), self.sample)?,
        })
    }
}

impl Evaluation {
    /// Number of edges to replay before connecting to the retained suffix.
    #[must_use]
    pub const fn prefix(self) -> u32 {
        match self.signature.reconnect {
            0 => self.signature.length,
            n => n - 1,
        }
    }
}

/// Index of a source path and the edge to retrace. The iteration order
/// is breadth-first so a caller can batch live rays at each depth.
#[derive(Debug, Clone, Copy)]
pub struct ReplayRay {
    pub index: usize,
    pub bounce: u32,
    pub variates: Variates,
}

/// Rebuild shifted paths.
///
/// The trace callback updates caller-owned path
/// state and sets the corresponding flag to false on a failed prefix.
/// The finish callback connects
/// the fixed suffix (if any), evaluates visibility and the new integrand.
/// Both prefix failure and a different reverse reconnection have zero
/// support. Direct connections bypass all replay batches.
/// # Errors
/// Rejects invalid settings, replay addresses or destination paths.
pub fn shift_batch(
    settings: Settings,
    sources: &[(Evaluation, Replay)],
    mut trace: impl FnMut(&[ReplayRay], &mut [bool]),
    mut finish: impl FnMut(usize, Signature) -> Option<(Path, f32)>,
) -> Result<Vec<Option<(Evaluation, f32)>>> {
    settings.validate()?;
    let mut active: Vec<_> = sources
        .iter()
        .enumerate()
        .filter_map(|(i, (v, _))| {
            (settings.strategy != super::Strategy::Direct && v.prefix() > 0).then_some(i)
        })
        .collect();
    let mut valid = vec![true; sources.len()];
    let mut rays = Vec::with_capacity(active.len());
    let mut live = Vec::with_capacity(active.len());
    let mut bounce = 0;
    while !active.is_empty() {
        rays.clear();
        for &index in &active {
            let Some(variates) = sources[index].1.at(bounce) else {
                return invalid("invalid prefix address");
            };
            rays.push(ReplayRay {
                index,
                bounce,
                variates,
            });
        }
        live.clear();
        live.resize(rays.len(), true);
        trace(&rays, &mut live);
        bounce += 1;
        for (ray, &ok) in rays.iter().zip(&live) {
            valid[ray.index] = ok;
        }
        active.retain(|&i| valid[i] && sources[i].0.prefix() > bounce);
    }
    sources
        .iter()
        .enumerate()
        .map(|(i, &(v, _))| {
            if !valid[i] {
                return Ok(None);
            }
            let Some((path, area)) = finish(i, v.signature) else {
                return Ok(None);
            };
            let other = path.evaluate(settings, area)?;
            Ok(v.jacobian_to(other).map(|j| (other, j)))
        })
        .collect()
}
