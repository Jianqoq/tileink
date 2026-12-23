//! Admission for optional work. Mandatory loads never consult this budget.
//! Measure host and device separately: a short recording does not imply
//! an idle GPU, and an early fence does not imply an idle render thread.
use super::SceneFrame;
use crate::{NativeSubmission, native::runtime::Timer};
use std::{cell::Cell, collections::VecDeque, rc::Rc, time::Duration};

const WINDOW: usize = 32;

#[derive(Clone, Copy, Default)]
struct Sample {
    cpu: Duration,
    gpu: Duration,
}

impl Sample {
    fn critical(self) -> Duration {
        self.cpu.max(self.gpu)
    }
}

struct Stamp {
    retired: Rc<Cell<bool>>,
    timer: Rc<Timer>,
}

impl Stamp {
    fn new(job: &NativeSubmission) -> Option<Self> {
        Some(Self {
            retired: job.completion(),
            timer: job.receipt.as_ref()?.timer.clone()?,
        })
    }

    fn read(&self) -> Option<Duration> {
        self.timer.elapsed().ok()
    }
}

struct Pending {
    cpu: Duration,
    scene: Vec<Stamp>,
    upload: Option<(Stamp, u64, Duration)>,
    demand: Demand,
}

#[derive(Default, Clone, Copy)]
pub(super) struct Demand {
    pub(super) bytes: u64,
    pub(super) pages: usize,
    pub(super) bind: Duration,
}

#[derive(Default)]
pub(super) struct Budget {
    history: VecDeque<Sample>,
    pending: VecDeque<Pending>,
    cold: Option<(Demand, Duration)>,
    transfer: Option<(Demand, Duration)>,
}

impl Budget {
    pub(super) fn track(
        &mut self,
        frame: &SceneFrame,
        cpu: Duration,
        demand: Demand,
        upload: Option<(u64, Duration)>,
    ) {
        let mut jobs = frame.submissions.as_slice();
        let upload = if let Some((bytes, time)) = upload {
            let Some((job, rest)) = jobs.split_last() else {
                return;
            };
            jobs = rest;
            Stamp::new(job).map(|stamp| (stamp, bytes, time))
        } else {
            None
        };
        if jobs.is_empty() {
            return;
        }
        let Some(scene) = jobs.iter().map(Stamp::new).collect::<Option<Vec<_>>>() else {
            return;
        };
        // The owner can drop an entire frame rather than retire its receipts.
        // Never hold its queries indefinitely, or wait on the rendering queue.
        if self.pending.len() == WINDOW {
            self.pending.pop_front();
        }
        self.pending.push_back(Pending {
            cpu,
            scene,
            upload,
            demand,
        });
    }

    pub(super) fn poll(&mut self) {
        let mut samples = std::mem::take(&mut self.pending);
        samples.retain(|p| {
            if !p.scene.iter().all(|s| s.retired.get())
                || p.upload.as_ref().is_some_and(|(s, _, _)| !s.retired.get())
            {
                return true;
            }
            if let Some(gpu) = p
                .scene
                .iter()
                .try_fold(Duration::ZERO, |a, s| a.checked_add(s.read()?))
            {
                self.observe(Sample { cpu: p.cpu, gpu }, p.demand);
            }
            if let Some((s, bytes, cpu)) = &p.upload
                && let Some(gpu) = s.read()
            {
                self.transfer = Some((
                    Demand {
                        bytes: *bytes,
                        pages: 1,
                        bind: *cpu,
                    },
                    gpu,
                ));
            }
            false
        });
        self.pending = samples;
    }

    fn observe(&mut self, s: Sample, demand: Demand) {
        // A necessary transfer and the next clean frame give a first
        // estimate without inserting a calibration pass. Isolated upload
        // timestamps replace it as soon as one has retired.
        if demand.pages != 0 {
            self.cold = Some((demand, s.gpu));
            return;
        }
        if let Some((load, previous)) = self.cold.take()
            && self.transfer.is_none()
            && previous > s.gpu
        {
            self.transfer = Some((load, previous.saturating_sub(s.gpu)));
        }
        if self.history.len() == WINDOW {
            self.history.pop_front();
        }
        self.history.push_back(s);
    }

    // Learn the normal tail from frames without misses or optional uploads.
    // A slow transition must not permanently increase the available budget.
    fn target(&self, limit: Option<Duration>) -> Option<Duration> {
        let n = self.history.len();
        if n < 4 {
            return None;
        }
        let mut times = [Duration::ZERO; WINDOW];
        for (time, s) in times.iter_mut().zip(&self.history) {
            *time = s.critical();
        }
        let tail = *times[..n].select_nth_unstable((n - 1) * 95 / 100).1;
        Some(limit.map_or(tail, |t| t.min(tail)))
    }

    pub(super) fn can_decode(&self, now: Duration, limit: Option<Duration>) -> bool {
        let recent = self.history.back().map_or(now, |s| s.cpu.max(now));
        self.target(limit).or(limit).is_none_or(|t| recent < t)
    }

    pub(super) fn can_upload(&self, bytes: u64, now: Duration, limit: Option<Duration>) -> bool {
        // A pipelined caller may still have several frames in flight. Do
        // not fill all those frames based on the same old idle interval.
        if self.pending.iter().any(|p| p.upload.is_some()) {
            return false;
        }
        let Some(target) = self.target(limit) else {
            return false;
        };
        // Use the upper envelope of recent frames and at least the measured
        // average cost of one page. Never guess a device bandwidth.
        let recent = self.history.iter().rev().take(3);
        let cpu = recent
            .clone()
            .map(|s| s.cpu)
            .max()
            .unwrap_or_default()
            .max(now);
        let gpu = recent.map(|s| s.gpu).max().unwrap_or_default();
        let Some((load, transfer)) = self.transfer else {
            return false;
        };
        let factor = (bytes as f64 / load.bytes as f64).max(1. / load.pages as f64);
        let scale = |d: Duration| {
            Duration::try_from_secs_f64(d.as_secs_f64() * factor).unwrap_or(Duration::MAX)
        };
        cpu.saturating_add(scale(load.bind))
            .max(gpu)
            .saturating_add(scale(transfer))
            <= target
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(t: u64) -> Duration {
        Duration::from_millis(t)
    }

    fn normal(b: &mut Budget, cpu: u64, gpu: u64) {
        b.observe(
            Sample {
                cpu: ms(cpu),
                gpu: ms(gpu),
            },
            Demand::default(),
        );
    }

    #[test]
    fn optional_gpu_work_needs_measured_slack_on_both_processors() {
        let mut b = Budget::default();
        assert!(b.can_decode(ms(2), None));
        assert!(!b.can_decode(ms(3), Some(ms(3))));
        assert!(!b.can_upload(100, ms(1), None));
        for t in [12, 13, 10, 8, 8, 8] {
            normal(&mut b, 2, t);
        }
        assert_eq!(b.target(None), Some(ms(12)));
        assert!(!b.can_upload(100, ms(1), None)); // no transfer cost yet
        b.observe(
            Sample {
                cpu: ms(90),
                gpu: ms(12),
            },
            Demand {
                pages: 2,
                bytes: 200,
                bind: ms(2),
            },
        );
        normal(&mut b, 2, 8);
        assert_eq!(b.target(None), Some(ms(12)));
        assert!(b.can_upload(100, ms(2), None));
        assert!(!b.can_upload(100, ms(11), None));
        assert!(!b.can_upload(100, ms(2), Some(ms(9))));
        assert!(!b.can_upload(300, ms(2), None));
        normal(&mut b, 2, 12);
        assert!(!b.can_upload(100, ms(2), None));
        for _ in 0..3 {
            normal(&mut b, 2, 8);
        }
        assert!(b.can_upload(100, ms(2), None));
        normal(&mut b, 14, 8);
        assert!(!b.can_decode(ms(1), None));
        assert!(!b.can_upload(1, ms(1), None));
    }

    #[test]
    fn cold_misses_cannot_train_the_frame_target_or_fake_idle_time() {
        let mut b = Budget::default();
        for _ in 0..WINDOW {
            normal(&mut b, 6, 4);
        }
        for _ in 0..WINDOW {
            b.observe(
                Sample {
                    cpu: ms(130),
                    gpu: ms(17),
                },
                Demand {
                    pages: 1,
                    bytes: 200,
                    bind: ms(8),
                },
            );
        }
        assert_eq!(b.target(None), Some(ms(6)));
        normal(&mut b, 4, 20);
        assert!(b.transfer.is_none());
        for _ in 0..WINDOW {
            normal(&mut b, 2, 10);
        }
        assert_eq!(b.target(None), Some(ms(10)));
        assert_eq!(b.target(Some(ms(7))), Some(ms(7)));
        assert_eq!(b.target(Some(ms(99))), Some(ms(10)));
    }
}
