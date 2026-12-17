use super::{Result, SPP, trial::Trial};
use std::{io::Write, time::Instant};
use tileink::{NativeContext, scene3d::sampling::*};

const SIZE: [u32; 2] = [640, 360];
const WARM: u32 = 12;
pub(super) fn heap(ctx: &NativeContext) -> Option<u64> {
    ctx.memory_usage().map(|m| m.used_bytes)
}
pub(super) fn bytes(value: Option<u64>) -> String {
    value.map(|v| v.to_string()).unwrap_or_default()
}

pub fn evaluate(
    ctx: &NativeContext,
    device: &SamplingDevice,
    seq: Sequence,
    frames: u32,
    out: &mut impl Write,
) -> Result<()> {
    let baseline = heap(ctx);
    let mut grid = SampleGrid::new(device, SIZE, seq)?;
    // An adaptive frame reuses the preceding stationary statistics. No CPU
    // transfer is hidden in this comparison. Count the allocator timestamp too.
    for (n, adaptive) in SPP.into_iter().map(|n| (n, false)).chain([(4, true)]) {
        let mode = if adaptive { "adaptive" } else { "fixed" };
        let mut trial = Trial::new(device, SIZE, seq, n, adaptive)?;
        let mut times = Vec::with_capacity(frames as usize);
        let mut observed = heap(ctx);
        let mut elapsed = 0.;
        for f in 0..frames + WARM {
            let start = Instant::now();
            let (alloc, job) = trial.step(&mut grid, f, 0)?;
            let mut ms = job
                .wait_with_gpu_time()?
                .ok_or("no dispatch timestamp")?
                .as_secs_f64()
                * 1000.;
            if let Some(alloc) = alloc {
                ms += alloc
                    .wait_with_gpu_time()?
                    .ok_or("no allocation timestamp")?
                    .as_secs_f64()
                    * 1000.;
            }
            if f >= WARM {
                elapsed += start.elapsed().as_secs_f64();
                times.push(ms);
            }
            if f % 8 == 0 {
                observed = observed.max(heap(ctx));
            }
        }
        times.sort_unstable_by(f64::total_cmp);
        let median = f64::midpoint(times[(times.len() - 1) / 2], times[times.len() / 2]);
        let p95 = times[(95 * times.len()).div_ceil(100) - 1];
        let p99 = times[(99 * times.len()).div_ceil(100) - 1];
        let fps = f64::from(frames) / elapsed;
        let textures = SIZE[0] * SIZE[1] * 16 * (1 + 2 * u32::from(adaptive));
        writeln!(
            out,
            "{seq:?},{mode},{n},{fps:.3},{median:.6},{p95:.6},{p99:.6},{},{},{textures},{}",
            bytes(baseline),
            bytes(observed),
            device.table_bytes()
        )?;
        println!("{seq:?} {mode} {n:3} spp {fps:8.1} fps {median:.4} / {p95:.4} / {p99:.4} ms");
    }
    Ok(())
}
