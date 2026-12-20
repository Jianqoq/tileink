#[path = "support/sampling64.rs"]
mod oracle;
use oracle::{Independent, Moments};
use tileink::scene3d::sampling::{distribution::*, importance::*, reuse::Reservoir, *};

#[test]
fn mis_agrees_with_fp64() {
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
