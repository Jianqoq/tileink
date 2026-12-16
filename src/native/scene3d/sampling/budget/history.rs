use super::{Adaptive, SamplingError, allocate_tile};
use crate::scene3d::sampling::reuse::{Gate, Surface, reproject};

/// Running statistics use Welford's update instead of E[x²]-E[x]² for
/// signals with a large DC component. Variance here is sample variance.
#[derive(Default, Clone, Copy, Debug)]
pub struct Statistics {
    n: u32,
    mean: f64,
    m2: f64,
}
impl Statistics {
    /// # Errors
    /// Reject non-finite observations and counter overflow.
    pub fn add(&mut self, x: f32) -> Result<(), SamplingError> {
        if !x.is_finite() {
            return Err(SamplingError("nonfinite sample"));
        }
        self.n = self
            .n
            .checked_add(1)
            .ok_or(SamplingError("statistics overflow"))?;
        let delta = f64::from(x) - self.mean;
        self.mean += delta / f64::from(self.n);
        self.m2 += delta * (f64::from(x) - self.mean);
        Ok(())
    }
    #[must_use]
    pub const fn count(self) -> u32 {
        self.n
    }
    #[must_use]
    pub const fn mean(self) -> f32 {
        self.mean as f32
    }
    #[must_use]
    pub fn variance(self) -> f32 {
        if self.n < 2 {
            return 0.;
        }
        (self.m2 / f64::from(self.n - 1)).min(f64::from(f32::MAX)) as f32
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Observation {
    pub surface: Surface,
    pub motion: [f32; 2],
    pub stats: Statistics,
}
#[derive(Clone, Copy, Debug)]
struct Cell {
    surface: Surface,
    mean: f32,
    variance: f32,
    change: f32,
}

/// Explicit per-view double buffer. Resize, a skipped frame, or reset
/// discards correspondence. No hardware resource and no global registry.
#[derive(Default)]
pub struct History {
    size: [u32; 2],
    frame: Option<u32>,
    previous: Vec<Cell>,
    next: Vec<Cell>,
}
impl History {
    pub const fn reset(&mut self) {
        self.frame = None;
    }
    /// Consume independent pilot observations or the completed previous
    /// estimate. Never incorporate these values as new samples a second time.
    /// # Errors
    /// A missing observation, invalid budget or extent leaves history intact.
    pub fn allocate(
        &mut self,
        size: [u32; 2],
        frame: u32,
        input: &[Observation],
        gate: Gate,
        b: Adaptive,
        counts: &mut [u32],
    ) -> Result<(), SamplingError> {
        b.validate()?;
        let [w, h] = size;
        if size.contains(&0)
            || w.checked_mul(h).map(|n| n as usize) != Some(input.len())
            || counts.len() != input.len()
            || input.iter().any(|o| o.stats.count() == 0)
        {
            return Err(SamplingError("invalid sampling history input"));
        }
        let reuse = size == self.size && self.frame.is_some_and(|n| n.wrapping_add(1) == frame);
        self.next.clear();
        for (i, &o) in input.iter().enumerate() {
            let p = [i as u32 % w, i as u32 / w];
            let donor = reproject(size, p, o.motion)
                .filter(|_| reuse)
                .and_then(|j| self.previous.get(j))
                .filter(|d| gate.accepts(o.surface, d.surface));
            let mut c = Cell {
                surface: o.surface,
                mean: o.stats.mean(),
                variance: o.stats.variance(),
                change: 0.,
            };
            if let Some(old) = donor {
                let delta = c.mean - old.mean;
                c.change = delta.abs();
                if o.stats.count() == 1 {
                    c.variance = old.variance;
                }
                c.variance = 0.75 * (old.variance + 0.25 * delta * delta) + 0.25 * c.variance;
                c.mean = old.mean + 0.25 * delta;
            }
            self.next.push(c);
        }
        for y in (0..h).step_by(8) {
            for x in (0..w).step_by(8) {
                let index = |j: u32| {
                    let (xx, yy) = (x + j % 8, y + j / 8);
                    (xx < w && yy < h).then(|| (xx + yy * w) as usize)
                };
                let scores = std::array::from_fn(|j| {
                    index(j as u32).map_or(0., |k| {
                        let c = self.next[k];
                        b.priority(c.variance, c.change)
                    })
                });
                for (j, n) in allocate_tile(b, &scores)?.into_iter().enumerate() {
                    if let Some(k) = index(j as u32) {
                        counts[k] = n;
                    }
                }
            }
        }
        self.frame = Some(frame);
        self.size = size;
        std::mem::swap(&mut self.next, &mut self.previous);
        Ok(())
    }
}
