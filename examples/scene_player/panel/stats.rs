//! GPU work and window throughput have different clocks. Never estimate a
//! missing timestamp by subtracting a CPU measurement from a present interval.
use crate::blender::ViewportGpu;
use std::{collections::VecDeque, time::Instant};

const WINDOW: usize = 60;

#[derive(Default, Clone, Copy)]
pub(super) struct Readings {
    pub samples: usize,
    pub stages: [f64; 4],
    pub mean_ms: f64,
    pub p95_ms: f64,
    pub presented: Option<f64>,
}

#[derive(Default)]
pub struct Stats {
    renders: VecDeque<[f64; 4]>,
    presents: VecDeque<Instant>,
    settling: u8,
    refreshed: Option<Instant>,
    pub(super) readings: Readings,
}

impl Stats {
    // On a change, ignore the queued frame and the first frame of the new
    // configuration. Hiding or opening the panel never goes through here.
    pub fn reset(&mut self) {
        *self = Self {
            settling: 2,
            ..Self::default()
        };
    }

    pub fn presented(&mut self, render: Option<ViewportGpu>, now: Instant) {
        if self.settling > 0 {
            self.settling -= 1;
            return;
        }
        if self.presents.len() > WINDOW {
            self.presents.pop_front();
        }
        self.presents.push_back(now);
        if let Some(gpu) = render {
            if self.renders.len() == WINDOW {
                self.renders.pop_front();
            }
            self.renders
                .push_back([gpu.setup, gpu.transport, gpu.reconstruction, gpu.display]);
        } else {
            self.renders.clear();
        }
        if self
            .refreshed
            .is_none_or(|last| now.duration_since(last).as_millis() >= 250)
            || matches!(self.presents.len(), 2 | 5 | 10)
            || (self.renders.is_empty() != (self.readings.mean_ms == 0.))
        {
            self.refreshed = Some(now);
            self.readings = self.summarize(now);
        }
    }

    fn summarize(&self, now: Instant) -> Readings {
        let mut result = Readings::default();
        if let Some(&first) = self.presents.front().filter(|&&first| now > first) {
            result.presented =
                Some((self.presents.len() - 1) as f64 / now.duration_since(first).as_secs_f64());
        }
        let n = self.renders.len();
        result.samples = n;
        if n != 0 {
            let mut times = [0.; WINDOW];
            for (time, render) in times.iter_mut().zip(&self.renders) {
                *time = render.iter().sum();
                for (stage, &ms) in result.stages.iter_mut().zip(render) {
                    *stage += ms / n as f64;
                }
            }
            times[..n].sort_unstable_by(f64::total_cmp);
            result.mean_ms = result.stages.iter().sum();
            result.p95_ms = times[(n * 95).div_ceil(100) - 1];
        }
        result
    }

    pub fn gpu_ms(&self) -> Option<f64> {
        (self.readings.mean_ms > 0.).then_some(self.readings.mean_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn player_gpu_times_exclude_composition_present_and_pacing() {
        let mut stats = Stats::default();
        let start = Instant::now();
        let render = ViewportGpu {
            setup: 1.,
            transport: 6.,
            reconstruction: 2.,
            display: 1.,
        };
        for i in 0..=60 {
            let extra = if i == 0 || i > 57 { 30. } else { 0. };
            stats.presented(
                Some(ViewportGpu {
                    transport: render.transport + extra,
                    ..render
                }),
                start + Duration::from_millis(i * 25),
            );
        }
        let readings = stats.summarize(start + Duration::from_millis(1500));
        // Last 60 3D renders contain three outliers. Presentation is 40 Hz.
        assert!((readings.mean_ms - 11.5).abs() < 1e-6);
        assert_eq!(readings.p95_ms, 10.);
        assert_eq!(readings.presented, Some(40.));
        stats.reset();
        for i in 0..2 {
            stats.presented(Some(render), start + Duration::from_millis(1800 + i));
        }
        assert_eq!(stats.gpu_ms(), None);
        stats.presented(Some(render), start + Duration::from_millis(1900));
        assert!((stats.gpu_ms().unwrap() - 10.).abs() < 1e-6);
        stats.presented(None, start + Duration::from_millis(1920));
        assert_eq!(stats.gpu_ms(), None);
    }
}
