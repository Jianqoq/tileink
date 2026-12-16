use tileink::scene3d::sampling::{importance::Pmf, reuse::*};
#[test]
fn ris_replacement_and_weighted_integral() {
    let mut sum = 0.;
    let mut selected = 0;
    for i in 0..1000 {
        let mut r = Reservoir::default();
        let p = Pmf::new(0.5).unwrap();
        r.offer(0, 1., p, 0.9).unwrap();
        r.offer(1, 3., p, (i as f32 + 0.5) / 1000.).unwrap();
        selected += *r.sample().unwrap();
        sum += r.normalization().unwrap() * [2., 1.][*r.sample().unwrap()];
    }
    assert_eq!(selected, 750);
    assert!((sum / 1000. - 3.0_f64).abs() < 1e-9);
}
#[test]
fn zero_mass_is_counted_invalid_input_is_atomic() {
    let mut r = Reservoir::default();
    let p = Pmf::new(0.5).unwrap();
    r.offer(0, 0., p, 0.).unwrap();
    assert_eq!(r.normalization(), None);
    r.offer(2, 1., p, 0.8).unwrap();
    assert!(r.offer(1, f32::NAN, p, 0.).is_err());
    assert!(r.offer(1, 1., Pmf::new(0.).unwrap(), 0.).is_err());
    assert_eq!(r.count(), 2);
    assert_eq!(r.normalization(), Some(1.));
    let mut b = Reservoir::default();
    b.merge(&r, 1, 0.5, |&v| v as f32).unwrap();
    assert_eq!(b.count(), 1);
    assert_eq!(b.weight_sum(), 2.);
    assert_eq!(b.normalization(), Some(1.));
}
#[test]
fn spatial_rejection_and_previous_pixel_are_conservative() {
    let s = Surface {
        id: 1,
        depth: 10.,
        normal: [0., 0., 1.],
    };
    let mut d = Donor {
        surface: s,
        reservoir: Reservoir::default(),
    };
    let mut old = d;
    old.reservoir
        .offer(7, 2., Pmf::new(1.).unwrap(), 0.)
        .unwrap();
    for other in [
        Surface { id: 2, ..s },
        Surface { depth: 11., ..s },
        Surface {
            normal: [1., 0., 0.],
            ..s
        },
        Surface {
            depth: f32::NAN,
            ..s
        },
    ] {
        old.surface = other;
        assert!(
            !d.reuse(&old, Gate::default(), 8, 0., |_| unreachable!())
                .unwrap()
        );
    }
    old.surface = s;
    assert!(d.reuse(&old, Gate::default(), 8, 0., |_| 1.).unwrap());
    assert_eq!(d.reservoir.sample(), Some(&7));
    assert_eq!(reproject([4, 2], [1, 1], [-1.1, 0.]), Some(4));
    assert_eq!(reproject([4, 2], [0, 0], [-0.51, 0.]), None);
    assert_eq!(reproject([4, 2], [1, 1], [f32::NAN, 0.]), None);
}
