use super::*;
use tileink::scene3d::sampling::{Address, Domain, Sampler, Sequence, Sequences};

fn draw() -> Result<LightDraw> {
    Ok(LightDraw {
        sampler: Sampler::new(42, Sequences::default(), 4)?.frame(31),
        index: 1,
        mask: 255,
    })
}

const fn point(z: f32) -> Light {
    Light::new(
        LightKind::Point {
            position: [0., 0., z],
        },
        [2., 1., 0.],
    )
}

#[test]
fn light_segments_use_existing_hits_masks_and_finite_endpoints() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let source = layers(&ctx, &chain, &tex, &[0.75, 0.25])?;
    let mut hits = GpuVisibility::new(&d, [1, 1])?;
    let mut samples = GpuLightSampler::new(&hits)?;
    let mut lights = GpuLights::new(&d, &[point(0.5)])?;
    assert!(samples.output().is_none());
    for mode in [TlasMode::Standard, TlasMode::Partitioned] {
        if mode == TlasMode::Partitioned && !d.supports_partitioned_queries() {
            continue;
        }
        let mut cache = QueryCache::new(&d);
        cache.policy.tlas.mode = mode;
        let scene = source.queries(&mut cache, |id| QueryFlags {
            mask: 1 << id,
            endpoints: false,
        })?;
        assert!(samples.run(scene, &hits, &lights, draw()?).is_err());
        hits.run(
            scene,
            PrimaryCamera {
                mask: 1,
                ..Default::default()
            },
        )?
        .wait()?;
        let mut run = |list: &[Light], mask| -> Result<_> {
            lights.update(list)?;
            samples
                .run(scene, &hits, &lights, LightDraw { mask, ..draw()? })?
                .wait()?;
            Ok(d.read_f32(samples.output().unwrap())?)
        };
        let visible = run(&[point(0.5)], 255)?;
        assert_eq!(visible[0], [0., 0., -1., 0.25]);
        assert_eq!(visible[1], [2., 1., 0., 1.]);
        assert_eq!(visible[2], [1., 0., 1., 1.]);
        // The plane at z=.25 lies inside a lamp centered at .24 with
        // radius .10. Its near surface is visible, its center is not.
        let globe = Light {
            radius: 0.1,
            ..point(0.24)
        };
        let finite = run(&[globe], 255)?;
        assert!(finite[2][1] > 0. && finite[2][3] == 1.);
        let [x, y, z, distance] = finite[0];
        let end = glam::Vec3::new(x, y, z) * distance + glam::Vec3::Z * (0.75 - 0.24);
        assert!((end.length() - globe.radius).abs() < 1e-5);
        assert_eq!(run(&[point(0.24)], 255)?[2][3], 0.);
        assert_eq!(
            run(
                &[Light {
                    radius: 0.1,
                    ..point(0.)
                }],
                255
            )?[2][3],
            0.
        );
        let blocked = run(&[point(0.)], 255)?;
        assert_eq!(blocked[2], [1., 0., 1., 0.]);
        assert_eq!(run(&[point(0.)], 1)?[2], visible[2]);
        let sun = Light::new(
            LightKind::Directional {
                direction: [0., 0., 3.],
            },
            [1.; 3],
        );
        let v = run(&[sun], 2)?;
        assert!(v[0][3] > 1e30 && v[0][3].is_finite());
        assert_eq!(v[0][2], -1.);
        assert_eq!(v[2][3], 0.);
        assert_eq!(run(&[sun], 0)?[2][3], 1.);
        for list in [
            vec![],
            vec![Light {
                emission: [0.; 3],
                ..sun
            }],
            vec![point(0.75)],
        ] {
            assert_eq!(run(&list, 255)?, [[0.; 4]; 3]);
        }
        let beam = |angle: f32| {
            Light::new(
                LightKind::Spot {
                    position: [0.; 3],
                    direction: [angle.sin(), 0., angle.cos()],
                    inner_angle: 0.2,
                    outer_angle: 0.8,
                },
                [1.; 3],
            )
        };
        assert_eq!(run(&[beam(0.)], 1)?[2][2], 1.);
        assert_eq!(run(&[beam(1.)], 1)?[2][2], 0.);
        assert_eq!(run(&[beam(1.)], 2)?[2], [1., 0., 0., 0.]);
        let middle = 0.2_f32.cos().midpoint(0.8_f32.cos()).acos();
        assert!((run(&[beam(middle)], 1)?[2][2] - 0.25).abs() < 1e-5);
        let smooth = Light {
            smooth_spot: Some([1., 0.001]),
            ..beam(0.)
        };
        let t = 1. - 0.8_f32.cos();
        assert!((run(&[smooth], 1)?[2][2] - t * t * (3. - 2. * t)).abs() < 1e-5);
        assert!(lights.update(&[beam(middle)])?);
        assert!(!lights.update(&[beam(middle)])?);
        assert!(lights.update(&[point(f32::NAN)]).is_err());
        assert!(!lights.update(&[beam(middle)])?);
        assert!(
            samples
                .run(
                    scene,
                    &hits,
                    &lights,
                    LightDraw {
                        index: 4,
                        ..draw()?
                    }
                )
                .is_err()
        );
        hits.run(
            scene,
            PrimaryCamera {
                mask: 0,
                ..Default::default()
            },
        )?
        .wait()?;
        samples.run(scene, &hits, &lights, draw()?)?.wait()?;
        assert_eq!(d.read_f32(samples.output().unwrap())?, [[0.; 4]; 3]);
    }
    Ok(())
}

#[test]
fn nee_at_draws_keep_original_indices_and_selection_mass() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let source = layers(&ctx, &chain, &tex, &[0.75])?;
    let mut cache = QueryCache::new(&d);
    let scene = source.queries(&mut cache, |_| QueryFlags::default())?;
    let mut hits = GpuVisibility::new(&d, [129, 117])?;
    let mut samples = GpuLightSampler::new(&hits)?;
    let mut first = point(0.);
    first.emission = [1.; 3];
    let dark = Light {
        emission: [0.; 3],
        ..first
    };
    let last = Light {
        emission: [1.5; 3],
        importance: 2.,
        ..first
    };
    let lights = GpuLights::new(&d, &[dark, first, last, dark])?;
    hits.run(scene, PrimaryCamera::default())?.wait()?;
    let mut run = |f| -> Result<_> {
        samples.run(scene, &hits, &lights, f)?.wait()?;
        Ok(d.read_f32(samples.output().unwrap())?)
    };
    let params = draw()?;
    let result = run(params)?;
    assert_eq!(result, run(params)?);
    assert_ne!(result, run(LightDraw { index: 2, ..params })?);
    let count = 129 * 117;
    let mut low = 0;
    for i in 0..count {
        let id = result[count + i][3];
        let pixel = [(i % 129) as u32, (i / 129) as u32];
        let u = params
            .sampler
            .sample_2d(Address::new(pixel, Domain::LightChoice), params.index)
            .unwrap();
        let expected = if u[1] < if u[0] < 0.05 { 0.5 } else { 0.25 } {
            2.
        } else {
            3.
        };
        assert_eq!(id, expected);
        assert!(id == 2. || id == 3.);
        let pmf = if id == 2. {
            low += 1;
            0.2625
        } else {
            0.7375
        };
        assert!((result[2 * count + i][0].recip() - pmf).abs() < 1e-6);
    }
    assert!((low as f32 / count as f32 - 0.2625).abs() < 0.02);
    Ok(())
}

#[test]
fn rectangle_uses_independent_surface_sequence_and_solid_angle_density() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let source = layers(&ctx, &chain, &tex, &[0.5])?;
    let mut cache = QueryCache::new(&d);
    let scene = source.queries(&mut cache, |_| QueryFlags::default())?;
    let mut hits = GpuVisibility::new(&d, [1, 1])?;
    hits.run(scene, PrimaryCamera::default())?.wait()?;
    let mut samples = GpuLightSampler::new(&hits)?;
    let area = |sign| {
        Light::new(
            LightKind::Rectangle {
                center: [0.; 3],
                edge_u: [2., 0., 0.],
                edge_v: [1., sign, 0.],
            },
            [3.; 3],
        )
    };
    let mut lights = GpuLights::new(&d, &[area(1.)])?;
    for sequence in Sequence::ALL {
        let routes = Sequences::uniform(Sequence::Pcg).with(Domain::LightSurface, sequence);
        let sampler = Sampler::new(37, routes, 4)?.frame(13);
        let [u, v] = sampler
            .sample_2d(Address::new([0, 0], Domain::LightSurface), 1)
            .unwrap();
        let delta = Vec3::new(2. * (u - 0.5) + v - 0.5, v - 0.5, -0.5);
        samples
            .run(scene, &hits, &lights, LightDraw { sampler, ..draw()? })?
            .wait()?;
        let result = d.read_f32(samples.output().unwrap())?;
        let dir = Vec3::from_slice(&result[0]);
        assert!((dir * result[0][3] - delta).length() < 1e-5);
        assert!((result[2][1] - delta.length_squared() / (2. * -dir.z)).abs() < 1e-5);
        assert_eq!(result[2][2..], [1., 1.]);
    }
    lights.update(&[area(-1.)])?;
    samples.run(scene, &hits, &lights, draw()?)?.wait()?;
    assert_eq!(d.read_f32(samples.output().unwrap())?, [[0.; 4]; 3]);
    Ok(())
}

#[test]
fn light_visibility_multiplies_transparent_blockers_and_rejects_stale_hits() -> Result<()> {
    use tileink::scene3d::{Msaa, pbr};
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let (atlas, up) = pbr::Atlas::upload(&ctx, [])?;
    up.wait()?;
    let instances = [0, 1, 2].map(|i| pbr::Instance {
        geometry: &chain,
        motion_id: i as u64,
        material: i,
        model: Mat4::from_translation(Vec3::new(0.125, 0., (i + 1) as f32 * 0.25)),
    });
    let materials = [0.25, 0.5, 1.].map(|alpha| pbr::Material {
        blend: alpha < 1.,
        color: [1., 1., 1., alpha],
        ..Default::default()
    });
    let scene = pbr::Scene {
        instances: &instances,
        materials: &materials,
        atlas: &atlas,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut cache = QueryCache::new(&d);
    let view = scene.queries(&mut cache, |id| QueryFlags {
        mask: 1 << id,
        endpoints: false,
    })?;
    let mut hits = GpuVisibility::new(&d, [1, 1])?;
    let mut sampler = GpuLightSampler::new(&hits)?;
    let lights = GpuLights::new(&d, &[point(0.)])?;
    let _primary = hits.run(
        view,
        PrimaryCamera {
            mask: 4,
            ..Default::default()
        },
    )?;
    sampler.run(view, &hits, &lights, draw()?)?.wait()?;
    let output = d.read_f32(sampler.output().unwrap())?;
    assert_eq!(output[2], [1., 0., 1., 0.375]);
    // The cover stays visible to camera rays. The other blocker still
    // attenuates direct illumination, and toggling the flag invalidates hits.
    let mut changed = materials.clone();
    changed[1].exclude_from_nee = true;
    let edited = pbr::Scene {
        materials: &changed,
        ..scene
    };
    let view = edited.queries(&mut cache, |id| QueryFlags {
        mask: 1 << id,
        endpoints: false,
    })?;
    assert!(sampler.run(view, &hits, &lights, draw()?).is_err());
    hits.run(
        view,
        PrimaryCamera {
            mask: 4,
            ..Default::default()
        },
    )?
    .wait()?;
    sampler.run(view, &hits, &lights, draw()?)?.wait()?;
    assert_eq!(
        d.read_f32(sampler.output().unwrap())?[2],
        [1., 0., 1., 0.75]
    );
    hits.run(
        view,
        PrimaryCamera {
            mask: 2,
            ..Default::default()
        },
    )?
    .wait()?;
    sampler.run(view, &hits, &lights, draw()?)?.wait()?;
    assert_eq!(d.read_f32(sampler.output().unwrap())?[2][3], 0.75);
    let restored = scene.queries(&mut cache, |_| QueryFlags::default())?;
    assert!(sampler.run(restored, &hits, &lights, draw()?).is_err());
    Ok(())
}

#[test]
fn light_mesh_area_pdf_and_connectivity_follow_the_live_blas() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut source = layers(&ctx, &chain, &tex, &[0.75, 0.25])?;
    let mut cache = QueryCache::new(&d);
    let mut hits = GpuVisibility::new(&d, [31, 17])?;
    let mut sampler = GpuLightSampler::new(&hits)?;
    let mut lights = GpuLights::new(&d, &[])?;
    let lamp = MeshLight {
        instance: 1,
        emission: [4., 1., 1.],
        two_sided: false,
    };
    assert!(lights.set_mesh_lights(&[lamp, lamp]).is_err());
    lights.set_mesh_lights(&[lamp])?;
    let n = 31 * 17;
    for z in [0.25, 0.5] {
        source.set(1, layer(&chain, &tex, z))?;
        let scene = source.queries(&mut cache, |id| QueryFlags {
            mask: 1 << id,
            endpoints: false,
        })?;
        hits.run(
            scene,
            PrimaryCamera {
                mask: 1,
                ..Default::default()
            },
        )?
        .wait()?;
        sampler.run(scene, &hits, &lights, draw()?)?.wait()?;
        let out = d.read_f32(sampler.output().unwrap())?;
        let mut area = 0.;
        for i in 0..n {
            let [_, _, dz, len] = out[i];
            assert!((dz * len - (z - 0.75)).abs() < 2e-5);
            assert_eq!(out[n + i], [4., 1., 1., 1.]);
            let [weight, pdf, _, tr] = out[2 * n + i];
            assert!((pdf - len * len / (-dz * 32.)).abs() < 1e-4);
            assert_eq!(tr, 1.);
            area += weight * 32.;
        }
        assert!((area / n as f32 - 64.).abs() < 0.5);
    }
    let scene = source.queries(&mut cache, |id| QueryFlags {
        mask: 1 << id,
        endpoints: false,
    })?;
    lights.set_mesh_lights(&[MeshLight {
        instance: 42,
        ..lamp
    }])?;
    assert!(sampler.run(scene, &hits, &lights, draw()?).is_err());
    Ok(())
}
