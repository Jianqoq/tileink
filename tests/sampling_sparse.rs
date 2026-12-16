#[path = "support/resampling.rs"]
mod data;
#[path = "support/graphics.rs"]
mod graphics;
use tileink::scene3d::sampling::{resident::*, restir::*, *};
const CALLBACKS: &str = include_str!("support/transport.hlsli");
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
#[test]
fn compacted_jobs_match_lazy_reference_across_partial_groups() -> Result<()> {
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    let mut bank = Vec::new();
    for i in 0..16 {
        bank.push([(i % 4) as f32, 0., 0.25, 1.]);
    }
    let proposals = d.upload([16, 1], &bank)?;
    let [w, h] = [13, 9];
    let n = (w * h) as usize;
    for strategy in [
        Strategy::Enhanced,
        Strategy::Path,
        Strategy::Indirect,
        Strategy::Direct,
    ] {
        let s = Settings {
            radius: 1.2,
            compact_replay: true,
            ..Settings::new(strategy)
        };
        let mut gpu = GpuSparse::new(&d, [w, h], s, CALLBACKS)?;
        let mut cpu = Restir::new(s)?;
        let rng = Sampler::new(s.seed, Sequences::uniform(Sequence::Pcg), 1)?;
        for t in 0..5 {
            let mut scene = vec![[0.; 4]; 4 * n];
            let mut f = data::frame(w, h);
            f.number = t;
            for (i, p) in f.pixels.iter_mut().enumerate() {
                let pos = [i as u32 % w, i as u32 / w];
                scene[i] = [0., 0., 1., 1.];
                scene[n + i] = [5., 4., 0., 0.];
                scene[2 * n + i] = [-1., 0., 0., 0.];
                scene[3 * n + i] = [1., 0.5 + (t as f32) * 0.125, 0.25, 1.];
                p.motion = [-1., 0.];
                p.alternate = Some([0., 0.]);
                let uv = rng
                    .frame(t)
                    .sample_2d(Address::new(pos, Domain::LightChoice).at(0, 2), 0)
                    .unwrap();
                p.paths.clear();
                p.proposals[0] = Proposal::Draw {
                    key: 0xfabc_0000 | ((uv[0] * 16.) as u32 % 4),
                    pdf: 0.25,
                };
            }
            let tex = d.upload([w, h * 4], &scene)?;
            gpu.run(Inputs {
                number: t,
                generation: 0,
                receivers: &tex,
                proposals: &proposals,
                draws: 1,
                candidates: 1,
                allocation: None,
            })?
            .wait()?;
            let result = gpu.read()?;
            let expected = cpu.run_with(&f, |r| {
                let k = r.key & 3;
                let len = match strategy {
                    Strategy::Direct => 1,
                    Strategy::Indirect => 2,
                    _ => k as usize + 1,
                };
                let mut p = data::path(len, 0.);
                p.rgb =
                    [1., 0.5 + r.frame as f32 * 0.125, 0.25].map(|v| v * (0.25 + 0.25 * k as f32));
                p.endpoint = Endpoint::NextEvent;
                p.topology = 16 + k;
                for (j, e) in p.edges.iter_mut().enumerate() {
                    e.pdf = [1.; 2];
                    e.cosines = [1.; 2];
                    e.continuation_pdf = 1.;
                    e.roughness[0] = if j + 1 == len { 0.6 } else { 0. };
                }
                Some(p)
            })?;
            for (i, (&a, &b)) in result.iter().zip(expected).enumerate() {
                let near = |x: f32, y: f32| (x - y).abs() <= 2e-4 * (1. + y.abs());
                assert!(
                    a.key == b.key
                        && a.origin == b.origin
                        && a.age == b.age
                        && near(a.confidence, b.confidence)
                        && near(a.weight, b.weight)
                        && near(a.duplication, b.duplication)
                        && a.rgb.into_iter().zip(b.rgb).all(|(x, y)| near(x, y)),
                    "{strategy:?} frame {t} pixel {i}: {a:?} vs {b:?}"
                );
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}
#[test]
fn generated_bank_adaptive_budget_and_sparse_history() -> Result<()> {
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    let mut dist = GpuDistribution::new(&d, [4, 1], Table::Alias)?;
    let weights = d.upload([4, 1], &[[1.; 4]; 4])?;
    dist.update(&weights)?.wait()?;
    let mut tiles = GpuTiles::new(&d, 4, 8)?;
    tiles.generate(&dist, 7, 0)?.wait()?;
    let scene = d.upload(
        [1, 4],
        &[[0., 0., 1., 1.], [1., 0., 0., 0.], [0.; 4], [1.; 4]],
    )?;
    let mut g = GpuSparse::new(
        &d,
        [1, 1],
        Settings {
            spatial_passes: 0,
            ..Settings::new(Strategy::Enhanced)
        },
        CALLBACKS,
    )?;
    let mut b = GpuBudget::new(&d, [1, 1])?;
    b.allocate(
        Adaptive {
            min: 1,
            target: 3,
            max: 6,
            ..Adaptive::default()
        },
        &d.upload([1, 1], &[[1.; 4]])?,
    )?
    .wait()?;
    for t in 0..3 {
        g.run(Inputs {
            number: t,
            generation: t / 2,
            receivers: &scene,
            proposals: tiles.output().unwrap(),
            allocation: Some(b.texture()),
            draws: 6,
            candidates: 5,
        })?
        .wait()?;
        let a = g.read()?[0];
        assert_eq!(a.confidence, if t == 1 { 6. } else { 3. });
        assert!(a.weight > 0. && a.key.unwrap() >> 16 == 0xfabc);
    }
    g.reset();
    assert!(g.read().is_err());
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn failed_prefix_does_not_import_history_or_abort_other_lanes() -> Result<()> {
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    let proposals = d.upload([1, 1], &[[3., 0., 1., 1.]])?;
    let mut scene = vec![[0., 0., 1., 1.]; 4 * 8];
    scene[16..24].fill([0.; 4]);
    for i in 0..8 {
        scene[24 + i] = [1., 1., 1., if i % 2 == 0 { 0. } else { 1. }];
    }
    let image = d.upload([8, 4], &scene)?;
    let mut prior = None;
    for compact_replay in [false, true] {
        let mut g = GpuSparse::new(
            &d,
            [8, 1],
            Settings {
                compact_replay,
                spatial_passes: 0,
                duplication: None,
                ..Settings::new(Strategy::Enhanced)
            },
            CALLBACKS,
        )?;
        for number in 0..3 {
            g.run(Inputs {
                number,
                generation: 0,
                receivers: &image,
                proposals: &proposals,
                draws: 1,
                candidates: 1,
                allocation: None,
            })?
            .wait()?;
        }
        let estimates = g.read()?;
        for (i, x) in estimates.iter().enumerate() {
            assert!((x.rgb[0] - 1.).abs() < 0.0001, "{x:?}");
            if i % 2 == 0 {
                assert_eq!(x.age, 0);
            }
        }
        assert!(estimates.iter().any(|x| x.age > 0));
        let raw = d.read_f32(g.texture().unwrap())?;
        if let Some(other) = prior {
            assert_eq!(raw, other);
        }
        prior = Some(raw);
    }
    ctx.check_validation()?;
    Ok(())
}

// The four exact contributions are 0.25, 0.50, 0.75, 1.00.
// Rejected draws stay in the denominator. This catches applying roulette
// twice, normalizing by survivors, and forgetting the proxy correction.
#[test]
fn gpu_proxy_resampling_and_roulette_preserve_the_known_sum() -> Result<()> {
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    let proposals = d.upload(
        [4, 1],
        &[
            [0., 0., 0.25, 1.],
            [1., 0., 0.25, 1.],
            [2., 0., 0.25, 1.],
            [3., 0., 0.25, 1.],
        ],
    )?;
    let n = 256usize;
    let scene = d.upload([256, 1024], &vec![[1.; 4]; 4 * n * n])?;
    let code = format!("#define TEST_SURVIVAL 1\n{CALLBACKS}");
    let s = Settings {
        history_limit: 0,
        spatial_passes: 0,
        ..Settings::new(Strategy::Enhanced)
    };
    let mut view = GpuSparse::new(&d, [256, 256], s, &code)?;
    let (mut sum, mut second, mut empty) = (0., 0., 0);
    for number in 0..4 {
        view.run(Inputs {
            number,
            generation: 0,
            receivers: &scene,
            proposals: &proposals,
            draws: 2,
            candidates: 5,
            allocation: None,
        })?
        .wait()?;
        for r in view.read()? {
            let x = f64::from(r.rgb[0]);
            sum += x;
            second += x * x;
            empty += usize::from(r.key.is_none());
        }
    }
    let count = 4. * 256. * 256.;
    let avg = sum / count;
    let se = ((second / count - avg.powi(2)) / (count - 1.)).sqrt();
    assert!(
        empty > 0 && se > 0. && (avg - 2.5).abs() <= 6. * se,
        "{avg} +/- {se} with {empty} empty"
    );
    println!("GPU RIS + roulette mean {avg:.6}, standard error {se:.6}");
    ctx.check_validation()?;
    Ok(())
}
