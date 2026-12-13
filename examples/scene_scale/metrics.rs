//! Measure through submission. Sample device memory and wait for all passes
//! outside the CPU interval. Timed and untimed runs use the same camera path.
use super::device::DemoResult;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tileink::{Image, NativeContext, NativeSubmission};

pub const SAMPLES: usize = 48;
pub const WARMUP: usize = 8;

/// For the opaque sphere field, coverage can shift by one pixel at a
/// silhouette. Check both directions so a missing object cannot pass on
/// the strength of a small average color difference.
pub fn compare_coverage(full: &Image, lod: &Image) -> DemoResult<usize> {
    if (full.width, full.height) != (lod.width, lod.height) || full.pixels.iter().all(|&p| p == 0) {
        return Err("unexpected extent or empty reference".into());
    }
    let w = full.width as usize;
    let h = full.height as usize;
    let covered = |p: u32| p.to_le_bytes()[3] != 0;
    let mut changed = 0;
    for (i, (&a, &b)) in full.pixels.iter().zip(&lod.pixels).enumerate() {
        if covered(a) == covered(b) {
            continue;
        }
        changed += 1;
        let other = if covered(a) { lod } else { full };
        let (x, y) = (i % w, i / w);
        let nearby = (y.saturating_sub(1)..=(y + 1).min(h - 1)).any(|row| {
            (x.saturating_sub(1)..=(x + 1).min(w - 1))
                .any(|col| covered(other.pixels[row * w + col]))
        });
        if !nearby {
            return Err(format!("coverage shifted by more than one pixel at ({x}, {y})").into());
        }
    }
    Ok(changed)
}

#[derive(Default)]
pub struct Metrics {
    cpu: Vec<Duration>,
    wall: Vec<Duration>,
    gpu: Vec<Duration>,
    peak: Option<u64>,
    first: Option<(Duration, Duration, Option<Duration>)>,
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.
}

fn timings(mut values: Vec<Duration>, cold: Duration) -> Value {
    values.sort_unstable();
    let percentile = |p: usize| ms(values[(values.len() * p).div_ceil(100) - 1]);
    json!({ "first": ms(cold), "p50": percentile(50), "p95": percentile(95) })
}

impl Metrics {
    pub fn record(
        &mut self,
        ctx: &NativeContext,
        frame: usize,
        start: Instant,
        receipts: Vec<NativeSubmission>,
        timing: bool,
    ) -> DemoResult {
        let elapsed = start.elapsed();
        self.peak = self.peak.max(ctx.memory_usage().map(|m| m.used_bytes));
        let mut total = Duration::ZERO;
        for ticket in receipts {
            if timing {
                total += ticket.wait_with_gpu_time()?.ok_or("missing timestamp")?;
            } else {
                ticket.wait()?;
            }
        }
        // Wall time includes the memory query, CPU/GPU overlap and queue retirement.
        let wall = start.elapsed();
        if frame == 0 {
            self.first = Some((elapsed, wall, timing.then_some(total)));
        }
        if frame >= WARMUP {
            self.cpu.push(elapsed);
            self.wall.push(wall);
            if timing {
                self.gpu.push(total);
            }
        }
        Ok(())
    }

    pub fn report(self) -> DemoResult<Value> {
        let (cpu, wall, gpu) = self.first.ok_or("no measurements")?;
        Ok(json!({
            "cpu_ms": timings(self.cpu, cpu),
            "wall_ms": timings(self.wall, wall),
            "gpu_ms": gpu.map(|first| timings(self.gpu, first)),
            "sampled_peak_bytes": self.peak,
        }))
    }
}
