use tileink::scene3d::sampling::{budget::*, reuse::*, *};

#[test]
fn tile_limits_are_exact_for_partial_tiles_and_extremes() {
    let mut b = Adaptive::default();
    for target in [1, 2, 4, 12, 16] {
        b.target = target;
        for n in 0..=64 {
            let w = std::array::from_fn(|i| {
                if i >= n {
                    0.
                } else if i == 0 {
                    1e6
                } else {
                    1e-6
                }
            });
            let counts = allocate_tile(b, &w).unwrap();
            assert_eq!(counts.iter().sum::<u32>(), target * n as u32);
            assert!(counts[..n].iter().all(|&v| (b.min..=b.max).contains(&v)));
            assert!(counts[n..].iter().all(|&v| v == 0));
        }
    }
    assert!(allocate_tile(b, &[f32::NAN; 64]).is_err());
}

#[test]
fn fixed_mode_and_time_control_keep_sampling_addresses_stable() {
    let seq = Sequences::default();
    let mut p = SamplingPlan::new(9, seq, Allocation::Fixed(1)).unwrap();
    assert!(p.set_target(2).is_err());
    let b = Adaptive::default();
    let mut q = SamplingPlan::new(9, seq, Allocation::Adaptive(b)).unwrap();
    let mut timer = TimeController::new(3.25).unwrap();
    let first = q.frame(99).index(0);
    for x in [None, Some(0.), Some(f64::NAN), Some(3.2)] {
        timer.observe(&mut q, x);
    }
    assert_eq!(q.allocation(), Allocation::Adaptive(b));
    for _ in 0..50 {
        timer.observe(&mut q, Some(7.));
    }
    assert_eq!(
        q.allocation(),
        Allocation::Adaptive(Adaptive { target: 1, ..b })
    );
    timer.reset();
    for _ in 0..50 {
        timer.observe(&mut q, Some(0.2));
    }
    assert_eq!(
        q.allocation(),
        Allocation::Adaptive(Adaptive { target: 16, ..b })
    );
    assert_eq!(first, q.frame(99).index(0));
}

#[test]
fn moving_variance_is_reprojected_and_cut_or_disoccluded_history_is_rejected() {
    let mut s = Statistics::default();
    s.add(1.).unwrap();
    let mut noisy = s;
    noisy.add(5.).unwrap();
    assert_eq!(noisy.variance(), 8.);
    let surface = Surface {
        id: 1,
        depth: 3.,
        normal: [0., 1., 0.],
    };
    let base = Observation {
        surface,
        motion: [0.; 2],
        stats: s,
    };
    let mut history = History::default();
    let mut counts = [0; 11];
    let mut input = [base; 11];
    let mut run = |frame, input: &[Observation], reset: bool| {
        if reset {
            history.reset();
        }
        history
            .allocate(
                [11, 1],
                frame,
                input,
                Gate::default(),
                Adaptive::default(),
                &mut counts,
            )
            .unwrap();
        assert_eq!(counts.iter().sum::<u32>(), 44);
        counts
    };
    input[3].stats = noisy;
    assert!(run(0, &input, false)[3] > 4);
    input.fill(Observation {
        motion: [-1., 0.],
        ..base
    });
    assert!(run(1, &input, false)[4] > 4);
    input[5].surface.id = 3;
    assert_eq!(run(2, &input, false), [4; 11]);
    input[2].stats = noisy;
    run(3, &input, false);
    assert_eq!(run(5, &[base; 11], false), [4; 11]);
    run(6, &input, false);
    assert_eq!(run(7, &[base; 11], true), [4; 11]);
}
