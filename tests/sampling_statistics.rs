#[path = "support/resampling.rs"]
mod data;
#[path = "support/sampling64.rs"]
mod oracle;
use oracle::{Independent, Moments};
use tileink::scene3d::sampling::{distribution::*, importance::*, restir::*, reuse::Reservoir, *};

#[test]
fn change_of_measure_and_mis_agree_with_fp64() {
    let mut random = Independent(227);
    for _ in 0..32768 {
        let pairs = std::array::from_fn::<_, 4, _>(|_| {
            (
                1 + (random.draw() * 90.) as u32,
                Pdf::new((random.draw() * 12.) as f32).unwrap(),
            )
        });
        for (mode, exponent) in [(Mis::Power, 2.), (Mis::Balance, 1.)] {
            let result = oracle::partition(
                &pairs.map(|(n, v)| (f64::from(n), f64::from(v.value()))),
                exponent,
            );
            for (i, r) in result.into_iter().enumerate() {
                assert!((r - f64::from(mode.weight(i, &pairs).unwrap())).abs() < 1e-7);
            }
        }
        let offsets =
            std::array::from_fn(|_| [random.draw() * 3., random.draw(), 0.3 + random.draw()]);
        let pdf = std::array::from_fn(|_| [0.1 + random.draw(), 0.1 + random.draw()]);
        let expected = oracle::jacobian(offsets, [0., 0., 1.], pdf);
        let samples: [_; 2] = std::array::from_fn(|i| {
            let mut v = data::path(2, 1.);
            let d = offsets[i];
            let d2 = d.iter().map(|x| x * x).sum::<f64>();
            let e = &mut v.edges[0];
            e.distance_squared = d2 as f32;
            e.cosines[1] = (d[2] / d2.sqrt()) as f32;
            e.pdf[0] = pdf[i][0] as f32;
            e.continuation_pdf = pdf[i][1] as f32;
            v.evaluate(Settings::new(Strategy::Enhanced), 1.).unwrap()
        });
        assert!(
            (f64::from(samples[0].jacobian_to(samples[1]).unwrap()) / expected - 1.).abs() < 1e-6
        );
    }
}

#[test]
fn million_reservoirs_match_enumerated_selection_and_rgb() {
    let weights = [1., 3., 2., 10.];
    let table = AliasTable::new(&weights).unwrap();
    let q = oracle::probabilities(&weights.map(f64::from));
    let rgb = [[0.; 3], [0.2, 0.9, 0.1], [1., 0., 4.], [0.1, 0.5, 0.]];
    let target = [0., 0.7, 3., 1.2];
    let (prob, mean) = oracle::ris(&rgb, &q, &target, 3);
    let mut hist = [0_u32; 4];
    let mut values: [Moments; 3] = std::array::from_fn(|_| Moments::default());
    let mut rng = Independent(77);
    let mut u = || ((rng.draw() * 16_777_216.).floor() / 16_777_216.) as f32;
    const TRIALS: u32 = 1 << 20;
    for _ in 0..TRIALS {
        let mut r = Reservoir::default();
        for _ in 0..3 {
            let draw = table.sample([u(), u()]).unwrap();
            r.offer(draw.value, target[draw.value] as f32, draw.probability, u())
                .unwrap();
        }
        let color = if let Some(&i) = r.sample() {
            hist[i] += 1;
            rgb[i].map(|x| x * r.normalization().unwrap())
        } else {
            [0.; 3]
        };
        for (m, x) in values.iter_mut().zip(color) {
            m.push(x);
        }
    }
    for (i, p) in prob.iter().enumerate() {
        let n = f64::from(TRIALS);
        assert!((f64::from(hist[i]) - n * p).abs() <= 6. * (n * p * (1. - p)).sqrt() + 1.);
    }
    for (c, m) in values.iter().enumerate() {
        let exact = oracle::integral(rgb.iter().map(|v| v[c]));
        assert!((exact - mean[c]).abs() < 1e-12);
        m.check(exact);
    }
    println!(
        "RIS trials {TRIALS} frequencies {hist:?} estimate {:?} exact {mean:?}",
        values.map(|v| v.mean)
    );
}

#[test]
fn convergence_across_scrambles_up_to_65536_spp() {
    for seq in Sequence::ALL {
        let mut rmse = [0_f64; 5];
        let mut last = Moments::default();
        for seed in 0..96 {
            let rng = Sampler::new(seed, Sequences::uniform(seq), 65536).unwrap();
            let mut sum = 0.;
            let a = Address::new([13, 17], Domain::LightSurface);
            for i in 0..65536 {
                let [x, y] = rng.sample_2d(a, i).unwrap().map(f64::from);
                sum += x * x + y * y;
                if (i + 1).is_power_of_two() && (i + 1).ilog2() % 4 == 0 {
                    let level = (i + 1).ilog2() / 4;
                    let avg = sum / f64::from(i + 1);
                    rmse[level as usize] += (avg - 2. / 3.).powi(2);
                    if level == 4 {
                        last.push(avg);
                    }
                }
            }
        }
        last.check(2. / 3.);
        let errors = rmse.map(|x| (x / 96.).sqrt());
        println!("{seq:?} RMSE {errors:?}");
        assert!(errors[4] < 0.004 && errors[4] < errors[0] / 50.);
    }
}

#[test]
fn shifted_reservoirs_recover_energy_with_visibility_changes() {
    let mut random = Independent(9);
    for strategy in [
        Strategy::Direct,
        Strategy::Indirect,
        Strategy::Path,
        Strategy::Enhanced,
    ] {
        let mut view = Restir::new(Settings {
            duplication: None,
            spatial_passes: 0,
            ..Settings::new(strategy)
        })
        .unwrap();
        let mut f = data::frame(1, 1);
        let n = if strategy == Strategy::Direct { 1 } else { 2 };
        let mut estimate = Moments::default();
        for trial in 0..65536 {
            f.generation = trial;
            for t in 0..2 {
                f.number = trial * 2 + t;
                let p = &mut f.pixels[0];
                let mut x = data::path(n, if t == 0 { 2. } else { 1. });
                let j = if strategy == Strategy::Direct {
                    1.
                } else {
                    0.25
                };
                if t == 1 {
                    x.edges[0].distance_squared = 1. / j;
                }
                let y = data::path(n, if t == 0 { 0. } else { 3. });
                p.paths = vec![Some(x), Some(y)];
                let key = u32::from(random.draw() >= 0.5);
                let pdf = if t == 1 && key == 0 { 0.5 / j } else { 0.5 };
                p.proposals[0] = Proposal::Draw { key, pdf };
                let v = view.run(&f).unwrap()[0];
                if t == 1 {
                    estimate.push(f64::from(v.rgb[0]));
                }
            }
        }
        estimate.check(if strategy == Strategy::Direct {
            4.
        } else {
            3.25
        });
    }
}
