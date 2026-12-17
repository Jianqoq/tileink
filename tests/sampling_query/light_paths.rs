use super::*;
use tileink::scene3d::sampling::{Sampler, Sequence, Sequences};

fn path(min_bounces: u32, max_bounces: u32, prefix: PrefixProposal) -> LightStrategy {
    LightStrategy::Enhanced(EnhancedLights {
        min_bounces,
        max_bounces,
        prefix,
        duplication: None,
        ..Default::default()
    })
}
const fn xyz(row: [f32; 4]) -> Vec3 {
    Vec3::new(row[0], row[1], row[2])
}

#[test]
fn light_paths_replay_real_emitters_in_fixed_and_mixed_domains() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut cache = QueryCache::new(&d);
    let source = enclosure(&ctx, &chain, &tex)?;
    let scene = source.queries(&mut cache, |_| QueryFlags::default())?;
    let mut hits = GpuVisibility::new(&d, [57, 39])?;
    let camera = PrimaryCamera {
        view_projection: Mat4::from_scale(Vec3::new(1., 1., 0.75)),
        ..Default::default()
    };
    let n = 57 * 39;
    let mut samples = GpuLightSampler::new(&hits)?;
    let light = Light::new(LightKind::Point { position: [0.; 3] }, [1., 2., 3.]);
    let lights = GpuLights::new(&d, &[light])?;
    let mut draw = LightDraw {
        sampler: Sampler::new(29, Sequences::uniform(Sequence::OwenSobol), 4)?,
        index: 0,
        mask: 255,
    };
    let mut frame = 0;
    for (strategy, first, segments) in [
        (LightStrategy::Direct, 1, 1),
        (path(1, 1, PrefixProposal::Reconnect), 2, 2),
        (path(2, 2, PrefixProposal::Hemisphere), 3, 3),
        (path(0, 3, PrefixProposal::Reconnect), 1, 4),
        (path(0, 1, PrefixProposal::Reconnect), 1, 2),
        (LightStrategy::Direct, 1, 1),
    ] {
        samples.reuse = LightReuse::Restir(RestirLights {
            strategy,
            ..Default::default()
        });
        for count in [4., 8.] {
            hits.run(scene, camera)?.wait()?;
            draw.sampler = draw.sampler.frame(frame);
            frame += 1;
            samples.run(scene, &hits, &lights, draw)?.wait()?;
            let bank = d.read_f32(samples.reservoirs().unwrap())?;
            let out = d.read_f32(samples.output().unwrap())?;
            let positions = d.read_f32(hits.hits())?;
            assert_eq!(bank.len(), if segments == 1 { 3 * n } else { 4 * n });
            assert_eq!(out.len(), if segments == 1 { 3 * n } else { 5 * n });
            let mut seen = [0; 9];
            for i in 0..n {
                if segments > 1 && count > 4. {
                    assert!((5.0..=count).contains(&bank[2 * n + i][2]));
                } else {
                    assert_eq!(bank[2 * n + i][2], count, "{strategy:?}, {i}");
                }
                if out[2 * n + i][3] == 0. {
                    continue;
                }
                assert_eq!(out[n + i], [1., 2., 3., 1.]);
                assert_eq!(out[2 * n + i][3], 1.);
                assert!(out[2 * n + i][0] > 0. && out[2 * n + i][0].is_finite());
                let point = -xyz(out[i]) * out[i][3];
                assert!(
                    (point.abs().max_element() - 1.).abs() < 0.0001,
                    "{strategy:?} {point:?}"
                );
                if segments == 1 {
                    seen[1] += 1;
                    continue;
                }
                let tip = out[3 * n + i];
                let data = out[4 * n + i];
                assert!((point - xyz(tip)).length() < 0.0001);
                assert!(data[2] > 0. && data[2].is_finite());
                let length = tip[3] as u32;
                assert!((first..=segments).contains(&length));
                assert_eq!(data[3], 1. / (segments - first + 1) as f32);
                if length == 2 {
                    // Six square faces of area four, projected to the current
                    // receiver. This must also hold for neighboring donors.
                    let dir = point - xyz(positions[3 * n + i]);
                    let cosine = dir.normalize()[point.abs().max_position()].abs();
                    let expected = dir.length_squared() / (24. * cosine);
                    assert!(
                        (data[2] / expected - 1.).abs() < 0.001,
                        "{data:?}, {expected}"
                    );
                }
                if first == 3 {
                    let expected = std::f32::consts::TAU.recip().powi(length as i32 - 1);
                    assert!((data[2] - expected).abs() < 0.00001);
                }
                seen[length as usize] += 1;
            }
            assert!(seen.iter().sum::<usize>() > n / 2, "{strategy:?} {seen:?}");
            if segments > 1 {
                assert!(
                    seen[first as usize..=segments as usize]
                        .iter()
                        .all(|k| *k > 0),
                    "{seen:?}"
                );
            }
        }
    }
    for strategy in [
        path(3, 1, PrefixProposal::Reconnect),
        path(0, 8, PrefixProposal::Hemisphere),
        path(1, u32::MAX, PrefixProposal::Reconnect),
    ] {
        samples.reuse = LightReuse::Restir(RestirLights {
            strategy,
            ..Default::default()
        });
        assert!(samples.run(scene, &hits, &lights, draw).is_err());
        assert_eq!(samples.output().unwrap().size(), (57, 117));
    }
    Ok(())
}

#[test]
fn light_paths_cannot_report_the_primary_light_after_a_miss() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[0.75])?;
    let mut cache = QueryCache::new(&d);
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let mut hits = GpuVisibility::new(&d, [11, 7])?;
    hits.run(view, PrimaryCamera::default())?.wait()?;
    let lights = GpuLights::new(
        &d,
        &[Light::new(LightKind::Point { position: [0.; 3] }, [1.; 3])],
    )?;
    let mut sampler = GpuLightSampler::new(&hits)?;
    sampler.selection = LightSelection::ReGir(LightGrid {
        dimensions: [1; 3],
        cell_size: 4.,
        origin: [-2.; 3],
        slots: 4,
        candidates: 8,
    });
    for strategy in [
        path(1, 1, PrefixProposal::Reconnect),
        path(1, 1, PrefixProposal::Hemisphere),
    ] {
        sampler.reuse = LightReuse::Restir(RestirLights {
            strategy,
            ..Default::default()
        });
        let draw = LightDraw {
            sampler: Sampler::new(73, Sequences::uniform(Sequence::Pcg), 4)?,
            index: 0,
            mask: 0,
        };
        sampler.run(view, &hits, &lights, draw)?.wait()?;
        let records = d.read_f32(sampler.output().unwrap())?;
        assert!(
            records.iter().flatten().all(|v| *v == 0.),
            "{strategy:?} returned a light after a null prefix"
        );
        let bank = d.read_f32(sampler.reservoirs().unwrap())?;
        assert_eq!(bank[2 * 11 * 7][2], 4.);
    }
    Ok(())
}

// Exercise the actual Cartesian product on one primary image. The point,
// luminaire and constant sky have disjoint channels for exact ID checks.
#[test]
fn light_paths_share_primary_visibility_across_selectors_and_emitters() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = enclosure(&ctx, &chain, &tex)?;
    let mut cache = QueryCache::new(&d);
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let mut hits = GpuVisibility::new(&d, [51, 33])?;
    let n = 51 * 33;
    let mut lights = GpuLights::new(
        &d,
        &[Light::new(
            LightKind::Point { position: [0.; 3] },
            [1., 0., 0.],
        )],
    )?;
    lights.set_mesh_lights(&[MeshLight {
        instance: 0,
        emission: [0., 1., 0.],
        two_sided: true,
    }])?;
    lights.set_environment(Some(GpuEnvironment::from_latlong(
        &d,
        [2, 1],
        &[[0., 0., 1.]; 2],
    )?))?;
    let mut samplers = Vec::new();
    for strategy in [
        LightStrategy::Direct,
        path(1, 1, PrefixProposal::Reconnect),
        path(2, 2, PrefixProposal::Hemisphere),
        path(0, 2, PrefixProposal::Reconnect),
    ] {
        let mut sampler = GpuLightSampler::new(&hits)?;
        sampler.reuse = LightReuse::Restir(RestirLights {
            strategy,
            budget: CandidateBudget::Fixed(2),
            ..Default::default()
        });
        samplers.push(sampler);
    }
    let base = Sampler::new(185, Sequences::uniform(Sequence::OwenSobol), 8)?;
    for (frame, selection) in [
        LightSelection::LightBvh,
        LightSelection::ReGir(LightGrid {
            slots: 64,
            dimensions: [4; 3],
            origin: [-2.; 3],
            ..Default::default()
        }),
        LightSelection::ReGirClipmap(LightClipmap {
            slots: 64,
            dimensions: [4; 3],
            ..Default::default()
        }),
    ]
    .into_iter()
    .enumerate()
    {
        hits.run(
            view,
            PrimaryCamera {
                view_projection: Mat4::from_scale(Vec3::new(1.1, 1.1, 0.75)),
                ..Default::default()
            },
        )?
        .wait()?;
        for (i, sampler) in samplers.iter_mut().enumerate() {
            sampler.selection = selection;
            let draw = LightDraw {
                sampler: base.frame(frame as u32),
                index: 2 * i as u32,
                mask: 0,
            };
            sampler.run(view, &hits, &lights, draw)?.wait()?;
            let bank = d.read_f32(sampler.reservoirs().unwrap())?;
            assert_eq!(bank[2 * n + 17][2], 2. * (frame + 1) as f32);
            let out = d.read_f32(sampler.output().unwrap())?;
            let mut seen = [false; 3];
            for j in 0..n {
                let source = out[n + j];
                if source[3] == 0. {
                    continue;
                }
                let id = source[3] as usize - 1;
                seen[id] = true;
                assert_eq!(xyz(source), [Vec3::X, Vec3::Y, Vec3::Z][id]);
                let pdf = out[2 * n + j][1];
                assert_eq!(pdf > 0., id != 0);
                if id == 2 {
                    assert!((pdf * std::f32::consts::TAU * 2. - 1.).abs() < 0.0001);
                }
            }
            assert_eq!(
                seen, [true; 3],
                "{selection:?} {:?} missing emitter",
                sampler.reuse
            );
        }
    }
    Ok(())
}
