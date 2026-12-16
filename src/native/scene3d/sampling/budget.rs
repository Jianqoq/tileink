//! Sample counts and sequence addresses are deliberately independent.
//!
//! A
//! plan reserves a fixed frame stride even when the time controller changes
//! the allocation. Stopping on the current sample value would bias the
//! estimate, so use completed pilot/history data for the next allocation.
use super::{MAX_SPP, Sampler, SamplingError, Sequences};
mod history;
mod tile;
pub use history::{History, Observation, Statistics};
pub use tile::allocate_tile;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Adaptive {
    pub min: u32,
    /// Integer average SPP in each group of up to 64 pixels.
    pub target: u32,
    pub max: u32,
    /// A positive exploration floor in the units of the signal.
    pub floor: f32,
    pub change_gain: f32,
}
impl Default for Adaptive {
    fn default() -> Self {
        Self {
            min: 1,
            target: 4,
            max: 16,
            floor: 0.01,
            change_gain: 1.,
        }
    }
}
impl Adaptive {
    /// # Errors
    /// Counts must be ordered and the priority score must have a finite,
    /// positive floor. A single hard limit is shared with the sequencer.
    pub fn validate(self) -> Result<(), SamplingError> {
        if self.min == 0
            || self.min > self.target
            || self.target > self.max
            || self.max > MAX_SPP
            || !self.floor.is_finite()
            || self.floor <= 0.
            || !self.change_gain.is_finite()
            || self.change_gain < 0.
        {
            return Err(SamplingError("invalid adaptive budget"));
        }
        Ok(())
    }
    /// Standard deviation allocates samples proportional to predicted RMS
    /// noise for equal per-sample costs. The change signal boosts transients.
    #[must_use]
    pub fn priority(self, variance: f32, change: f32) -> f32 {
        let p = variance.max(0.).sqrt() + self.change_gain * change.abs();
        if p.is_finite() {
            p.max(self.floor)
        } else {
            self.floor
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Allocation {
    Fixed(u32),
    Adaptive(Adaptive),
}

#[derive(Debug, Clone, Copy)]
pub struct SamplingPlan {
    sampler: Sampler,
    allocation: Allocation,
}
impl SamplingPlan {
    /// # Errors
    /// Reject invalid counts before reserving any GPU resources.
    pub fn new(
        seed: u32,
        sequences: Sequences,
        allocation: Allocation,
    ) -> Result<Self, SamplingError> {
        let capacity = match allocation {
            Allocation::Fixed(n) => n,
            Allocation::Adaptive(b) => {
                b.validate()?;
                b.max
            }
        };
        Ok(Self {
            sampler: Sampler::new(seed, sequences, capacity)?,
            allocation,
        })
    }
    #[must_use]
    pub const fn frame(&self, frame: u32) -> Sampler {
        self.sampler.frame(frame)
    }
    #[must_use]
    pub const fn allocation(&self) -> Allocation {
        self.allocation
    }
    /// Update the target without resetting the sequence or the history.
    /// # Errors
    /// Fixed mode has no feedback loop. The target must fit this plan.
    pub fn set_target(&mut self, target: u32) -> Result<(), SamplingError> {
        let Allocation::Adaptive(b) = &mut self.allocation else {
            return Err(SamplingError("fixed sampling plan"));
        };
        let next = Adaptive { target, ..*b };
        next.validate()?;
        *b = next;
        Ok(())
    }
}

/// One instance per independently timed workload. Ignores frames without a
/// completed GPU timestamp. Limits each adjustment to avoid oscillation.
#[derive(Debug, Clone)]
pub struct TimeController {
    target_ms: f64,
    estimate: Option<f64>,
    fractional: f64,
}
impl TimeController {
    /// # Errors
    /// Time target must be finite and positive.
    pub fn new(target_ms: f64) -> Result<Self, SamplingError> {
        if !(target_ms > 0. && target_ms.is_finite()) {
            return Err(SamplingError("invalid GPU time target"));
        }
        Ok(Self {
            target_ms,
            estimate: None,
            fractional: 0.,
        })
    }
    pub const fn reset(&mut self) {
        self.estimate = None;
        self.fractional = 0.;
    }
    pub fn observe(&mut self, plan: &mut SamplingPlan, gpu_ms: Option<f64>) {
        let (Allocation::Adaptive(b), Some(ms)) = (&mut plan.allocation, gpu_ms) else {
            return;
        };
        if ms <= 0. || !ms.is_finite() {
            return;
        }
        let avg = self.estimate.map_or(ms, |t| 0.8 * t + 0.2 * ms);
        self.estimate = Some(avg);
        let error = self.target_ms / avg - 1.;
        if error.abs() < 0.05 {
            self.fractional = 0.;
            return;
        }
        let desired = (f64::from(b.target) * (1. + (error * 0.5).clamp(-0.25, 0.25))
            + self.fractional)
            .clamp(f64::from(b.min), f64::from(b.max));
        b.target = desired.round() as u32;
        self.fractional = desired - f64::from(b.target);
    }
}
