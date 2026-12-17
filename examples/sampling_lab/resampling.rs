//! A finite sum with an exact RGB reference. All strategies receive the
//! same contributions and draws. Only the path parametrization changes.
use super::{
    Result,
    performance::{bytes, heap},
};
use std::{fs::File, io::Write, path::Path as Directory, time::Instant};
use tileink::{
    NativeContext,
    scene3d::sampling::{restir::*, reuse::Surface, *},
};

const W: u32 = 64;
const H: u32 = 36;
const KEYS: u32 = 4;
const WARM: u32 = 12;
const REPLAY: u32 = 16;

fn grid(strategy: Strategy) -> Frame {
    let edge = Edge {
        distance_squared: 1.,
        cosines: [0.75, 1.],
        pdf: [0.5, 0.5],
        continuation_pdf: 0.5,
        roughness: [0.5; 2],
        diffuse: false,
    };
    let paths = (0..KEYS)
        .map(|k| {
            let count = match strategy {
                Strategy::Direct => 1,
                Strategy::Indirect => 2,
                _ => 1 + k as usize % 3,
            };
            let mut edges = vec![edge; count];
            if count > 1 {
                edges[0].roughness[0] = 0.01;
            }
            Some(Path {
                rgb: [0.; 3],
                visibility: 1.,
                topology: k,
                edges,
                endpoint: Endpoint::NextEvent,
            })
        })
        .collect();
    let p = Pixel {
        surface: Surface {
            id: 0,
            depth: 2.,
            normal: [0., 0., 1.],
        },
        motion: [0.; 2],
        alternate: None,
        primary_footprint: 1.,
        paths,
        proposals: vec![Proposal::Terminated],
    };
    Frame {
        size: [W, H],
        number: 0,
        generation: 1,
        pixels: vec![p; (W * H) as usize],
    }
}

// Translate the receivers and animate a visibility boundary separately.
fn update(input: &mut Frame, rng: Sampler, t: u32, moving: bool) {
    input.number = t;
    let offset = if moving { t } else { 0 };
    for (i, p) in input.pixels.iter_mut().enumerate() {
        let [x, y] = [i as u32 % W, i as u32 / W];
        let u = x.wrapping_sub(offset) % W;
        p.surface.id = u / 32;
        p.motion = [if moving { -1. } else { 0. }, 0.];
        let Some(bits) = rng
            .frame(t)
            .sample_bits(Address::new([x, y], Domain::LightChoice), 0)
        else {
            unreachable!("sample zero belongs to every block")
        };
        let key = bits >> 30;
        p.proposals[0] = Proposal::Draw {
            key,
            pdf: 1. / KEYS as f32,
        };
        for (k, path) in p.paths.iter_mut().flatten().enumerate() {
            let dx = (u as f32 - 12. - k as f32 * 13.) / 9.;
            let dy = (y as f32 - 7. - (k % 2) as f32 * 20.) / 11.;
            let signal = 0.02 + 0.62 / (1. + dx * dx + dy * dy);
            path.rgb = [0.55 + 0.15 * k as f32, 0.8, 1. - 0.18 * k as f32].map(|v| signal * v);
            path.visibility = if k == 1 && (x + offset + y / 2) % W < 15 {
                0.
            } else {
                1.
            };
        }
    }
}

trait Workload {
    fn reset(&mut self);
    fn prepare(&mut self, t: u32, moving: bool);
    fn run(&mut self) -> Result<tileink::NativeSubmission>;
    fn read(&self) -> Result<Vec<Estimate>>;
    fn bytes(&self) -> u64;
}
struct Dense {
    input: Frame,
    rng: Sampler,
    view: GpuRestir,
}
impl Workload for Dense {
    fn reset(&mut self) {
        self.view.reset();
    }
    fn prepare(&mut self, t: u32, moving: bool) {
        update(&mut self.input, self.rng, t, moving);
    }
    fn run(&mut self) -> Result<tileink::NativeSubmission> {
        Ok(self.view.run(&self.input)?)
    }
    fn read(&self) -> Result<Vec<Estimate>> {
        Ok(self.view.read()?)
    }
    fn bytes(&self) -> u64 {
        self.view.texture_bytes()
    }
}

// Direct f64 integration, independent of the payload and of GPU math.
fn reference(i: usize, offset: u32) -> [f64; 3] {
    let x = i as u32 % W;
    let y = i as u32 / W;
    let u = x.wrapping_sub(offset) % W;
    let mut sum = [0.; 3];
    for k in 0..KEYS {
        if k == 1 && (x + offset + y / 2) % W < 15 {
            continue;
        }
        let dx = (f64::from(u) - 12. - 13. * f64::from(k)) / 9.;
        let dy = (f64::from(y) - 7. - 20. * f64::from(k % 2)) / 11.;
        let energy = 0.02 + 0.62 / (1. + dx * dx + dy * dy);
        for (out, albedo) in
            sum.iter_mut()
                .zip([0.55 + 0.15 * f64::from(k), 0.8, 1. - 0.18 * f64::from(k)])
        {
            *out += albedo * energy;
        }
    }
    sum
}
fn errors(view: &mut impl Workload, moving: bool) -> Result<(f64, f64, f64)> {
    view.reset();
    let mut prev = vec![[0.; 3]; (W * H) as usize];
    let (mut bias, mut error, mut delta) = (0., 0., 0.);
    for t in 0..WARM + REPLAY {
        view.prepare(t, moving);
        view.run()?.wait()?;
        if t + 1 < WARM {
            continue;
        }
        let estimates = view.read()?;
        // Walk right-to-left so previous-frame reprojected values stay live.
        for (i, v) in estimates.iter().enumerate().rev() {
            let exact = reference(i, if moving { t } else { 0 });
            for (c, estimated) in v.rgb.into_iter().enumerate() {
                let e = f64::from(estimated) - exact[c];
                if t >= WARM {
                    bias += e;
                    error += e * e;
                    if !moving || i % W as usize != 0 {
                        delta += (e - prev[i - usize::from(moving)][c]).powi(2);
                    }
                }
                prev[i][c] = e;
            }
        }
    }
    let n = f64::from(3 * H * REPLAY);
    Ok((
        bias / (n * f64::from(W)),
        (error / (n * f64::from(W))).sqrt(),
        (delta / (n * f64::from(W - u32::from(moving)))).sqrt(),
    ))
}

fn record(
    ctx: &NativeContext,
    file: &mut File,
    frames: u32,
    label: &str,
    base: Option<u64>,
    mut v: impl Workload,
) -> Result<()> {
    let mut ms = Vec::with_capacity(frames as usize);
    let mut elapsed = 0.;
    let mut observed = heap(ctx);
    for t in 0..WARM + frames {
        v.prepare(t, true);
        let start = Instant::now();
        let duration = v
            .run()?
            .wait_with_gpu_time()?
            .ok_or("missing ReSTIR timestamp")?;
        if t >= WARM {
            elapsed += start.elapsed().as_secs_f64();
            ms.push(duration.as_secs_f64() * 1000.);
        }
        if t % 8 == 0 {
            observed = observed.max(heap(ctx));
        }
    }
    ms.sort_unstable_by(f64::total_cmp);
    let p50 = f64::midpoint(ms[(ms.len() - 1) / 2], ms[ms.len() / 2]);
    let p95 = ms[(ms.len() * 95).div_ceil(100) - 1];
    let p99 = ms[(ms.len() * 99).div_ceil(100) - 1];
    let fps = f64::from(frames) / elapsed;
    let (bias, rmse, still) = errors(&mut v, false)?;
    let (_, moving, delta) = errors(&mut v, true)?;
    println!(
        "ReSTIR {label} {fps:.1} /s {p50:.4} / {p95:.4} / {p99:.4} ms, RMSE {rmse:.5} motion delta {delta:.5}"
    );
    writeln!(
        file,
        "{label},{fps},{p50},{p95},{p99},{},{},{},{bias},{rmse},{still},{moving},{delta}",
        bytes(base),
        bytes(observed),
        v.bytes()
    )?;
    Ok(())
}
fn report(out: &Directory, name: &str) -> Result<File> {
    let mut file = File::create(out.join(name))?;
    writeln!(
        file,
        "case,fps,gpu_ms_p50,gpu_ms_p95,gpu_ms_p99,heap_base_bytes,heap_observed_bytes,texture_bytes,bias,rmse,static_rms,motion_rmse,motion_rms"
    )?;
    Ok(file)
}
pub(super) fn measure(ctx: &NativeContext, frames: u32, out: &Directory) -> Result<()> {
    let d = SamplingDevice::new(ctx);
    let rng = Sampler::new(165, Sequences::uniform(Sequence::Pcg), 1)?;
    let mut file = report(out, "restir.csv")?;
    let enhanced = Settings::new(Strategy::Enhanced);
    for (label, s) in [
        (
            "Initial",
            Settings {
                spatial_passes: 0,
                history_limit: 0,
                ..enhanced
            },
        ),
        ("DI", Settings::new(Strategy::Direct)),
        ("GI", Settings::new(Strategy::Indirect)),
        ("PT", Settings::new(Strategy::Path)),
        (
            "EnhancedFixed",
            Settings {
                duplication: None,
                ..enhanced
            },
        ),
        ("Enhanced", enhanced),
    ] {
        let base = heap(ctx);
        let view = GpuRestir::new(&d, s)?;
        record(
            ctx,
            &mut file,
            frames,
            label,
            base,
            Dense {
                input: grid(s.strategy),
                rng,
                view,
            },
        )?;
    }
    ablation::measure(ctx, frames, out, &d)
}

#[path = "ablation.rs"]
mod ablation;
