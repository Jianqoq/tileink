//! Optional CPU-side frame measurements, captured without a GPU wait or readback.
use crate::IncrementalRenderStats;
use std::time::Duration;

/// A successfully submitted frame, including retained frames that needed no GPU work.
/// Durations cover the host thread, not GPU execution, presentation or later waits.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameProfile {
    /// Time applying a retained scene transaction to the drawing buffers.
    pub materialization: Duration,
    /// Output selection, text environment, damage planning and history checks.
    pub preparation: Duration,
    /// Recording draws, transfers and readback requests.
    pub encoding: Duration,
    /// Handing the command batch to the native backend.
    pub submission: Duration,
    /// Statistics for this exact frame. Enable `capture_active_tiles` for tile locations.
    pub stats: IncrementalRenderStats,
}

impl FrameProfile {
    /// CPU time from entry through the native submission, excluding profiler bookkeeping.
    #[must_use]
    pub fn cpu_time(&self) -> Duration {
        self.materialization + self.preparation + self.encoding + self.submission
    }
}

#[cfg(any(feature = "dx12", feature = "vulkan", feature = "metal"))]
pub(crate) mod capture {
    use super::*;
    use std::collections::VecDeque;
    #[cfg(any(tileink_native_runtime, test))]
    use std::time::Instant;

    #[derive(Default)]
    pub(crate) struct History {
        capacity: usize,
        pub frames: VecDeque<FrameProfile>,
    }

    impl History {
        pub fn resize(&mut self, capacity: usize) {
            self.capacity = capacity;
            self.frames
                .drain(..self.frames.len().saturating_sub(capacity));
            self.frames.shrink_to_fit();
        }

        #[cfg(any(tileink_native_runtime, test))]
        pub fn start(&self) -> Option<Timer> {
            (self.capacity != 0).then(|| Timer {
                last: Instant::now(),
                materialization: Duration::ZERO,
                preparation: Duration::ZERO,
                encoding: Duration::ZERO,
                submission: Duration::ZERO,
            })
        }

        #[cfg(any(tileink_native_runtime, test))]
        pub fn record(&mut self, timer: &Timer, stats: &IncrementalRenderStats) {
            if self.frames.len() == self.capacity {
                self.frames.pop_front();
            }
            self.frames.push_back(FrameProfile {
                materialization: timer.materialization,
                preparation: timer.preparation,
                encoding: timer.encoding,
                submission: timer.submission,
                stats: stats.clone(),
            });
        }
    }

    #[cfg(any(tileink_native_runtime, test))]
    pub(crate) struct Timer {
        last: Instant,
        materialization: Duration,
        preparation: Duration,
        encoding: Duration,
        submission: Duration,
    }

    #[cfg(any(tileink_native_runtime, test))]
    impl Timer {
        fn lap(&mut self) -> Duration {
            let now = Instant::now();
            let elapsed = now.duration_since(self.last);
            self.last = now;
            elapsed
        }

        pub fn materialized(&mut self) {
            self.materialization = self.lap();
        }

        pub fn prepared(&mut self) {
            self.preparation = self.lap();
        }

        pub fn encoded(&mut self) {
            self.encoding = self.lap();
        }

        pub fn submitted(&mut self) {
            self.submission = self.lap();
        }
    }

    #[cfg(test)]
    #[test]
    fn history_is_opt_in_bounded_and_preserves_the_latest_samples_on_resize() {
        let mut history = History::default();
        assert!(history.start().is_none());
        history.resize(2);
        for dirty_tiles in 1..=3 {
            let mut timer = history.start().unwrap();
            timer.materialized();
            timer.prepared();
            timer.encoded();
            timer.submitted();
            history.record(
                &timer,
                &IncrementalRenderStats {
                    dirty_tiles,
                    ..Default::default()
                },
            );
        }
        assert_eq!(history.frames.len(), 2);
        assert_eq!(history.frames[0].stats.dirty_tiles, 2);
        history.resize(1);
        let last = history.frames.back().unwrap();
        assert_eq!(last.stats.dirty_tiles, 3);
        assert!(last.cpu_time() >= last.materialization);
        assert!(last.cpu_time() >= last.encoding);
        history.resize(0);
        assert!(history.frames.is_empty());
        assert!(history.start().is_none());
    }
}
