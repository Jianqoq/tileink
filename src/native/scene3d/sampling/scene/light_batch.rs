//! Multiple consumers of identical draws must not advance history twice.
//! Canonicalize at configuration time. Each distinct request owns one
//! evolving history, even when the scene and `ReGIR` grid are shared.
use super::super::Sampler;
use super::{
    GpuLightSampler, GpuLights, GpuVisibility, LightDraw, LightReuse, LightSelection, QueryView,
    Result, invalid,
};
use crate::{NativeSubmission, NativeTexture};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightRequest {
    pub selection: LightSelection,
    pub reuse: LightReuse,
    pub index: u32,
    pub mask: u8,
}

/// Exclusive ownership of path lengths for consumers adding multiple
/// estimates.
///
/// Overlapping proposals must first be pooled within a single
/// Combined reservoir so the mixture probability is evaluated exactly once.
#[derive(Debug)]
pub struct ContributionPlan([Option<usize>; 8]);

impl ContributionPlan {
    /// # Errors
    /// Reject holes, overlaps, invalid budgets and out-of-range paths.
    pub fn new(max_bounces: u32, strategies: &[LightReuse]) -> Result<Self> {
        if max_bounces > 7 {
            return Err(invalid("invalid contribution depth"));
        }
        let mut owners = [None; 8];
        for (index, reuse) in strategies.iter().enumerate() {
            let bounds = match reuse {
                LightReuse::Independent => None,
                LightReuse::Restir(settings) => {
                    settings.validate(64)?;
                    settings.options()
                }
            };
            let (lo, hi) = bounds.map_or((0, 0), |o| (o.min_bounces, o.max_bounces));
            if hi > max_bounces {
                return Err(invalid("contribution exceeds requested depth"));
            }
            for slot in &mut owners[lo as usize..=hi as usize] {
                if slot.replace(index).is_some() {
                    return Err(invalid("overlapping contributions require a joint budget"));
                }
            }
        }
        if owners[..=max_bounces as usize].contains(&None) {
            return Err(invalid("uncovered contribution depth"));
        }
        Ok(Self(owners))
    }

    #[must_use]
    pub fn owner(&self, bounce: u32) -> Option<usize> {
        self.0.get(bounce as usize).copied().flatten()
    }
}

pub struct GpuLightBatch {
    slots: Vec<usize>,
    unique: Vec<(LightRequest, GpuLightSampler)>,
    ready: bool,
}
impl GpuLightBatch {
    /// A batch whose request domains form a partition. Ordinary `new`
    /// remains useful for comparing estimators of the same integral.
    /// # Errors
    /// An invalid partition, inconsistent visibility, or allocation error.
    pub fn partitioned(
        primary: &GpuVisibility,
        requests: &[LightRequest],
        max_bounces: u32,
    ) -> Result<(Self, ContributionPlan)> {
        if requests.windows(2).any(|r| r[0].mask != r[1].mask) {
            return Err(invalid("inconsistent contribution visibility masks"));
        }
        let modes: Vec<_> = requests.iter().map(|r| r.reuse).collect();
        let plan = ContributionPlan::new(max_bounces, &modes)?;
        Ok((Self::new(primary, requests)?, plan))
    }
    /// Equal requests share the same result by construction. For overlapping
    /// *estimators* use a single Combined budget, not a sum of batch outputs.
    /// # Errors
    /// A sampler output cannot be allocated.
    pub fn new(primary: &GpuVisibility, requests: &[LightRequest]) -> Result<Self> {
        let mut unique = Vec::new();
        let mut slots = Vec::with_capacity(requests.len());
        for &request in requests {
            if let Some(i) = unique.iter().position(|(other, _)| *other == request) {
                slots.push(i);
            } else {
                let mut sampler = GpuLightSampler::new(primary)?;
                sampler.selection = request.selection;
                sampler.reuse = request.reuse;
                slots.push(unique.len());
                unique.push((request, sampler));
            }
        }
        Ok(Self {
            slots,
            unique,
            ready: false,
        })
    }
    #[must_use]
    pub const fn unique(&self) -> usize {
        self.unique.len()
    }

    /// Schedule unique requests in queue order. No CPU waits or readbacks.
    /// # Errors
    /// Invalid configuration, stale input or submission failure.
    pub fn run(
        &mut self,
        scene: &QueryView,
        primary: &GpuVisibility,
        lights: &GpuLights,
        sampler: Sampler,
    ) -> Result<Vec<NativeSubmission>> {
        for (req, _) in &self.unique {
            if req.index >= sampler.capacity() {
                return Err(invalid("light batch outside sample block"));
            }
            if let LightReuse::Restir(settings) = req.reuse {
                settings.validate(sampler.capacity() - req.index)?;
            }
        }
        self.ready = false;
        let mut jobs = Vec::with_capacity(self.unique.len());
        for (req, pass) in &mut self.unique {
            jobs.push(pass.run(
                scene,
                primary,
                lights,
                LightDraw {
                    sampler,
                    index: req.index,
                    mask: req.mask,
                },
            )?);
        }
        self.ready = true;
        Ok(jobs)
    }
    fn get(&self, i: usize) -> Option<&GpuLightSampler> {
        if !self.ready {
            return None;
        }
        Some(&self.unique[*self.slots.get(i)?].1)
    }
    #[must_use]
    pub fn output(&self, i: usize) -> Option<&NativeTexture> {
        self.get(i)?.output()
    }
    #[must_use]
    pub fn reservoirs(&self, i: usize) -> Option<&NativeTexture> {
        self.get(i)?.reservoirs()
    }
}
