//! GPU counters describe the last completed submission. No wait is inserted
//! by scene preparation. Stale or out-of-order reports cannot reverse a vote.
use super::{QueryView, Result};
use crate::{NativeShaderBatch, NativeSubmission};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy, Default, Debug)]
pub struct MotionStats {
    pub changed: u32,
    pub long_moves: u32,
    pub occupied_bins: u32,
    pub gpu_ms: Option<f32>,
}
#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Schedule {
    last: Option<u32>,
    pub sample: MotionStats,
    votes: i8,
    baseline: f32,
    slow: u8,
}

#[derive(Debug)]
pub(in crate::native) struct Feedback {
    state: Rc<Cell<Schedule>>,
    revision: u32,
    count: u32,
    output: usize,
}
impl Feedback {
    pub(in crate::native) fn apply(
        &self,
        outputs: &[Vec<u8>],
        elapsed: Option<std::time::Duration>,
    ) {
        let Some(bytes) = outputs.get(self.output).filter(|v| v.len() == 16) else {
            return;
        };
        let r: [u32; 4] = bytemuck::pod_read_unaligned(bytes);
        let mut value = self.state.get();
        if value
            .last
            .is_some_and(|last| (self.revision.wrapping_sub(last) as i32) <= 0)
        {
            return;
        }
        value.last = Some(self.revision);
        value.update(
            self.count,
            MotionStats {
                changed: r[0],
                long_moves: r[1],
                occupied_bins: r[2].count_ones(),
                gpu_ms: elapsed.map(|d| d.as_secs_f32() * 1000.),
            },
        );
        self.state.set(value);
    }
}
impl Schedule {
    fn update(&mut self, n: u32, s: MotionStats) {
        self.sample = s;
        // Distributed changes dirty more partitions than a coherent batch.
        let fraction = s.changed as f32 / n as f32;
        let dense = if s.occupied_bins >= 24 { 0.20 } else { 0.40 };
        let vote = if fraction > dense {
            -1
        } else {
            i8::from(fraction < 0.08)
        };
        self.votes = if vote == 0 {
            0
        } else if self.votes.signum() != vote {
            vote
        } else {
            (self.votes + vote).clamp(-4, 8)
        };
        if let Some(t) = s.gpu_ms {
            self.slow = if self.baseline > 0. && t > self.baseline * 1.35 {
                self.slow.saturating_add(1)
            } else {
                0
            };
            self.baseline = if self.baseline == 0. {
                t
            } else {
                0.95 * self.baseline + 0.05 * t
            };
        }
    }
    pub fn decide(self, initial: bool, current: bool, n: u32, age: u32) -> (bool, bool) {
        let partition = initial
            && if self.last.is_none() {
                true
            } else if self.votes <= -4 {
                false
            } else if self.votes >= 4 && (age >= 8 || self.votes >= 8) {
                // A burst of still frames just after a switch often
                // precedes another dense update. Amortize the rebuild.
                true
            } else {
                current
            };
        let drift = self.sample.long_moves as f32 / n as f32;
        (
            partition,
            age >= 8
                && (drift > 0.2
                    || (self.slow >= 3
                        && self.sample.changed != 0
                        && self.sample.changed as f32 / n as f32 <= 0.4)),
        )
    }
}
impl QueryView {
    /// Last completed automatic stream report, absent until a submission is retired.
    #[must_use]
    pub fn motion_stats(&self) -> Option<MotionStats> {
        let s = self.motion.as_ref()?.schedule.get();
        s.last.map(|_| s.sample)
    }
    pub(in crate::native::scene3d::sampling) fn submit(
        &self,
        b: NativeShaderBatch,
    ) -> Result<NativeSubmission> {
        let feedback = self
            .motion
            .as_ref()
            .filter(|_| !self.map.built.get())
            .and_then(|m| {
                m.output.get().map(|output| {
                    Box::new(Feedback {
                        state: Rc::clone(&m.schedule),
                        revision: self.revision,
                        count: self.keys.len() as u32,
                        output,
                    })
                })
            });
        let mut job = b.submit()?;
        job.query = feedback;
        Ok(job)
    }
}
#[test]
fn hysteresis_uses_spatial_churn_and_measured_cost() {
    let mut s = Schedule {
        last: Some(1),
        ..Default::default()
    };
    s.update(
        100,
        MotionStats {
            gpu_ms: Some(1.),
            ..Default::default()
        },
    );
    for i in 1..=4 {
        s.update(
            100,
            MotionStats {
                changed: 30,
                occupied_bins: 32,
                gpu_ms: Some(2.),
                ..Default::default()
            },
        );
        assert_eq!(s.decide(true, true, 100, 10), (i < 4, i >= 3));
    }
    assert!(!s.decide(false, true, 100, 10).0);
    for _ in 0..4 {
        s.update(100, MotionStats::default());
    }
    assert!(s.decide(true, false, 100, 10).0);
    assert!(!s.decide(true, false, 100, 4).0);
    for _ in 0..4 {
        s.update(100, MotionStats::default());
    }
    // Even a tight rebuild cap cannot starve a sustained sparse phase.
    assert!(s.decide(true, false, 100, 0).0);
}

#[test]
fn feedback_survives_wrap_and_late_retirement() {
    let state = Rc::new(Cell::new(Schedule::default()));
    for (revision, changed, expected) in [
        (u32::MAX - 1, 1, 1),
        (0, 2, 2),
        (u32::MAX, 3, 2),
        (0, 4, 2),
        (1, 5, 5),
    ] {
        let report = Feedback {
            state: Rc::clone(&state),
            revision,
            count: 10,
            output: 0,
        };
        report.apply(
            &[bytemuck::cast_slice(&[changed, 0u32, 1, 0]).to_vec()],
            None,
        );
        assert_eq!(state.get().sample.changed, expected);
    }
}
