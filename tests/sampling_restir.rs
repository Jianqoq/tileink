#[path = "support/resampling.rs"]
mod data;
use data::{frame, path};
use tileink::scene3d::sampling::{
    Sampler, Sequence, Sequences,
    restir::{gris::*, *},
};

fn close(a: f32, b: f32) {
    assert!((a - b).abs() < 2e-5, "{a} != {b}");
}
fn isolated(s: Strategy) -> Settings {
    Settings {
        spatial_passes: 0,
        ..Settings::new(s)
    }
}

#[test]
fn balance_and_defensive_weights_partition_the_destination() {
    let c = Support {
        target: 2.,
        confidence: 1.,
        inverse_jacobian: 1.,
    };
    let donors = [
        Support {
            confidence: 3.,
            inverse_jacobian: 2.,
            ..c
        },
        Support { target: 0., ..c },
    ];
    let all = [c, donors[0], donors[1]];
    close(balance(1, &all).unwrap(), 6. / 7.);
    let mut fractions = [0.; 2];
    let a = pairwise(c, &donors, 0.2, &mut fractions).unwrap();
    close(a + fractions.iter().sum::<f32>(), 1.);
    close(fractions[1], 0.);
    close(fractions[0], 0.8 * 0.75 * 8. / 9.);
    assert!(balance(0, &[]).is_none());
    assert!(pairwise(c, &donors, 0., &mut []).is_err());
    let mut pool = Stream::default();
    let x = Sample {
        value: 0,
        target: 2.,
        ucw: 3.,
    };
    pool.offer(x, 0.5, 1., 0.).unwrap();
    assert!(pool.offer(x, -1., 1., 0.).is_err());
    pool.offer(Sample { value: 1, ..x }, 2., 0.25, 0.).unwrap();
    let selected = pool.finish().unwrap();
    assert_eq!(selected.value, 1);
    close(selected.ucw, 3.);
}

#[test]
fn directional_shift_and_reverse_footprint() {
    let mut x = path(2, 1.);
    let s = isolated(Strategy::Enhanced);
    let a = x.evaluate(s, 1.).unwrap();
    close(a.density, 0.25);
    x.edges[0].distance_squared = 2.;
    x.edges[0].continuation_pdf = 0.25;
    let b = x.evaluate(s, 1.).unwrap();
    close(a.jacobian_to(b).unwrap(), 0.25);
    close(b.jacobian_to(a).unwrap(), 4.);
    x.edges[0].pdf[1] = 1e6;
    let c = x.evaluate(s, 1.).unwrap();
    assert_eq!(c.signature.reconnect, 2);
    assert!(a.jacobian_to(c).is_none());
    x.edges[0].diffuse = true;
    assert_eq!(x.evaluate(s, 1.).unwrap().signature.reconnect, 1);
    let gi = x.evaluate(isolated(Strategy::Indirect), 1.).unwrap();
    close(gi.density, 0.5);
    assert!(x.evaluate(isolated(Strategy::Direct), 1.).is_err());
    assert!(
        path(1, 1.)
            .evaluate(isolated(Strategy::Indirect), 1.)
            .is_err()
    );
    assert!(primary_footprint(1., 0.).is_none());
    close(
        primary_footprint(1., 0.5).unwrap(),
        8. * std::f32::consts::PI,
    );
}

#[test]
fn compacted_replay_skips_connections_and_never_retraces_roulette() {
    let s = isolated(Strategy::Enhanced);
    let stream = Replay {
        sampler: Sampler::new(7, Sequences::uniform(Sequence::ZPlusPlus), 8)
            .unwrap()
            .frame(31),
        sample: 5,
        pixel: [7, 12],
    };
    let mut x = path(3, 1.);
    for e in &mut x.edges {
        e.roughness = [0.; 2];
    }
    let mut nee = x.clone();
    nee.endpoint = Endpoint::NextEvent;
    let paths = [path(1, 1.), nee, x.clone(), x];
    let inputs = paths
        .iter()
        .map(|p| (p.evaluate(s, 1.).unwrap(), stream))
        .collect::<Vec<_>>();
    let mut widths = vec![];
    let result = shift_batch(
        s,
        &inputs,
        |rays, alive| {
            widths.push(rays.len());
            assert_eq!(rays[0].variates, stream.at(rays[0].bounce).unwrap());
            if rays[0].bounce == 0 {
                alive[1] = false;
            }
        },
        |i, _| {
            assert_ne!(i, 2);
            let mut dest = paths[i].clone();
            if i == 3 {
                dest.edges[0].roughness = [1.; 2];
            }
            Some((dest, 1.))
        },
    )
    .unwrap();
    assert_eq!(widths, [3, 2, 1]);
    assert!(
        result[0].is_some() && result[1].is_some() && result[2].is_none() && result[3].is_none()
    );
}

#[test]
fn external_roulette_counts_failures_and_history_is_transactional() {
    let mut f = frame(1, 1);
    f.pixels[0].proposals = vec![
        Proposal::roulette(0, 1., 0.5, 0.).unwrap(),
        Proposal::roulette(0, 1., 0.5, 0.5).unwrap(),
    ];
    let mut view = Restir::new(isolated(Strategy::Direct)).unwrap();
    let x = view.run(&f).unwrap()[0];
    close(x.confidence, 2.);
    close(x.weight, 1.);
    f.number += 1;
    f.pixels[0].proposals.clear();
    assert!(view.run(&f).is_err());
    f.pixels[0].proposals.push(Proposal::Terminated);
    let y = view.run(&f).unwrap()[0];
    close(y.confidence, 3.);
    close(y.rgb[0], 2. / 3.);
    f.number += 1;
    f.generation += 1;
    assert!(view.run(&f).unwrap()[0].key.is_none());
    assert!(Proposal::roulette(0, 1., 1.1, 0.).is_err());
}

#[test]
fn temporal_rechecks_visibility_and_uses_alternate_only_after_a_miss() {
    let mut f = frame(2, 1);
    let mut v = Restir::new(isolated(Strategy::Enhanced)).unwrap();
    f.pixels[0].surface.id = 1;
    v.run(&f).unwrap();
    f.number = 1;
    let p = &mut f.pixels[0];
    p.surface.id = 0xf123_4567;
    p.alternate = Some([1., 0.]);
    p.proposals[0] = Proposal::Terminated;
    let x = v.run(&f).unwrap()[0];
    assert_eq!((x.origin, x.age), (1, 1));
    close(x.weight, 0.5);
    f.number += 1;
    f.pixels[0].paths[0].as_mut().unwrap().visibility = 0.;
    let y = v.run(&f).unwrap()[0];
    assert_eq!(y.key, None);
    close(y.rgb[0], 0.);
    f.number += 1;
    f.pixels[0].paths[0] = Some(path(1, 1.));
    f.pixels[0].proposals[0] = Proposal::Draw { key: 0, pdf: 1. };
    close(v.run(&f).unwrap()[0].rgb[0], 1.);
    f.number += 2;
    close(v.run(&f).unwrap()[0].confidence, 1.);
}

#[test]
fn preselected_endpoints_keep_ris_normalization() {
    let table = tileink::scene3d::sampling::distribution::AliasTable::new(&[0., 1., 3.]).unwrap();
    let rng = Sampler::new(5, Sequences::uniform(Sequence::Pcg), 1)
        .unwrap()
        .frame(12);
    assert!(CandidateTiles::new(&table, rng, 1, 3).is_err());
    let pool = CandidateTiles::new(&table, rng, 4, 64).unwrap();
    for i in 0..32 {
        let target = |k: u32| [0., 1., 3.][k as usize];
        let Proposal::Draw { key, pdf } = pool.select([i, 4], 0, 8, target).unwrap() else {
            panic!("missing proposal")
        };
        close(target(key) / pdf, 4.);
    }
    assert!(matches!(
        pool.select([0, 0], 1, 6, |_| 0.).unwrap(),
        Proposal::Terminated
    ));
    assert!(pool.select([0, 0], 1, 0, |_| 1.).is_err());
}

#[test]
fn lazy_catalog_reuses_queries_and_evaluates_reverse_support() {
    let mut f = frame(1, 1);
    let p = &mut f.pixels[0];
    p.paths.clear();
    let proposal = |key| Proposal::Draw { key, pdf: 0.5 };
    p.proposals = vec![proposal(u32::MAX); 2];
    let mut view = Restir::new(isolated(Strategy::Enhanced)).unwrap();
    let mut seen = std::collections::HashSet::new();
    let mut fetch = |r: Request| {
        assert!(seen.insert(r));
        if r.frame == 0 && r.key == 42 {
            None
        } else {
            Some(path(2, 1.))
        }
    };
    assert!(view.run(&f).is_err());
    view.run_with(&f, &mut fetch).unwrap();
    f.number = 1;
    f.pixels[0].proposals = vec![proposal(42); 2];
    let x = view.run_with(&f, &mut fetch).unwrap()[0];
    close(x.rgb[0], 3.);
    assert_eq!(seen.len(), 4);
}

#[test]
fn nonunit_jacobian_preserves_energy_in_destination_measure() {
    let mut v = Restir::new(isolated(Strategy::Indirect)).unwrap();
    let mut f = frame(1, 1);
    f.pixels[0].paths[0] = Some(path(2, 1.));
    v.run(&f).unwrap();
    f.number += 1;
    let p = &mut f.pixels[0];
    p.paths[0].as_mut().unwrap().edges[0].distance_squared = 4.;
    p.proposals[0] = Proposal::Draw { key: 0, pdf: 4. };
    let x = v.run(&f).unwrap()[0];
    close(x.rgb[0], 0.25);
    close(x.weight, 0.25);
}

#[test]
fn reciprocal_spatial_resampling_conserves_total_color_and_tracks_copies() {
    let s = Settings {
        radius: 1.,
        spatial_passes: 1,
        ..Settings::new(Strategy::Enhanced)
    };
    let mut v = Restir::new(s).unwrap();
    let mut f = frame(32, 32);
    for (i, p) in f.pixels.iter_mut().enumerate() {
        let mut red = path(1, 0.);
        red.rgb = [1., 0., 0.];
        let mut green = path(3, 0.);
        green.rgb = [0., 1., 0.];
        p.paths = vec![Some(red), Some(green)];
        p.proposals = vec![Proposal::Draw {
            key: (i % 2) as u32,
            pdf: 0.5,
        }];
    }
    let result = v.run(&f).unwrap();
    for c in 0..2 {
        close(result.iter().map(|x| x.rgb[c]).sum::<f32>() / 1024., 1.);
    }
    assert!(result.iter().any(|x| x.rgb[0] > 0. && x.rgb[1] > 0.));
    assert!(result.iter().any(|x| x.duplication > 0.));
}

#[test]
fn high_intensity_weights_do_not_overflow_the_partition() {
    let s = isolated(Strategy::Direct);
    let mut f = frame(1, 1);
    f.pixels[0].paths = vec![Some(path(1, 2.0e37))];
    let mut view = Restir::new(s).unwrap();
    for n in 0..32 {
        f.number = n;
        let x = view.run(&f).unwrap()[0];
        close(x.weight, 1.);
    }
}
