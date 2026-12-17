//! No scene, camera or lighting dependency. Run with --release. The first
//! optional argument selects an output directory, the second the timed frame
//! count. All quality readbacks are outside the performance measurement.
#[path = "../../tests/support/graphics.rs"]
mod graphics;
mod performance;
mod quality;
mod resampling;
mod trial;

use std::{
    error::Error,
    fs::{self, File},
    io::{BufWriter, Write},
    path::PathBuf,
};
use tileink::scene3d::sampling::*;

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const ORIGIN: Address = Address::new([0, 0], Domain::User);
const SPP: [u32; 7] = [1, 2, 4, 8, 16, 64, 256];

fn main() -> Result<()> {
    let mut ctx = graphics::context()?;
    let mut args = std::env::args_os().skip(1);
    let out = args.next().map_or_else(
        || PathBuf::from(format!("target/sampling-{:?}", ctx.backend())),
        PathBuf::from,
    );
    let frames = args
        .next()
        .map_or(Ok(64), |x| x.to_string_lossy().parse::<u32>())?;
    if !(20..=10000).contains(&frames) || args.next().is_some() {
        return Err("usage: sampling_lab [output_directory] [20..10000]".into());
    }
    fs::create_dir_all(&out)?;
    ctx.set_gpu_timing(true)?;
    println!(
        "Sampling Lab {:?}, 640x360, {frames} timed dispatches per case",
        ctx.backend()
    );
    let mut quality = BufWriter::new(File::create(out.join("quality.csv"))?);
    let mut perf = BufWriter::new(File::create(out.join("performance.csv"))?);
    writeln!(
        quality,
        "sequence,mode,spp,signal,bias,mae,rmse,variance,max_error,motion_rms,static_rms,low_frequency,peak_bin"
    )?;
    writeln!(
        perf,
        "sequence,mode,spp,fps,gpu_ms_p50,gpu_ms_p95,gpu_ms_p99,heap_base_bytes,heap_observed_bytes,texture_bytes,table_bytes"
    )?;
    for seq in Sequence::ALL {
        let device = SamplingDevice::new(&ctx);
        quality::evaluate(&device, seq, &mut quality)?;
        performance::evaluate(&ctx, &device, seq, frames, &mut perf)?;
    }
    perf.flush()?;
    quality.flush()?;
    resampling::measure(&ctx, frames, &out)?;
    ctx.check_validation()?;
    println!("Report {}", out.display());
    Ok(())
}
