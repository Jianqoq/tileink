//! Keep the same final animation phase across measurement lengths.
pub const WARMUP: usize = 6;
pub fn last() -> Result<usize, Box<dyn std::error::Error>> {
    let cycles = std::env::var("TILEINK_QUERY_CYCLES").map_or(Ok(18), |s| s.parse::<usize>())?;
    if !(1..=10000).contains(&cycles) {
        return Err("expected 1..=10000 cycles".into());
    }
    Ok(12 * cycles)
}
pub fn percentiles(times: &mut [f64]) -> [f64; 3] {
    if std::env::var_os("TILEINK_QUERY_TRACE").is_some() {
        println!("gpu_trace={times:?}");
    }
    times.sort_by(f64::total_cmp);
    let n = times.len();
    println!("samples={n} max_ms={:.6}", times[n - 1]);
    [50, 95, 99].map(|p| times[(n * p).div_ceil(100) - 1])
}

/// Context-relative heap deltas, sampled after completion. Missing heap
/// counters are reported as unavailable rather than a fabricated zero.
#[derive(Default)]
pub struct Memory {
    first: Option<u64>,
    last: u64,
    peak: u64,
}
impl Memory {
    pub fn observe(&mut self, before: u64, after: u64) {
        self.last = after.saturating_sub(before);
        self.first.get_or_insert(self.last);
        self.peak = self.peak.max(self.last);
    }
    pub fn report(&self) -> f64 {
        let Some(first) = self.first else {
            return f64::NAN;
        };
        let mib = 1_048_576.;
        println!(
            "start_mib={:.3} end_mib={:.3}",
            first as f64 / mib,
            self.last as f64 / mib
        );
        self.peak as f64 / mib
    }
}
