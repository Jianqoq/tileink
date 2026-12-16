use tileink::scene3d::sampling::*;

#[test]
fn partial_adaptive_blocks_do_not_freeze_the_leading_strata() -> Result<(), SamplingError> {
    let a = Address::new([7, 10], Domain::User);
    for seq in [Sequence::OwenSobol, Sequence::ZPlusPlus] {
        let s = Sampler::new(13, Sequences::uniform(seq), 256)?;
        let mut bins = [[0; 8]; 2];
        for frame in 0..2048 {
            let uv = s.frame(frame).sample_2d(a, 0).unwrap();
            for k in 0..2 {
                bins[k][(uv[k] * 8.) as usize] += 1;
            }
        }
        for axis in bins {
            assert!(
                axis.iter().all(|n| (180..330).contains(n)),
                "{seq:?} {axis:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn routes_do_not_alias_or_advance_each_other() -> Result<(), SamplingError> {
    let routes = Sequences::default().with(Domain::Reservoir, Sequence::Pcg);
    let s = Sampler::new(42, routes, 3)?;
    assert_eq!(s.sequence(Domain::Reservoir), Sequence::Pcg);
    assert_eq!(s.sequence(Domain::Camera), Sequence::OwenSobol);
    assert_eq!(s.index(3), None);
    assert_eq!(s.frame(1).index(2), Some(6));
    assert_eq!(s.index(2), Some(2));
    assert!(Sampler::new(0, routes, 0).is_err());
    assert!(Sampler::new(0, routes, MAX_SPP + 1).is_err());
    let end = Sampler::new(0, routes, MAX_SPP)?.frame(u32::MAX);
    assert_eq!(end.index(MAX_SPP - 1), Some((1u64 << 48) - 1));
    Ok(())
}

#[test]
fn full_blocks_are_stratified_in_all_axis_projections() -> Result<(), SamplingError> {
    let p = Address::new([125, 99], Domain::LightSurface);
    for seq in [Sequence::OwenSobol, Sequence::ZPlusPlus] {
        let s = Sampler::new(19, Sequences::uniform(seq), 256)?.frame(7);
        // Three-dimensional Sobol has t=1. O2m3 is a (0,2m,3) net.
        let t = u32::from(seq == Sequence::OwenSobol);
        for count_bits in [2, 4, 6, 8] {
            let m = count_bits - t;
            for i in 0..=m {
                for j in 0..=(m - i) {
                    let mut hits = vec![0; 1 << m];
                    let k = m - i - j;
                    for n in 0..1 << count_bits {
                        let [x, y, z] = s.sample_3d(p, n).unwrap_or([f32::NAN; 3]);
                        let bin = |v: f32, b: u32| (v * ((1u32 << b) as f32)) as usize;
                        let q = (bin(x, i) << (j + k)) | (bin(y, j) << k) | bin(z, k);
                        hits[q] += 1;
                    }
                    assert!(
                        hits.iter().all(|&v| v == 1 << t),
                        "{seq:?} m={m} i={i} j={j}"
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn deterministic_domain_and_epoch_separation() -> Result<(), SamplingError> {
    let a = Address::new([u32::MAX, 23], Domain::Camera);
    for seq in Sequence::ALL {
        let s = Sampler::new(0, Sequences::uniform(seq), 64)?;
        let first = s.sample_2d(a, 0);
        assert_ne!(first, s.frame(1 << 26).sample_2d(a, 0));
        for i in 0..64 {
            let x = s.sample_2d(a, i).unwrap_or([f32::NAN; 2]);
            assert_eq!(Some(x[0]), s.sample_1d(a, i));
            assert!(x.into_iter().all(|v| (0.0..1.0).contains(&v)));
            assert_ne!(Some(x), s.sample_2d(a.at(1, 0), i));
            assert_ne!(Some(x), s.sample_2d(a.at(0, 1), i));
        }
        assert_eq!(first, s.sample_2d(a, 0));
        assert_eq!(None, s.sample_2d(a, 64));
    }
    Ok(())
}

#[test]
fn stbn_suppresses_low_frequencies_in_space_and_time() -> Result<(), SamplingError> {
    let s = Sampler::new(12, Sequences::uniform(Sequence::Stbn), 1)?;
    let image: Vec<_> = (0..1024)
        .map(|i| {
            s.sample_1d(Address::new([i % 32, i / 32], Domain::Camera), 0)
                .unwrap_or_default()
        })
        .collect();
    let spectrum = diagnostics::spectrum(&image)?;
    assert!(spectrum.low_fraction < 0.025, "{spectrum:?}");
    let mut power = 0.;
    for i in 0..1024 {
        let mut z = glam::Vec2::ZERO;
        for t in 0..32 {
            let phase = t as f32 * std::f32::consts::TAU / 32.;
            let v = s
                .frame(t)
                .sample_1d(Address::new([i % 32, i / 32], Domain::Camera), 0)
                .unwrap_or_default();
            z += glam::Vec2::from_angle(phase) * v;
        }
        power += z.length_squared();
    }
    assert!(power / 1024. < 1.4, "{}", power / 1024.);
    Ok(())
}
