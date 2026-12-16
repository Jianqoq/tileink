#[path = "support/resampling.rs"]
mod data;
#[path = "support/graphics.rs"]
mod graphics;
use data::{frame, path};
use tileink::scene3d::sampling::{SamplingDevice, restir::*};

#[test]
fn native_reuse_matches_reference_across_cuts_motion_and_occlusion()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    use Enhancements as E;
    for (strategy, enhancements) in [
        (Strategy::Direct, E::ALL),
        (Strategy::Indirect, E::ALL),
        (Strategy::Path, E::ALL),
        (Strategy::Enhanced, E::ALL),
    ]
    .into_iter()
    .chain(
        [
            E::ALTERNATE,
            E::PAIRS,
            E::FOOTPRINTS,
            E::FORCE_NEE,
            E::MARGINALIZE,
        ]
        .map(|x| (Strategy::Enhanced, E::ALL.without(x))),
    ) {
        let s = Settings {
            radius: 2.,
            enhancements,
            spatial_passes: 3,
            defensive: 0.12,
            ..Settings::new(strategy)
        };
        let mut cpu = Restir::new(s)?;
        let mut gpu = GpuRestir::new(&device, s)?;
        assert!(gpu.texture().is_none());
        for frame_id in 0..7 {
            let mut f = frame(19, 13);
            f.number = frame_id;
            f.generation = u32::from(frame_id >= 5);
            for (i, p) in f.pixels.iter_mut().enumerate() {
                let n = i + frame_id as usize;
                p.primary_footprint = 10.;
                if n.is_multiple_of(17) {
                    p.surface.id ^= 1 << 27;
                }
                p.motion = if i % 7 == 0 {
                    [f32::NAN, 0.]
                } else {
                    [-1., 0.]
                };
                p.alternate = Some([1., 0.]);
                p.paths = (0..3)
                    .map(|k| {
                        let mut x = path(
                            match strategy {
                                Strategy::Direct => 1,
                                Strategy::Indirect => 2,
                                _ => k + 1,
                            },
                            0.,
                        );
                        x.rgb = [0.3 + k as f32, 0.3, 0.1 + (i % 3) as f32];
                        x.edges[0].distance_squared = 1. + (n % 4) as f32;
                        if k == 2 {
                            x.edges[0].pdf[1] = 50000.;
                        }
                        if n.is_multiple_of(11) {
                            x.visibility = 0.;
                        }
                        if n.is_multiple_of(13) {
                            x.edges[0].roughness = [0.; 2];
                        }
                        if k == 0 {
                            x.endpoint = Endpoint::NextEvent;
                        }
                        if k == 1 && n.is_multiple_of(3) {
                            None
                        } else {
                            Some(x)
                        }
                    })
                    .collect();
                p.proposals = vec![
                    Proposal::Draw {
                        key: (n % 3) as u32,
                        pdf: 1. / 3.,
                    },
                    Proposal::Draw {
                        key: ((n + 1) % 3) as u32,
                        pdf: 1. / 3.,
                    },
                    Proposal::Terminated,
                ];
            }
            let reference = cpu.run(&f)?;
            gpu.run(&f)?.wait()?;
            let out = gpu.read()?;
            assert_eq!(out.len(), reference.len());
            for (i, (&a, &b)) in out.iter().zip(reference).enumerate() {
                let near = |x: f32, y: f32| (x - y).abs() < 0.0001 * (1. + y.abs());
                assert!(
                    a.key == b.key
                        && a.age == b.age
                        && a.origin == b.origin
                        && near(a.weight, b.weight)
                        && near(a.confidence, b.confidence)
                        && near(a.duplication, b.duplication)
                        && a.rgb.iter().zip(b.rgb).all(|(&x, y)| near(x, y)),
                    "{strategy:?} frame {frame_id} pixel {i} GPU {a:?} CPU {b:?}"
                );
            }
        }
        gpu.reset();
        assert!(gpu.texture().is_none());
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn invalid_motion_rejects_primary_before_trying_alternate() -> Result<(), Box<dyn std::error::Error>>
{
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    let mut gpu = GpuRestir::new(
        &d,
        Settings {
            spatial_passes: 0,
            ..Settings::new(Strategy::Enhanced)
        },
    )?;
    let mut f = frame(2, 1);
    f.pixels[0].surface.id = 1;
    gpu.run(&f)?.wait()?;
    f.number = 1;
    f.pixels[0].surface = f.pixels[1].surface;
    f.pixels[0].motion = [f32::NAN, 0.];
    f.pixels[0].alternate = Some([1., 0.]);
    f.pixels[0].proposals[0] = Proposal::Terminated;
    f.pixels[1].motion = [0., f32::INFINITY];
    gpu.run(&f)?.wait()?;
    let a = gpu.read()?;
    assert_eq!(
        (a[0].origin, a[0].age, a[1].confidence),
        (1, 1, 1.),
        "{a:?}"
    );
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn resize_and_pass_lifetimes() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    for (limit, rounds) in [(0, 0), (0, 1), (10, 0)] {
        let s = Settings {
            history_limit: limit,
            spatial_passes: rounds,
            ..Settings::new(Strategy::Direct)
        };
        let mut gpu = GpuRestir::new(&device, s)?;
        for (n, w) in [1, 1, 3, 3].into_iter().enumerate() {
            let mut f = frame(w, 1);
            f.number = n as u32;
            gpu.run(&f)?.wait()?;
            let v = gpu.read()?;
            assert_eq!(v.len(), w as usize);
            assert!(v.iter().all(|x| x.rgb == [1.; 3]));
            if limit > 0 {
                assert_eq!(v[0].confidence, 1. + (n % 2) as f32);
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn bright_receivers_keep_finite_mass() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = graphics::context()?;
    let mut view = GpuRestir::new(
        &SamplingDevice::new(&ctx),
        Settings {
            spatial_passes: 0,
            ..Settings::new(Strategy::Direct)
        },
    )?;
    let mut f = frame(1, 1);
    f.pixels[0].paths = vec![Some(path(1, 2.0e37))];
    for n in 0..32 {
        f.number = n;
        view.run(&f)?.wait()?;
    }
    let x = view.read()?[0];
    assert!((x.weight - 1.).abs() < 2e-5 && x.rgb[0].is_finite());
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn reflected_pair_pattern_wraps_across_the_zero_column() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    let settings = Settings {
        history_limit: 0,
        ..Settings::new(Strategy::Enhanced)
    };
    // For seed 31 the second round reflects x about column 6 on a 62-wide
    // tile. Pairs must stay reciprocal when the reflected coordinate is negative.
    let mut f = frame(129, 21);
    f.number = 5763;
    let mut cpu = Restir::new(settings)?;
    let reference = cpu.run(&f)?;
    let mut gpu = GpuRestir::new(&device, settings)?;
    for _ in 0..2 {
        gpu.run(&f)?.wait()?;
        for (i, (a, b)) in gpu.read()?.iter().zip(reference).enumerate() {
            assert_eq!(
                (a.origin, a.confidence),
                (b.origin, b.confidence),
                "pixel {i}"
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}
