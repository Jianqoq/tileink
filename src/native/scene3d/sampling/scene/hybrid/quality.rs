//! Maps the shared frame-budget controller to the hybrid renderer's live knobs.
use super::{Settings, ViewMode};
use crate::scene3d::adaptive_quality::{Controller, Feedback, QualityKnob, QualityRange};

/// User policy. Percentages are retained quality, so a lower value saves work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdaptiveQualitySettings {
    pub target_fps: u16,
    pub glass_diffuse: QualityRange,
    pub rough_reflection: QualityRange,
    pub gi_continuation: QualityRange,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AdaptiveWork {
    pub glass_diffuse: bool,
    pub rough_reflection: bool,
    pub gi_continuation: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdaptiveQualityLevels {
    pub glass_diffuse: u8,
    pub rough_reflection: u8,
    pub gi_continuation: u8,
}

pub struct AdaptiveQuality {
    control: Controller<3>,
}

impl AdaptiveQuality {
    /// Rough reflection retains at least one sample per 2×2 group. GI
    /// continuation keeps the second-segment weight multiplier at most two.
    #[must_use]
    pub fn new(settings: AdaptiveQualitySettings) -> Option<Self> {
        if settings.rough_reflection.min() < 25 || settings.gi_continuation.min() < 50 {
            return None;
        }
        // Initial priorities are revised by completed-frame comparisons.
        let knob = |range: QualityRange, full_saving: f64, visual_cost| QualityKnob {
            range,
            savings_ms: (full_saving * f64::from(range.max() - range.min()) * 0.01).max(0.05),
            visual_cost,
        };
        let control = Controller::new(
            settings.target_fps,
            [
                knob(settings.glass_diffuse, 5., 1.5),
                knob(settings.rough_reflection, 4., 0.8),
                knob(settings.gi_continuation, 3., 1.1),
            ],
        )?;
        Some(Self { control })
    }

    #[must_use]
    pub fn levels(&self) -> AdaptiveQualityLevels {
        let [glass_diffuse, rough_reflection, gi_continuation] = self.control.quality();
        AdaptiveQualityLevels {
            glass_diffuse,
            rough_reflection,
            gi_continuation,
        }
    }

    pub fn reset(&mut self) {
        self.control.reset();
    }

    /// Resolve only the three live budgets. Projection, reconstruction,
    /// denoising, light selection and primary visibility come from the caller.
    #[must_use]
    pub fn apply(&self, mut settings: Settings) -> (Settings, Feedback) {
        let quality = self.levels();
        if settings.view == ViewMode::Beauty {
            if settings
                .reflections
                .is_some_and(|reflection| reflection.transmission_layers > 0)
                && settings.pixel_gi()
                && settings.diffuse.requests_nrd()
            {
                settings.glass_diffuse_reduction =
                    Some(f32::from(100 - quality.glass_diffuse) / 100.);
            }
            if settings.pixel_gi()
                && settings.reflections.is_some()
                && settings.specular.requests_nrd()
            {
                settings.adaptive_reflection_rate =
                    Some(f32::from(quality.rough_reflection) / 100.);
            }
            if settings.restir_gi.is_some_and(|gi| gi.bounces > 1) {
                settings.adaptive_gi_continuation = Some(f32::from(quality.gi_continuation) / 100.);
            }
        }
        (settings, self.control.feedback())
    }

    pub fn observe(&mut self, token: Feedback, work: AdaptiveWork, gpu_ms: f64, cpu_limited: bool) {
        if token != self.control.feedback() {
            return;
        }
        self.control.set_available([
            work.glass_diffuse,
            work.rough_reflection,
            work.gi_continuation,
        ]);
        self.control.observe(token, gpu_ms, cpu_limited);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_quality_only_changes_live_sampling_budgets() {
        let fixed = Settings {
            restir_gi: Some(super::super::RestirGi::default()),
            ..Settings::default()
        };
        let range = |quality| QualityRange::new(quality, quality).unwrap();
        let driver = AdaptiveQuality::new(AdaptiveQualitySettings {
            target_fps: 60,
            glass_diffuse: range(55),
            rough_reflection: range(30),
            gi_continuation: range(50),
        })
        .unwrap();
        let (settings, _) = driver.apply(fixed);
        assert_eq!(settings.glass_diffuse_reduction, Some(0.45));
        assert_eq!(settings.adaptive_reflection_rate, Some(0.3));
        assert_eq!(settings.adaptive_gi_continuation, Some(0.5));
        assert!(settings.shares_history(&fixed));
        assert_eq!(settings.direct, fixed.direct);
        assert_eq!(settings.reflections, fixed.reflections);
        assert_eq!(settings.anti_aliasing, fixed.anti_aliasing);
        assert_eq!(settings.filters, fixed.filters);

        let diagnostic = Settings {
            view: ViewMode::Reflections,
            ..fixed
        };
        assert_eq!(driver.apply(diagnostic).0, diagnostic);
    }
}
