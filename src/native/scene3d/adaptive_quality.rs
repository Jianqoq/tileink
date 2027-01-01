//! Bounded feedback for render workloads with independently adjustable costs.

/// Inclusive quality percentages. Equal endpoints fix a parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QualityRange {
    min: u8,
    max: u8,
}

impl QualityRange {
    #[must_use]
    pub const fn new(min: u8, max: u8) -> Option<Self> {
        if min <= max && max <= 100 {
            Some(Self { min, max })
        } else {
            None
        }
    }

    #[must_use]
    pub const fn min(self) -> u8 {
        self.min
    }

    #[must_use]
    pub const fn max(self) -> u8 {
        self.max
    }

    const fn span(self) -> u8 {
        self.max - self.min
    }
}

/// Initial estimates for ranking knobs before the current workload is measured.
#[derive(Clone, Copy)]
pub struct QualityKnob {
    pub range: QualityRange,
    /// Estimated GPU milliseconds saved across this range.
    pub savings_ms: f64,
    /// Relative visual loss across this range, calibrated by the renderer.
    pub visual_cost: f64,
}

/// Associates a GPU timestamp with the settings that produced it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Feedback(u64);

struct Trial {
    knob: usize,
    previous: u8,
    previous_ms: f64,
    frames: u8,
}

/// One controller per viewport. Hosts submit retired GPU times in order.
/// Each adjustment changes one quality value, so its observed cost can be
/// separated from concurrent changes to the other settings.
pub struct Controller<const N: usize> {
    budget_ms: f64,
    knobs: [QualityKnob; N],
    quality: [u8; N],
    available: [bool; N],
    savings: [f64; N],
    cooldown: [u8; N],
    feedback: Feedback,
    average_ms: Option<f64>,
    headroom: u8,
    over_budget: u8,
    trial: Option<Trial>,
}

impl<const N: usize> Controller<N> {
    #[must_use]
    pub fn new(target_fps: u16, knobs: [QualityKnob; N]) -> Option<Self> {
        if !(30..=169).contains(&target_fps)
            || knobs.iter().any(|k| {
                !k.savings_ms.is_finite()
                    || k.savings_ms <= 0.
                    || !k.visual_cost.is_finite()
                    || k.visual_cost <= 0.
            })
        {
            return None;
        }
        Some(Self {
            // Leave room for the host's render thread and presentation.
            budget_ms: 1000. / f64::from(target_fps) - 0.25,
            knobs,
            quality: knobs.map(|k| k.range.max()),
            available: [true; N],
            savings: knobs.map(|k| k.savings_ms),
            cooldown: [0; N],
            feedback: Feedback(0),
            average_ms: None,
            headroom: 0,
            over_budget: 0,
            trial: None,
        })
    }

    #[must_use]
    pub const fn quality(&self) -> [u8; N] {
        self.quality
    }

    #[must_use]
    pub const fn feedback(&self) -> Feedback {
        self.feedback
    }

    pub fn reset(&mut self) {
        self.quality = self.knobs.map(|k| k.range.max());
        self.savings = self.knobs.map(|k| k.savings_ms);
        self.cooldown = [0; N];
        self.trial = None;
        self.clear_feedback();
    }

    pub fn set_available(&mut self, available: [bool; N]) {
        if available == self.available {
            return;
        }
        for (index, &active) in available.iter().enumerate() {
            if active != self.available[index] {
                self.quality[index] = self.knobs[index].range.max();
                self.savings[index] = self.knobs[index].savings_ms;
                self.cooldown[index] = 0;
            }
        }
        self.available = available;
        self.trial = None;
        self.clear_feedback();
    }

    fn clear_feedback(&mut self) {
        self.feedback.0 = self.feedback.0.wrapping_add(1);
        self.average_ms = None;
        self.headroom = 0;
        self.over_budget = 0;
    }

    /// Apply completed GPU feedback. The host may mark CPU-limited frames to
    /// prevent losing visual quality to work outside the renderer.
    pub fn observe(&mut self, token: Feedback, gpu_ms: f64, cpu_limited: bool) {
        if token != self.feedback || !gpu_ms.is_finite() || gpu_ms <= 0. {
            return;
        }
        let sample = gpu_ms;
        let average = self
            .average_ms
            .map_or(sample, |old| 0.75 * old + 0.25 * sample);
        self.average_ms = Some(average);
        for count in &mut self.cooldown {
            *count = count.saturating_sub(1);
        }
        self.over_budget = if sample > self.budget_ms + 0.25 && !cpu_limited {
            self.over_budget.saturating_add(1)
        } else {
            0
        };
        self.headroom = if gpu_ms < self.budget_ms - 0.45 {
            self.headroom.saturating_add(1)
        } else {
            0
        };

        if let Some(trial) = &mut self.trial {
            trial.frames += 1;
            let rising = self.quality[trial.knob] > trial.previous;
            if trial.frames < 8 && !(rising && self.over_budget >= 2) {
                return;
            }
            let index = trial.knob;
            let previous = trial.previous;
            let span = self.knobs[index].range.span();
            let fraction = f64::from(self.quality[index].abs_diff(previous)) / f64::from(span);
            let saved = if rising {
                average - trial.previous_ms
            } else {
                trial.previous_ms - average
            };
            self.savings[index] =
                (self.savings[index] * 0.6 + saved.max(0.) / fraction * 0.4).max(0.05);
            self.trial = None;
            if rising && average > self.budget_ms
                || !rising && saved < 0.08 && self.over_budget >= 4
            {
                self.quality[index] = previous;
                self.cooldown[index] = if rising { 48 } else { 60 };
                self.clear_feedback();
                return;
            }
        }

        let lower = self.over_budget >= 3 && average > self.budget_ms + 0.20;
        let raise = self.headroom >= 24 && average < self.budget_ms - 0.35;
        if !lower && !raise {
            return;
        }
        let candidate = (0..N)
            .filter(|&i| self.available[i] && self.cooldown[i] == 0)
            .filter(|&i| {
                if lower {
                    self.quality[i] > self.knobs[i].range.min()
                } else {
                    self.quality[i] < self.knobs[i].range.max()
                }
            })
            .max_by(|&a, &b| {
                let score = |i: usize| {
                    let gain = self.savings[i];
                    let loss = self.knobs[i].visual_cost;
                    if lower { gain / loss } else { loss / gain }
                };
                score(a).total_cmp(&score(b))
            });
        if let Some(index) = candidate {
            let range = self.knobs[index].range;
            let previous = self.quality[index];
            let divisor = if !lower {
                8
            } else if average > self.budget_ms + 2. {
                2
            } else {
                4
            };
            let step = range.span().div_ceil(divisor);
            self.quality[index] = if lower {
                previous.saturating_sub(step).max(range.min())
            } else {
                previous.saturating_add(step).min(range.max())
            };
            self.trial = Some(Trial {
                knob: index,
                previous,
                previous_ms: average,
                frames: 0,
            });
            self.clear_feedback();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(model: &mut Controller<2>, frames: usize, cpu_limited: bool) {
        for _ in 0..frames {
            let [glass, gi] = model.quality();
            model.observe(
                model.feedback(),
                11. + f64::from(glass) * 0.06 + f64::from(gi) * 0.03,
                cpu_limited,
            );
        }
    }

    #[test]
    fn adaptive_quality_selects_the_best_knob_and_ignores_retired_old_settings() {
        let knobs = [
            QualityKnob {
                range: QualityRange::new(0, 100).unwrap(),
                savings_ms: 6.,
                visual_cost: 1.,
            },
            QualityKnob {
                range: QualityRange::new(60, 100).unwrap(),
                savings_ms: 1.2,
                visual_cost: 1.,
            },
        ];
        let mut model = Controller::new(60, knobs).unwrap();
        let old = model.feedback();
        sample(&mut model, 3, false);
        assert_eq!(model.quality(), [50, 100]);
        for _ in 0..100 {
            model.observe(old, 29., false);
        }
        assert_eq!(model.quality(), [50, 100]);
        sample(&mut model, 100, false);
        assert!(model.quality()[0] < 50);
        model.set_available([false, true]);
        assert_eq!(model.quality()[0], 100);
        for _ in 0..150 {
            model.observe(model.feedback(), 12., false);
        }
        assert_eq!(model.quality(), [100, 100]);
    }

    #[test]
    fn adaptive_quality_preserves_fixed_ranges_and_cpu_limited_frames() {
        let mut model = Controller::new(
            169,
            [
                QualityKnob {
                    range: QualityRange::new(25, 25).unwrap(),
                    savings_ms: 6.,
                    visual_cost: 1.,
                },
                QualityKnob {
                    range: QualityRange::new(50, 100).unwrap(),
                    savings_ms: 1.2,
                    visual_cost: 1.,
                },
            ],
        )
        .unwrap();
        sample(&mut model, 80, true);
        assert_eq!(model.quality(), [25, 100]);
        sample(&mut model, 100, false);
        assert_eq!(model.quality(), [25, 50]);
        model.reset();
        assert_eq!(model.quality(), [25, 100]);
    }
}
