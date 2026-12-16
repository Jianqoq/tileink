use tileink::scene3d::sampling::{distribution::*, importance::*, *};

#[test]
fn discrete_tables_skip_zero_mass_and_agree() {
    for bad in [
        &[][..],
        &[0.],
        &[-1., 2.],
        &[f32::NAN],
        &[1., f32::INFINITY],
    ] {
        assert!(AliasTable::new(bad).is_err() && Cdf::new(bad).is_err());
    }
    assert!(Cdf::new(&[1., 1e-10]).is_err());
    let weights = [0., 1., 0., 0., 0., 0., 5., 0., 2.];
    let grid = Grid::new([3, 3], &weights).unwrap();
    let cdf = Cdf::new(&weights).unwrap();
    let alias = AliasTable::new(&weights).unwrap();
    for (i, w) in weights.into_iter().enumerate() {
        let p = alias.pmf(i).unwrap();
        assert_eq!(p.value(), w / 8.);
        assert_eq!(cdf.pmf(i), Some(p));
        assert!((grid.pmf([i % 3, i / 3]).unwrap().value() - p.value()).abs() < 1e-7);
    }
    assert!(grid.sample([1., 0.]).is_none());
    assert!(cdf.sample(f32::NAN).is_none());
    assert!(alias.sample([-0.01, 0.]).is_none());
    assert_eq!(cdf.sample(0.125).unwrap().value, 6);
    let mut hist = [[0; 9]; 3];
    // The last row has conditional probabilities 5/7 and 2/7.
    const N: i32 = 8 * 9 * 7;
    for i in 0..N {
        for j in 0..N {
            let uv = [(i as f32 + 0.5) / N as f32, (j as f32 + 0.5) / N as f32];
            hist[0][cdf.sample(uv[0]).unwrap().value] += 1;
            hist[1][alias.sample(uv).unwrap().value] += 1;
            let [x, y] = grid.sample(uv).unwrap().value;
            hist[2][x + y * 3] += 1;
        }
    }
    assert_eq!(hist, [weights.map(|w| (w * (N * N / 8) as f32) as i32); 3]);
}

#[test]
fn slicing_roundtrips_and_conserves_area() {
    assert!(Slices::new([1, 1], &[1.], 17).is_err());
    assert!(Slices::new([usize::MAX, 3], &[], 1).is_err());
    let s = Sampler::new(42, Sequences::uniform(Sequence::ZPlusPlus), 4096).unwrap();
    let a = Address::new([2, 7], Domain::User);
    for depth in [0, 1, 4, 8] {
        let cuts = Slices::new([3, 2], &[0., 1., 10., 8., 0., 40.], depth).unwrap();
        let mut integral = 0.;
        for bits in (0..4096)
            .map(|i| s.sample_bits(a, i).unwrap())
            .chain([0, u32::MAX])
        {
            let d = cuts.sample(bits);
            assert_eq!(Some(d.probability), cuts.pdf(d.value));
            integral += 1. / f64::from(d.probability.value());
        }
        assert!((integral / 4098. - 1.).abs() < 0.01);
        assert!(cuts.pdf([1., 0.]).is_none());
    }
    let two = Slices::new([2, 1], &[1., 3.], 1).unwrap();
    assert!((two.data()[0][2] - 2. / 3.).abs() < 1e-6);
}

#[test]
fn warps_are_normalized_and_have_correct_first_moments() {
    for (dist, expected) in [
        (Direction::Sphere, 0.),
        (Direction::Hemisphere, 0.5),
        (Direction::Cosine, 2. / 3.),
    ] {
        let mut sum = 0.;
        for i in 0..4096 {
            let u = (i as f32 + 0.5) / 4096.;
            let d = dist.sample([u, 1. - u]).unwrap();
            let [x, y, z] = d.value;
            assert!((x * x + y * y + z * z - 1.).abs() < 1e-5);
            assert_eq!(dist.pdf(z), Some(d.probability));
            sum += f64::from(z);
            let [a, b] = disk([u, 1. - u]).unwrap().value;
            assert!((a * a + b * b - u).abs() < 1e-5);
        }
        assert!((sum / 4096. - expected).abs() < 1e-5);
        assert!(dist.sample([0., 1.]).is_none());
    }
}

#[test]
fn mis_and_roulette_guard_support() {
    let p = AreaPdf::new(0.5).unwrap().solid_angle(2., 0.5).unwrap();
    assert_eq!(p.value(), 2.);
    let q = p.weighted(Pmf::new(0.5).unwrap());
    assert!(Pmf::new(1.01).is_none());
    assert!(Pdf::new(-1.).is_none());
    for m in [Mis::Balance, Mis::Power] {
        assert_eq!(m.weight(0, &[(1, p), (2, q)]), Some(0.5));
        assert!(m.weight(0, &[(0, p)]).is_none());
        assert_eq!(
            m.weight(0, &[(u32::MAX, Pdf::new(f32::MAX).unwrap()), (0, q)]),
            Some(1.)
        );
    }
    let avg = (0..32)
        .map(|i| roulette(Pmf::new(0.25).unwrap(), i as f32 / 32.).unwrap())
        .sum::<f32>()
        / 32.;
    assert_eq!(avg, 1.);
    assert_eq!(roulette(Pmf::new(0.).unwrap(), 0.), Some(0.));
}

#[test]
fn reject_joint_mass_underflow() {
    use tileink::scene3d::sampling::distribution::Grid;
    // Both conditional and marginal intervals exist, but their product is zero in f32.
    assert!(Grid::new([2, 2], &[1e-30, 1., 1e30, 0.]).is_err());
}
