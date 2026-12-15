//! A timing controller belongs to a view. Two open viewports may have
//! different sizes, cadence, histories and budgets on the same adapter.
use crate::settings::Filter;
use glam::Mat4;
use tileink::scene3d::{Msaa, Supersampling};

#[derive(Default)]
pub(super) struct Adaptive {
    previous: Option<(Mat4, f32, [u32; 2])>,
    pressure: i32,
    constrained: bool,
    idle: u8,
}

impl Adaptive {
    pub(super) fn select(
        &mut self,
        view: Mat4,
        time: f32,
        size: [u32; 2],
        fps: u32,
        ms: Option<f64>,
    ) -> Filter {
        let prior = self.previous.replace((view, time, size));
        if prior.is_none_or(|(_, _, s)| s != size) {
            self.pressure = 0;
            self.constrained = false;
            self.idle = 0;
            return Filter::Fsr;
        }
        let moving = prior.is_some_and(|(m, t, _)| m != view || t != time);
        self.idle = if moving {
            0
        } else {
            self.idle.saturating_add(1)
        };
        // Ignore short spikes and leave headroom before switching back. An
        // idle editor only spends a finite cycle on the final camera pose.
        if let Some(ms) = ms.filter(|t| t.is_finite() && *t > 0.) {
            let ratio = ms * f64::from(fps.clamp(15, 240)) / 1000.;
            self.pressure = if ratio > 1.12 {
                self.pressure.max(0) + 1
            } else if ratio < 0.83 {
                self.pressure.min(0) - 1
            } else {
                0
            };
            if self.pressure >= 8 {
                self.constrained = true;
                self.pressure = 0;
            }
            if self.pressure <= -32 {
                self.constrained = false;
                self.pressure = 0;
            }
        }
        if self.constrained && self.idle == 0 {
            Filter::Off
        } else {
            Filter::Fsr
        }
    }
}

pub(super) fn resolve(
    mode: Filter,
    size: [u32; 2],
    limit: u32,
    supports: impl Fn(Msaa) -> bool,
) -> Filter {
    if mode.supersampling().extent(size, limit).is_none() {
        return if Supersampling::Two.extent(size, limit).is_some() {
            Filter::Ssaa2
        } else {
            Filter::Fsr
        };
    }
    if mode.coverage() != Msaa::Off && !supports(mode.coverage()) {
        Filter::Off
    } else {
        mode
    }
}
#[test]
fn spatial_supersampling_avoids_history_and_falls_back_before_exceeding_limits() {
    assert_eq!(resolve(Filter::Fsr, [64; 2], 128, |_| true), Filter::Fsr);
    assert_eq!(resolve(Filter::Fsr, [64, 65], 128, |_| true), Filter::Fsr);
    let mode = Filter::Ssaa2;
    assert!(Filter::ALL.contains(&mode));
    assert!(!mode.temporal());
    assert_eq!(mode.coverage(), Msaa::Off);
    assert_eq!(mode.supersampling(), Supersampling::Two);
    assert_eq!(resolve(mode, [64, 39], 128, |_| false), mode);
    assert_eq!(resolve(mode, [64, 65], 128, |_| true), Filter::Fsr);
    assert_eq!(
        resolve(mode, [u32::MAX, 1], u32::MAX, |_| true),
        Filter::Fsr
    );
    let saved = serde_json::to_string(&mode).unwrap();
    assert_eq!(serde_json::from_str::<Filter>(&saved).unwrap(), mode);
}

#[test]
fn each_view_uses_hysteresis_and_finishes_paused_frames_with_native_aa() {
    let mut game = Adaptive::default();
    let mut scene = Adaptive::default();
    let mode =
        |v: &mut Adaptive, i: u32, ms| v.select(Mat4::IDENTITY, i as f32, [640, 480], 60, Some(ms));
    for i in 0..8 {
        assert_eq!(mode(&mut game, i, 31.), Filter::Fsr);
    }
    assert_eq!(mode(&mut game, 8, 31.), Filter::Off);
    assert_eq!(mode(&mut scene, 8, 8.), Filter::Fsr);
    assert_eq!(mode(&mut game, 8, 31.), Filter::Fsr);
    for i in 9..40 {
        assert_eq!(mode(&mut game, i, 8.), Filter::Off);
    }
    assert_eq!(mode(&mut game, 40, 8.), Filter::Fsr);
    assert_eq!(resolve(Filter::Fsr, [40; 2], 128, |_| false), Filter::Fsr);
    assert_eq!(
        resolve(Filter::Ssaa4, [40; 2], 128, |_| true),
        Filter::Ssaa2
    );
    assert_eq!(resolve(Filter::Ssaa4, [65; 2], 128, |_| true), Filter::Fsr);
}
