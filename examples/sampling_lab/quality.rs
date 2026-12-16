use super::{Result, SPP, trial::Trial};
use std::io::Write;
use tileink::scene3d::sampling::{
    diagnostics::{self, ErrorStats},
    *,
};
const W: usize = 64;
const PIXELS: usize = W * W;
const LABELS: [&str; 6] = ["all", "checker", "line", "power", "triangle", "hdr"];

fn subset(values: &[f32], signal: usize) -> Vec<f32> {
    values
        .as_chunks::<W>()
        .0
        .iter()
        .enumerate()
        .filter(|(i, _)| signal == 0 || (i % W) % 5 + 1 == signal)
        .flat_map(|(_, row)| row.iter().copied())
        .collect()
}

pub fn evaluate(device: &SamplingDevice, seq: Sequence, out: &mut impl Write) -> Result<()> {
    let size = [W as u32; 2];
    let mut grid = SampleGrid::new(device, size, seq)?;
    let reference = |offset| {
        (0..PIXELS)
            .map(|i| diagnostics::reference([(i % W) as u32, (i / W) as u32], offset))
            .collect::<Vec<_>>()
    };
    let exact = reference(0).repeat(16);
    for (n, adaptive) in SPP.into_iter().map(|n| (n, false)).chain([(4, true)]) {
        let mode = if adaptive { "adaptive" } else { "fixed" };
        let mut frames = Vec::new();
        let mut rms = [[0.; 2]; 6];
        let mut low = 0.;
        let mut peak = 0.;
        for moving in 0..2 {
            let mut trial = Trial::new(device, size, seq, n, adaptive)?;
            let mut prev = Vec::new();
            for frame in 0..16 {
                let (allocation, job) = trial.step(&mut grid, frame, moving as u32)?;
                job.wait()?;
                if let Some(a) = allocation {
                    a.wait()?;
                }
                let image = grid.read()?;
                let residual = image
                    .iter()
                    .zip(reference(frame * moving as u32))
                    .map(|(v, r)| v[0] - r)
                    .collect::<Vec<_>>();
                if moving == 0 {
                    frames.extend(image.iter().map(|v| v[0]));
                    let spectrum = diagnostics::spectrum(&residual)?;
                    low += spectrum.low_fraction / 16.;
                    peak += spectrum.peak_fraction / 16.;
                }
                if !prev.is_empty() {
                    for (signal, row) in rms.iter_mut().enumerate() {
                        let delta = diagnostics::flicker(
                            &subset(&prev, signal),
                            &subset(&residual, signal),
                            W,
                            moving,
                        )?;
                        row[moving] += delta * delta;
                    }
                }
                prev = residual;
            }
        }
        for (i, label) in LABELS.iter().enumerate() {
            let m = ErrorStats::measure(&subset(&frames, i), &subset(&exact, i))?;
            let [still, motion] = rms[i].map(|s| (s / 15.).sqrt());
            write!(
                out,
                "{seq:?},{mode},{n},{label},{:.9},{:.9},{:.9},{:.9},{:.9},{motion:.9},{still:.9},",
                m.bias, m.mae, m.rmse, m.variance, m.max
            )?;
            if i == 0 {
                writeln!(out, "{low:.9},{peak:.9}")?;
            } else {
                writeln!(out, ",")?;
            }
        }
    }
    Ok(())
}
