//! Estimate the *additional* work of replacing a refit with a full build.
//! Measurements are bounded to this view/device and arrive after retirement.
use crate::native::runtime::ray::Build;
use std::collections::VecDeque;

#[derive(Default, Clone, Copy)]
pub(super) struct Work {
    pub(super) build: u64,
    pub(super) refit: u64,
}

impl Work {
    // Charge a physical BLAS once even when only its last material changed.
    pub(super) fn count(build: &Build) -> Self {
        let mut work = Self::default();
        for (slot, m) in build.meshes.iter().enumerate() {
            let width = build.width(slot);
            if width == 0 {
                continue;
            }
            let parts = &build.meshes[slot..slot + width];
            if !parts.iter().any(|p| p.refresh) && (m.previous.is_some() || m.cached.is_some()) {
                continue;
            }
            let n: u64 = parts.iter().map(|p| u64::from(p.indices / 3)).sum();
            if m.previous.is_some() && build.refit_mesh(slot) {
                work.refit += n;
            } else {
                work.build += n;
            }
        }
        work
    }
}

#[derive(Default)]
pub(super) struct Budget {
    builds: VecDeque<f64>,
    refits: VecDeque<(f64, f64)>,
    // A mixed batch has different barriers and scratch reuse opportunities.
    // Correct its residual separately from the refit-only baseline.
    corrections: [f64; 4],
}

const WINDOW: usize = 32;

fn remember<T>(items: &mut VecDeque<T>, value: T) {
    if items.len() == WINDOW {
        items.pop_front();
    }
    items.push_back(value);
}

fn quantile(values: impl Iterator<Item = f64>, percent: usize) -> f64 {
    let mut rows = [0.; WINDOW];
    let mut len = 0;
    for v in values {
        rows[len] = v;
        len += 1;
    }
    let k = (len * percent).div_ceil(100) - 1;
    *rows[..len].select_nth_unstable_by(k, f64::total_cmp).1
}

impl Work {
    fn class(self) -> usize {
        // Separate pure batches, small refreshes and substantial mixed builds.
        match (self.build, self.refit) {
            (0, _) => 0,
            (_, 0) => 3,
            (n, m) => 1 + usize::from(n > m / 8),
        }
    }
}

pub(super) struct Frame {
    work: Work,
    build: f64,
    refit: f64,
    corrections: [f64; 4],
    limit: f64,
}

impl Frame {
    fn baseline(&self, work: Work) -> f64 {
        work.build as f64 * self.build + work.refit as f64 * self.refit
    }

    pub(super) fn admit(&mut self, triangles: u32) -> bool {
        let n = u64::from(triangles);
        let Some(refit) = self.work.refit.checked_sub(n) else {
            return false;
        };
        let next = Work {
            refit,
            build: self.work.build + n,
        };
        let predicted = self.baseline(next) * self.corrections[next.class()].exp();
        if predicted > self.limit {
            return false;
        }
        self.work = next;
        true
    }
}

impl Budget {
    pub(super) fn record(&mut self, work: Work, ns: f64) {
        if !ns.is_finite() || ns <= 0.0 {
            return;
        }
        if let Some(frame) = self.frame(work) {
            let base = frame.baseline(work);
            if base > 0.0 {
                let error = &mut self.corrections[work.class()];
                *error += 0.22 * ((ns / base).ln() - *error).clamp(-0.1, 0.1);
            }
        }
        match (work.build, work.refit) {
            (0, 0) => (),
            (0, n) => remember(&mut self.refits, (ns, ns / n as f64)),
            (n, 0) => remember(&mut self.builds, ns / n as f64),
            // Isolating a tiny build by subtracting a large refit interval
            // magnifies timestamp noise. Exclude those mixed observations.
            (n, m) if n >= m && !self.refits.is_empty() => {
                let ns = ns - self.refit_rate() * m as f64;
                if ns > 0. {
                    remember(&mut self.builds, ns / n as f64);
                }
            }
            _ => (),
        }
    }

    fn refit_rate(&self) -> f64 {
        quantile(self.refits.iter().map(|v| v.1), 50)
    }

    // Let optional work use measured slack up to the normal upper tail
    // of a refit frame. Cold start and missing GPU clocks grant no credit.
    // No credit carries over: a large BLAS cannot be executed in slices.
    pub(super) fn frame(&self, work: Work) -> Option<Frame> {
        if self.builds.is_empty() || self.refits.is_empty() {
            return None;
        }
        let refit = self.refit_rate();
        let build = quantile(self.builds.iter().copied(), 75);
        Some(Frame {
            work,
            refit,
            build: build.max(refit),
            limit: quantile(self.refits.iter().map(|v| v.0), 90),
            corrections: self.corrections,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebuild_budget_follows_the_device_and_the_dirty_set() {
        let mut budget = Budget::default();
        let light = Work {
            refit: 200,
            build: 0,
        };
        let full = Work {
            refit: 1000,
            build: 0,
        };
        assert!(budget.frame(light).is_none());
        budget.record(
            Work {
                build: 1000,
                refit: 0,
            },
            4000.,
        );
        budget.record(full, 1000.);
        assert!(!budget.frame(full).unwrap().admit(1));
        assert!(budget.frame(light).unwrap().admit(200));
        let mut mixed = budget
            .frame(Work {
                build: 100,
                ..light
            })
            .unwrap();
        assert!(mixed.admit(133));
        assert!(!mixed.admit(1));
        for _ in 0..32 {
            budget.record(
                Work {
                    build: 1000,
                    refit: 0,
                },
                9000.,
            );
        }
        assert!(budget.frame(light).unwrap().admit(100));
        assert!(!budget.frame(light).unwrap().admit(101));
        // One long outlier does not raise the allowance.
        for _ in 0..12 {
            budget.record(full, 1000.);
        }
        budget.record(full, 90000.);
        assert!(!budget.frame(light).unwrap().admit(101));
        for _ in 0..32 {
            budget.record(light, 200.);
        }
        assert!(!budget.frame(light).unwrap().admit(1));
    }
}
