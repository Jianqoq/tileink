//! Scalar references exercise the actual GPU candidate and replay passes.
//! CPU reductions below are tests only. Count null proposals in every mean.
use super::*;
use tileink::scene3d::sampling::{Sampler, Sequence, Sequences};
const SIZE: [u32; 2] = [129, 97];
const N: usize = 129 * 97;
fn fixture(
    f: impl FnOnce(
        &NativeContext,
        &SamplingDevice,
        &QueryView,
        &GpuLights,
        &mut GpuVisibility,
        LightDraw,
    ) -> Result<()>,
    closed: bool,
) -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = if closed {
        enclosure(&ctx, &chain, &tex)?
    } else {
        layers(&ctx, &chain, &tex, &[0.125, -0.125, 0.375])?
    };
    let mut cache = QueryCache::new(&d);
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let mut hits = GpuVisibility::new(&d, SIZE)?;
    let lights = GpuLights::new(
        &d,
        &[Light::new(
            LightKind::Directional {
                direction: [1., 0., 0.],
            },
            [1.; 3],
        )],
    )?;
    let draw = LightDraw {
        sampler: Sampler::new(609, Sequences::uniform(Sequence::Pcg), 16)?,
        index: 0,
        mask: 0,
    };
    f(&ctx, &d, view, &lights, &mut hits, draw)
}
fn camera() -> PrimaryCamera {
    PrimaryCamera {
        view_projection: Mat4::from_scale(Vec3::new(1.25, 1.25, 0.75)),
        ..Default::default()
    }
}
fn plan(prefix: PrefixProposal, budget: CandidateBudget) -> RestirLights {
    RestirLights {
        strategy: LightStrategy::Enhanced(EnhancedLights {
            prefix,
            min_bounces: 1,
            max_bounces: 1,
            duplication: None,
            ..Default::default()
        }),
        budget,
        neighbors: 0,
        history_limit: 0,
    }
}

#[test]
fn light_sampling_length_mis_has_unit_mass_per_stratum() -> Result<()> {
    fixture(
        |_, d, view, lights, hits, draw| {
            let mut sampler = GpuLightSampler::new(hits)?;
            for budget in [
                CandidateBudget::Fixed(4),
                CandidateBudget::Split {
                    direct: 1,
                    indirect: 3,
                },
                CandidateBudget::Combined {
                    direct: 2,
                    enhanced: 2,
                },
                CandidateBudget::Adaptive { min: 2, max: 6 },
            ] {
                sampler.reuse = LightReuse::Restir(RestirLights {
                    strategy: LightStrategy::Enhanced(EnhancedLights {
                        prefix: PrefixProposal::Material(Scatter::Mirror),
                        min_bounces: 0,
                        max_bounces: 2,
                        duplication: None,
                        ..Default::default()
                    }),
                    budget,
                    neighbors: 1,
                    history_limit: 6,
                });
                let mut sums = [0_f64; 3];
                for frame in 0..8 {
                    hits.run(view, camera())?.wait()?;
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
                    let out = d.read_f32(sampler.output().unwrap())?;
                    for i in 0..N {
                        let length = out[3 * N + i][3] as usize;
                        assert!((1..=3).contains(&length));
                        let p = out[4 * N + i];
                        assert_eq!(p[2], 1.);
                        assert_eq!(p[1] as u32 >> 16, (1 << (length - 1)) - 1);
                        sums[length - 1] += f64::from(out[2 * N + i][0]) / f64::from(p[3]);
                    }
                }
                let means = sums.map(|s| s / (8 * N) as f64);
                println!("length {budget:?} means {means:?}");
                for m in means {
                    assert!((m - 1.).abs() < 0.045, "{means:?}");
                }
            }
            for budget in [
                CandidateBudget::Fixed(0),
                CandidateBudget::Split {
                    direct: 1,
                    indirect: 2,
                },
                CandidateBudget::Combined {
                    direct: 2,
                    enhanced: 1,
                },
                CandidateBudget::Adaptive { min: 3, max: 2 },
                CandidateBudget::Fixed(17),
            ] {
                sampler.reuse = LightReuse::Restir(plan(PrefixProposal::Hemisphere, budget));
                assert!(sampler.run(view, hits, lights, draw).is_err());
            }
            Ok(())
        },
        true,
    )
}
fn direction(hits: &[[f32; 4]], out: &[[f32; 4]], i: usize) -> Vec3 {
    let pos = |p: [f32; 4]| Vec3::new(p[0], p[1], p[2]);
    (pos(out[3 * N + i]) - pos(hits[3 * N + i])).normalize()
}
fn ggx(cos: f64, roughness: f64) -> f64 {
    let a2 = roughness.powi(4);
    a2 / (4. * std::f64::consts::PI * (1. + (a2 - 1.) * (1. + cos) * 0.5).powi(2))
}
#[test]
fn light_sampling_visible_normals_layer_balance_and_null_mass() -> Result<()> {
    fixture(
        |_, d, view, lights, hits, draw| {
            hits.run(view, camera())?.wait()?;
            let primary = d.read_f32(hits.hits())?;
            let mut sampler = GpuLightSampler::new(hits)?;
            for proposal in [
                Scatter::Lambert,
                Scatter::Ggx { roughness: 0.5 },
                Scatter::Layered {
                    metallic: 0.5,
                    roughness: 0.5,
                    coat: 1.,
                    coat_roughness: 1.,
                    transmission: 0.,
                    eta: 0.7,
                },
            ] {
                sampler.reuse = LightReuse::Restir(plan(
                    PrefixProposal::Material(proposal),
                    CandidateBudget::Fixed(1),
                ));
                let weights = match proposal {
                    Scatter::Lambert => [1., 0., 0.],
                    Scatter::Ggx { .. } => [0., 1., 0.],
                    _ => [0.3, 0.45, 0.25],
                };
                let reference = weights[0] + weights[1] * 16. / 17. + weights[2] * 0.5;
                let mut blocks = Vec::new();
                let mut z = 0.;
                let mut moments = vec![0_f64; N];
                let mut first = 0.;
                for frame in 0..8 {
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
                    let out = d.read_f32(sampler.output().unwrap())?;
                    let mut mass = 0.;
                    for i in 0..N {
                        if out[N + i][3] == 0. {
                            continue;
                        }
                        mass += 1.;
                        let cos = f64::from(-direction(&primary, &out, i).z);
                        let pdf = weights[0] * cos / std::f64::consts::PI
                            + weights[1] * ggx(cos, 0.5)
                            + weights[2] * ggx(cos, 1.);
                        let p = out[4 * N + i];
                        assert_eq!(p[1] as u32 >> 16, 0);
                        assert!(
                            (pdf - f64::from(p[2])).abs() < 0.00005,
                            "{proposal:?} {cos} {pdf} {p:?}"
                        );
                        z += cos;
                        if proposal == Scatter::Lambert {
                            moments[i] += cos;
                            if frame == 0 {
                                first += (cos - 2. / 3.).powi(2);
                            }
                        }
                    }
                    blocks.push(mass / N as f64);
                }
                let actual = blocks.iter().sum::<f64>() / 8.;
                println!("scatter {proposal:?} valid={actual} reference={reference}");
                assert!((actual - reference).abs() < 0.008);
                if proposal == Scatter::Lambert {
                    assert!((z / (8 * N) as f64 - 2. / 3.).abs() < 0.005);
                    let mse = moments
                        .iter()
                        .map(|v| (v / 8. - 2. / 3.).powi(2))
                        .sum::<f64>();
                    println!("Lambert MSE ratio {}", mse / first);
                    assert!((0.10..0.15).contains(&(mse / first)));
                }
            }
            Ok(())
        },
        true,
    )
}

#[test]
fn light_sampling_fresnel_and_total_internal_reflection() -> Result<()> {
    fixture(
        |_, d, view, lights, hits, draw| {
            let mut sampler = GpuLightSampler::new(hits)?;
            for (slope, eta, expected) in [(0., 1.5, 0.04), (1.5, 1.5, 1.), (0., 1., 0.)] {
                let mut inv = Mat4::IDENTITY;
                inv.z_axis.x = slope;
                hits.run(
                    view,
                    PrimaryCamera {
                        view_projection: inv.inverse(),
                        ..Default::default()
                    },
                )?
                .wait()?;
                let primary = d.read_f32(hits.hits())?;
                sampler.reuse = LightReuse::Restir(plan(
                    PrefixProposal::Material(Scatter::Dielectric { eta }),
                    CandidateBudget::Fixed(1),
                ));
                sampler.run(view, hits, lights, draw)?.wait()?;
                let out = d.read_f32(sampler.output().unwrap())?;
                let mut reflected = 0;
                for i in 0..N {
                    let dir = direction(&primary, &out, i);
                    let p = out[4 * N + i];
                    assert_eq!(p[1] as u32 >> 16, 1);
                    let mass = if dir.z < 0. {
                        reflected += 1;
                        expected
                    } else {
                        1. - expected
                    };
                    assert!((p[2] - mass).abs() < 0.00001, "{p:?} dir {dir}");
                }
                assert!((reflected as f32 / N as f32 - expected).abs() < 0.01);
            }
            Ok(())
        },
        false,
    )
}

#[test]
fn light_sampling_adaptive_budget_handles_cuts_material_motion_and_stale_data() -> Result<()> {
    use tileink::scene3d::pbr;
    fixture(
        |ctx, d, view, lights, hits, draw| {
            let (atlas, up) = pbr::Atlas::upload(ctx, [])?;
            up.wait()?;
            let mut s = GpuLightSampler::new(hits)?;
            let mut cfg = plan(
                PrefixProposal::Surface {
                    fallback: Scatter::Lambert,
                },
                CandidateBudget::Adaptive { min: 2, max: 10 },
            );
            cfg.history_limit = 4;
            s.reuse = LightReuse::Restir(cfg);
            let base = camera();
            hits.run(view, base)?.wait()?;
            assert!(s.run(view, hits, lights, draw).is_err());
            for (output, r) in [(MaterialOutput::Core, 1.), (MaterialOutput::Full, 0.)] {
                hits.request_materials(
                    &atlas,
                    &[pbr::Material {
                        roughness: r,
                        metallic: 1.,
                        ..Default::default()
                    }],
                    output,
                    None,
                )?;
                assert!(s.run(view, hits, lights, draw).is_err());
                let mut camera = base;
                let mut budgets = Vec::new();
                for frame in 0..4 {
                    if frame == 2 {
                        camera.view_projection.w_axis.x = 0.2;
                    }
                    if frame == 3 {
                        camera.generation = 1;
                    }
                    hits.run(view, camera)?.wait()?;
                    s.run(
                        view,
                        hits,
                        lights,
                        LightDraw {
                            sampler: draw.sampler.frame(frame),
                            ..draw
                        },
                    )?
                    .wait()?;
                    let bank = d.read_f32(s.reservoirs().unwrap())?;
                    let i = N / 2;
                    budgets.push(bank[N + i][3] as u32 >> 16);
                    assert!(bank[2 * N + i][3].is_finite());
                    if r == 0. {
                        let o = d.read_f32(s.output().unwrap())?;
                        assert_eq!(o[4 * N + i][1] as u32 >> 16, 1);
                    }
                }
                println!("adaptive {output:?} {budgets:?}");
                assert_eq!(budgets[0], 10);
                assert_eq!(budgets[3], 10);
                if r == 1. {
                    assert_eq!(budgets[1], 10);
                } else {
                    assert_eq!(budgets[1], 4);
                    assert!(budgets[2] > budgets[1]);
                }
            }
            Ok(())
        },
        true,
    )
}
#[test]
fn light_sampling_shared_requests_avoid_duplicate_histories() -> Result<()> {
    fixture(
        |_, d, view, lights, hits, draw| {
            let a = LightRequest {
                selection: LightSelection::LightBvh,
                reuse: LightReuse::Restir(RestirLights::default()),
                index: 0,
                mask: 0,
            };
            let mut plan = GpuLightBatch::new(hits, &[a, a, LightRequest { mask: 255, ..a }])?;
            assert_eq!(plan.unique(), 2);
            assert!(plan.output(0).is_none());
            for frame in 0..2 {
                hits.run(view, camera())?.wait()?;
                for job in plan.run(view, hits, lights, draw.sampler.frame(frame))? {
                    job.wait()?;
                }
                assert!(std::ptr::eq(
                    plan.output(0).unwrap(),
                    plan.output(1).unwrap()
                ));
                assert!(!std::ptr::eq(
                    plan.output(0).unwrap(),
                    plan.output(2).unwrap()
                ));
                let bank = d.read_f32(plan.reservoirs(1).unwrap())?;
                assert_eq!(bank[2 * N][2], 4. * (frame + 1) as f32);
            }
            Ok(())
        },
        true,
    )
}

#[test]
fn light_sampling_direct_allocates_before_reuse_and_invalidates_history() -> Result<()> {
    fixture(
        |_, d, view, lights, hits, draw| {
            let mut s = GpuLightSampler::new(hits)?;
            s.reuse = LightReuse::Restir(RestirLights {
                budget: CandidateBudget::Adaptive { min: 2, max: 8 },
                ..Default::default()
            });
            for (frame, m) in [8., 10., 12., 8.].into_iter().enumerate() {
                let mut c = camera();
                if frame == 3 {
                    c.generation = 1;
                }
                hits.run(view, c)?.wait()?;
                s.run(
                    view,
                    hits,
                    lights,
                    LightDraw {
                        sampler: draw.sampler.frame(frame as u32),
                        ..draw
                    },
                )?
                .wait()?;
                let bank = d.read_f32(s.reservoirs().unwrap())?;
                assert_eq!(bank[2 * N + N / 2][2], m);
                let out = d.read_f32(s.output().unwrap())?;
                assert!((out[2 * N + N / 2][0] - 1.).abs() < 0.00001);
            }
            Ok(())
        },
        true,
    )
}
