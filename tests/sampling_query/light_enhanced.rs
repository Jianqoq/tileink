use super::*;
use tileink::scene3d::sampling::{Sampler, Sequence, Sequences, restir::Enhancements};
const SIZE: [u32; 2] = [51, 33];
const N: usize = 51 * 33;

fn camera(offset: f32) -> PrimaryCamera {
    let mut view_projection = Mat4::from_scale(Vec3::new(1.25, 1.25, 0.75));
    view_projection.w_axis.x = offset;
    PrimaryCamera {
        view_projection,
        ..Default::default()
    }
}
fn fixture(
    test: impl FnOnce(
        &SamplingDevice,
        &QueryView,
        &GpuLights,
        &mut GpuVisibility,
        LightDraw,
    ) -> Result<()>,
) -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut cache = QueryCache::new(&d);
    let scene = enclosure(&ctx, &chain, &tex)?;
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let mut hits = GpuVisibility::new(&d, SIZE)?;
    let lamps = [
        Light::new(
            LightKind::Point {
                position: [-0.65, 0., 0.],
            },
            [2., 0., 0.],
        ),
        Light::new(
            LightKind::Point {
                position: [0.65, 0., 0.],
            },
            [0., 1., 0.],
        ),
    ];
    let lights = GpuLights::new(&d, &lamps)?;
    let draw = LightDraw {
        sampler: Sampler::new(317, Sequences::uniform(Sequence::OwenSobol), 8)?,
        index: 0,
        mask: 255,
    };
    test(&d, view, &lights, &mut hits, draw)
}
const fn mode(enhanced: EnhancedLights, neighbors: u32) -> LightReuse {
    LightReuse::Restir(RestirLights {
        strategy: LightStrategy::Enhanced(EnhancedLights {
            max_bounces: 2,
            ..enhanced
        }),
        budget: CandidateBudget::Fixed(4),
        history_limit: 4,
        neighbors,
    })
}

#[test]
fn light_enhanced_independent_switches_and_rgb_estimate() -> Result<()> {
    fixture(|d, view, lights, hits, draw| {
        hits.run(view, camera(0.))?.wait()?;
        let mut sampler = GpuLightSampler::new(hits)?;
        let mut run = |opts| -> Result<_> {
            sampler.reuse = mode(opts, 3);
            sampler.run(view, hits, lights, draw)?.wait()?;
            let bank = d.read_f32(sampler.reservoirs().unwrap())?;
            let out = d.read_f32(sampler.output().unwrap())?;
            assert!(bank.iter().chain(&out).flatten().all(|x| x.is_finite()));
            assert!(bank[2 * N..3 * N].iter().all(|info| info[2] == 4.));
            Ok((bank, out))
        };
        let all = EnhancedLights::default();
        let without = |flag| EnhancedLights {
            enhancements: Enhancements::ALL.without(flag),
            ..all
        };
        let (rgb, base) = run(all)?;
        let (scalar, plain) = run(without(Enhancements::MARGINALIZE))?;
        assert_eq!(base, plain);
        assert_eq!(&rgb[..3 * N], &scalar[..3 * N]);
        let mixes = rgb[3 * N..]
            .iter()
            .filter(|v| v[0] > 0. && v[1] > 0.)
            .count();
        assert!(mixes > 20, "{mixes} mixed colors");
        for i in 0..N {
            let c = scalar[3 * N + i];
            let s = plain[N + i];
            let factor = plain[2 * N + i][0] * plain[2 * N + i][3];
            assert!((c[0] - s[0] * factor).abs() < 0.0001 && (c[1] - s[1] * factor).abs() < 0.0001);
        }
        assert_ne!(run(without(Enhancements::PAIRS))?.1, base);
        assert_ne!(run(without(Enhancements::FORCE_NEE))?.1, base);
        let strict = EnhancedLights {
            footprint_scale: 1e6,
            ..all
        };
        assert_ne!(run(strict)?.1, base);
        let fallback = EnhancedLights {
            footprint_scale: 1e6,
            ..without(Enhancements::FOOTPRINTS)
        };
        assert_ne!(run(fallback)?.1, run(strict)?.1);
        Ok(())
    })
}

#[test]
fn light_enhanced_reprojects_alternate_motion_only_after_a_primary_miss() -> Result<()> {
    fixture(|d, view, lights, hits, mut draw| {
        let all = EnhancedLights::default();
        let mut paths = Vec::new();
        for flag in [
            Enhancements::ALL,
            Enhancements::ALL.without(Enhancements::ALTERNATE),
        ] {
            let mut sampler = GpuLightSampler::new(hits)?;
            sampler.reuse = mode(
                EnhancedLights {
                    enhancements: flag,
                    ..all
                },
                0,
            );
            sampler.alternate_motion = Some(d.upload(SIZE, &vec![[0.; 4]; N])?);
            paths.push(sampler);
        }
        for frame in 0..3 {
            let mut view_camera = camera(if frame == 0 { 0. } else { 0.12 });
            view_camera.generation = u64::from(frame == 2);
            hits.run(view, view_camera)?.wait()?;
            draw.sampler = draw.sampler.frame(frame);
            for (i, sampler) in paths.iter_mut().enumerate() {
                sampler.run(view, hits, lights, draw)?.wait()?;
                let bank = d.read_f32(sampler.reservoirs().unwrap())?;
                let count = bank[2 * N + 51 * 16][2];
                assert_eq!(
                    count,
                    if frame == 1 && i == 0 { 8. } else { 4. },
                    "frame {frame}, mode {i}"
                );
            }
        }
        paths[0].alternate_motion = Some(d.upload([1, 1], &[[0.; 4]])?);
        assert!(paths[0].run(view, hits, lights, draw).is_err());
        assert!(paths[0].output().is_some());
        Ok(())
    })
}

#[test]
fn light_enhanced_adapts_confidence_to_repeated_seeds_and_checks_parameters() -> Result<()> {
    fixture(|d, view, lights, hits, mut draw| {
        let mut adaptive = GpuLightSampler::new(hits)?;
        let mut fixed = GpuLightSampler::new(hits)?;
        let all = EnhancedLights::default();
        adaptive.reuse = mode(all, 4);
        fixed.reuse = mode(
            EnhancedLights {
                duplication: None,
                ..all
            },
            4,
        );
        for frame in 0..2 {
            hits.run(view, camera(0.))?.wait()?;
            draw.sampler = draw.sampler.frame(frame);
            adaptive.run(view, hits, lights, draw)?.wait()?;
            fixed.run(view, hits, lights, draw)?.wait()?;
            let a = d.read_f32(adaptive.reservoirs().unwrap())?;
            let b = d.read_f32(fixed.reservoirs().unwrap())?;
            if frame == 0 {
                assert_eq!(a, b);
            } else {
                assert!(b[2 * N..3 * N].iter().all(|v| v[2] == 8.));
                let counts = &a[2 * N..3 * N];
                assert!(counts.iter().all(|v| (5.0..=8.0).contains(&v[2])));
                assert!(counts.iter().any(|v| v[2] < 8.));
                assert!(counts.iter().any(|v| v[2] == 8.));
            }
        }
        for invalid in [
            EnhancedLights {
                footprint_scale: f32::NAN,
                ..all
            },
            EnhancedLights { radius: 0., ..all },
            EnhancedLights {
                duplication: Some(0.),
                ..all
            },
            EnhancedLights {
                defensive: 1.1,
                ..all
            },
            EnhancedLights {
                min_distance: -1.,
                ..all
            },
        ] {
            adaptive.reuse = mode(invalid, 2);
            assert!(adaptive.run(view, hits, lights, draw).is_err());
        }
        Ok(())
    })
}

#[test]
fn light_enhanced_matches_the_visible_emission_measure_with_and_without_forced_nee() -> Result<()> {
    fixture(|d, view, lights, hits, draw| {
        // The camera sees a wall from inside a unit cube. A one-segment
        // draw reaches either lamp. A two-segment draw picks one of six
        // equal faces, of which only the coplanar one is a null prefix.
        // Both lengths are equiprobable. There is no material integration.
        let expected = [2. * 11. / 12., 11. / 12.];
        for flags in [
            Enhancements::ALL,
            Enhancements::ALL.without(Enhancements::FORCE_NEE),
        ] {
            let mut sampler = GpuLightSampler::new(hits)?;
            sampler.reuse = LightReuse::Restir(RestirLights {
                budget: CandidateBudget::Fixed(4),
                neighbors: 2,
                history_limit: 8,
                strategy: LightStrategy::Enhanced(EnhancedLights {
                    max_bounces: 1,
                    enhancements: flags,
                    duplication: None,
                    ..Default::default()
                }),
            });
            let mut rgb = [0_f64; 2];
            let mut selected = [0_f64; 2];
            let frames = 12;
            for frame in 0..frames {
                hits.run(view, camera(frame as f32 * 0.005))?.wait()?;
                sampler
                    .run(
                        view,
                        hits,
                        lights,
                        LightDraw {
                            sampler: draw.sampler.frame(frame),
                            ..draw
                        },
                    )?
                    .wait()?;
                let bank = d.read_f32(sampler.reservoirs().unwrap())?;
                let out = d.read_f32(sampler.output().unwrap())?;
                for i in 0..N {
                    let w = out[2 * N + i];
                    for channel in 0..2 {
                        rgb[channel] += f64::from(bank[3 * N + i][channel]);
                        selected[channel] += f64::from(out[N + i][channel] * w[0] * w[3]);
                    }
                }
            }
            let count = f64::from(frames) * N as f64;
            let rgb = rgb.map(|x| x / count);
            let selected = selected.map(|x| x / count);
            println!("enhanced-emission {flags:?} rgb={rgb:?} selected={selected:?}");
            for mean in [rgb, selected] {
                for (estimate, reference) in mean.into_iter().zip(expected) {
                    assert!(
                        (estimate / reference - 1.).abs() < 0.06,
                        "{flags:?} {mean:?}"
                    );
                }
            }
        }
        Ok(())
    })
}

#[test]
fn light_shared_grid_and_single_history_have_matching_visibility() -> Result<()> {
    fixture(|d, view, lights, hits, draw| {
        hits.run(view, camera(0.))?.wait()?;
        let mut a = GpuLightSampler::new(hits)?;
        let mut b = GpuLightSampler::new(hits)?;
        for s in [&mut a, &mut b] {
            s.selection = LightSelection::ReGir(LightGrid {
                dimensions: [4; 3],
                origin: [-2.; 3],
                ..Default::default()
            });
            s.reuse = LightReuse::Restir(RestirLights {
                strategy: LightStrategy::Enhanced(EnhancedLights::default()),
                history_limit: 0,
                neighbors: 0,
                ..Default::default()
            });
            s.run(view, hits, lights, draw)?.wait()?;
            assert_eq!(s.storage_bytes(), 9 * N as u64 * 16);
        }
        assert_eq!(lights.grid_builds(), 1);
        let data = d.read_f32(a.output().unwrap())?;
        assert_eq!(data, d.read_f32(b.output().unwrap())?);
        let bank = d.read_f32(a.reservoirs().unwrap())?;
        assert_eq!(bank.len(), 4 * N);
        for i in 0..N {
            assert_eq!(bank[3 * N + i][3], data[2 * N + i][3]);
        }
        b.run(
            view,
            hits,
            lights,
            LightDraw {
                sampler: draw.sampler.frame(1),
                ..draw
            },
        )?
        .wait()?;
        assert_eq!(lights.grid_builds(), 2);
        Ok(())
    })
}
