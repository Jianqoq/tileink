//! Profile resident sampling maps with a moving row. The immutable pair
//! stands in for a GPU producer. Readback only occurs after all timed frames.
#[cfg(tileink_native_runtime)]
#[path = "../tests/support/graphics.rs"]
mod graphics;
#[cfg(not(tileink_native_runtime))]
fn main() {}
#[cfg(tileink_native_runtime)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::time::Instant;
    use tileink::scene3d::sampling::{
        SamplingDevice,
        resident::{GpuDistribution, Table},
    };
    let mut ctx = graphics::context()?;
    ctx.set_gpu_timing(true)?;
    let d = SamplingDevice::new(&ctx);
    let initial = ctx.memory_usage();
    let size = [1024, 512];
    let mut pixels = vec![[1., 0., 0., 0.]; 1024 * 512];
    let a = d.upload(size, &pixels)?;
    pixels[511 * 1024..].fill([2.; 4]);
    let b = d.upload(size, &pixels)?;
    let mut table = GpuDistribution::new(&d, size, Table::Grid)?;
    let masked = std::env::args().nth(1).as_deref() == Some("rows");
    let mut flags = [[0.; 4]; 512];
    flags[511][0] = 1.;
    let dirty = d.upload([1, 512], &flags)?;
    let mut times = Vec::new();
    let mut wall = 0.;
    let mut peak = 0;
    for i in 0..37 {
        let src = if i % 2 == 0 { &b } else { &a };
        let start = Instant::now();
        let job = if masked && i > 0 {
            table.update_rows(src, &dirty)?
        } else {
            table.update(src)?
        };
        let t = job
            .wait_with_gpu_time()?
            .ok_or("missing GPU time")?
            .as_secs_f64()
            * 1000.;
        if i >= 6 {
            wall += start.elapsed().as_secs_f64();
            times.push(t);
            if let Some((x, y)) = initial.zip(ctx.memory_usage()) {
                peak = peak.max(y.used_bytes.saturating_sub(x.used_bytes));
            }
        }
    }
    let out = d.read_f32(table.output().ok_or("missing grid")?)?;
    let mut error = 0_f32;
    let mut hash = 0u64;
    for (p, r) in out.iter().enumerate() {
        let expected = if p / 1024 == 511 { 2. } else { 1. } / (513. * 1024.);
        error = error.max((r[2] - expected).abs());
        if r[3] != 1. || !r[2].is_finite() || error > 1e-9 {
            return Err("invalid probability".into());
        }
        for v in r {
            hash = hash.wrapping_mul(16_777_619) ^ u64::from(v.to_bits());
        }
    }
    times.sort_by(f64::total_cmp);
    println!(
        "fps={:.2} gpu={:.5} p95={:.5} mem={:.2} hash={hash:x} pmf_error={error:e}",
        31. / wall,
        times[15],
        times[29],
        peak as f64 / 1_048_576.
    );
    Ok(())
}
