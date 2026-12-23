//! Validate the public raster / deferred / ray composition with real GPU draws.
use super::*;
use std::f32::consts::{PI, SQRT_2};
use tileink::scene3d::{Msaa, Renderer3D, View, pbr};

#[test]
fn primary_lamps_are_exact_shadowed_and_not_counted_twice() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let mut renderer = Renderer3D::new(&ctx);
    let target = ctx.create_texture(17, 13)?;
    let materials = [pbr::Material {
        color: [0.25, 0.5, 0.75, 1.],
        metallic: 0.,
        specular: 0.,
        ..Default::default()
    }];
    let lamps = [
        Light::lux([0., 0., -1.], [PI, 0., 0.]),
        Light::new(
            LightKind::Point {
                position: [2., 0., 2.],
            },
            [0., 8. * SQRT_2 * PI, 0.],
        ),
        Light::new(
            LightKind::Spot {
                position: [0., 0., 2.],
                direction: [0., 0., -1.],
                inner_angle: 0.1,
                outer_angle: 0.5,
            },
            [0., 0., 4. * PI],
        ),
    ];
    let settings = pbr::RaySettings {
        mode: TransportMode::Hybrid,
        direct_lighting: pbr::DirectLighting::Deferred,
        bounces: 0,
        environment: [0.; 3],
        ..Default::default()
    };
    let mut draw = |config: pbr::RaySettings,
                    lights: &[Light],
                    block: bool,
                    cutout: bool|
     -> Result<([f32; 4], bool, bool)> {
        let instances = [
            pbr::Instance {
                geometry: &chain,
                model: Mat4::IDENTITY,
                motion_id: 1,
                material: 0,
            },
            pbr::Instance {
                geometry: &chain,
                model: Mat4::from_translation(Vec3::new(1., 0., 1.))
                    * Mat4::from_scale(Vec3::splat(0.04)),
                motion_id: 2,
                material: 0,
            },
        ];
        let mut palette = materials.clone();
        if cutout {
            palette[0].cutoff = Some(0.5);
        }
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &palette,
            instances: &instances[..if block { 2 } else { 1 }],
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let frame = scene.render_rays(
            &mut renderer,
            &target,
            [17, 13],
            View::default(),
            config,
            lights,
        )?;
        let names = frame
            .submissions
            .iter()
            .map(|job| job.pass_info().unwrap().0)
            .collect::<Vec<_>>();
        let deferred = names.contains(&"Hybrid lighting");
        let raster = names.contains(&"Raster visibility");
        if deferred {
            assert_eq!(
                &names[names.len() - 2..],
                ["Hybrid lighting", "Ray display"]
            );
        }
        frame.wait()?;
        Ok((
            d.read_f32(renderer.ray_output().unwrap())?[110],
            deferred,
            raster,
        ))
    };
    let (color, enabled, raster) = draw(settings, &lamps, false, false)?;
    assert_eq!(enabled, raster);
    if cfg!(feature = "dx12") {
        assert!(enabled);
    }
    if !enabled {
        return Ok(());
    }
    let check = |color: [f32; 4], expected: [f32; 3]| {
        assert_eq!(color[3], 1.);
        for i in 0..3 {
            assert!(
                (color[i] - expected[i]).abs() < 0.001,
                "{color:?} vs {expected:?}"
            );
        }
    };
    check(color, [0.25, 0.5, 0.75]);
    let (next, enabled, _) = draw(settings, &lamps, true, false)?;
    assert!(enabled);
    check(next, [0.25, 0., 0.75]);
    check(draw(settings, &lamps[..1], false, false)?.0, [0.25, 0., 0.]);
    check(draw(settings, &[], false, false)?.0, [0.; 3]);
    let four = pbr::RaySettings {
        samples: 4,
        ..settings
    };
    // At 4 SPP each sample has its own incidence angle and distance.
    // Integrate cos(theta) / r^2 at the four rotated-grid locations.
    let pixel = 6. * (View::default().vertical_fov * 0.5).tan() / 13.;
    let mut expected_four = [0.25, 0., 0.];
    for (x, y) in [(-1., -3.), (3., -1.), (-3., 1.), (1., 3.)] {
        let point = Vec3::new(x, y, 0.) * (pixel / 8.);
        let distance = (Vec3::new(2., 0., 2.) - point).length();
        let spot = (2. * Vec3::Z - point).length();
        expected_four[1] += 0.5 * 8. * SQRT_2 * 2. / distance.powi(3) / 4.;
        expected_four[2] += 0.75 * 4. * 2. / spot.powi(3) / 4.;
    }
    check(draw(four, &lamps, false, false)?.0, expected_four);
    let (masked, enabled, _) = draw(four, &lamps[..1], false, true)?;
    assert!(enabled);
    check(masked, [0.25, 0., 0.]);
    let temporal = pbr::RaySettings {
        sampling: PathSampling::Adaptive,
        ..four
    };
    assert!(!draw(temporal, &lamps, false, false)?.1);
    let path = pbr::RaySettings {
        mode: TransportMode::Path,
        ..settings
    };
    assert!(!draw(path, &lamps, false, false)?.1);
    // A mixed set with a black receiver-side panel must not dilute the
    // punctual sum, even if the original BVH chooses that panel.
    let mut mixed = lamps.to_vec();
    mixed.push(Light::new(
        LightKind::Rectangle {
            center: [0., 0., -1.],
            edge_u: [1., 0., 0.],
            edge_v: [0., 1., 0.],
        },
        [1.; 3],
    ));
    check(draw(four, &mixed, false, false)?.0, expected_four);
    // A non-delta source retains the exact same stochastic MIS pairing.
    let panel = [Light::new(
        LightKind::Rectangle {
            center: [0., 0., 2.],
            edge_u: [1., 0., 0.],
            edge_v: [0., -1., 0.],
        },
        [3.; 3],
    )];
    let raw = pbr::RaySettings {
        direct_lighting: pbr::DirectLighting::Integrated,
        ..four
    };
    let expected = draw(raw, &panel, false, false)?.0;
    assert!(expected[0] > 0.);
    check(
        draw(four, &panel, false, false)?.0,
        [expected[0], expected[1], expected[2]],
    );
    // Same lamp type, no punctual mask change. The compiled selection
    // and complementary hit PDF must both follow the live emitter count.
    let mut pair = [panel[0], panel[0]];
    pair[1].emission = [0., 7., 0.];
    let both = draw(raw, &pair, false, false)?.0;
    for (lights, color) in [
        (panel.as_slice(), expected),
        (pair.as_slice(), both),
        (panel.as_slice(), expected),
    ] {
        let (actual, active, _) = draw(four, lights, false, false)?;
        assert!(active);
        check(actual, [color[0], color[1], color[2]]);
    }
    // Disabled emitters must not use up the eight analytic slots. The
    // ninth active emitter switches the entire set back to BVH sampling.
    let mut many = vec![Light::lux([0., 0., -1.], [0.; 3])];
    many.extend(lamps.into_iter().cycle().take(8));
    check(draw(settings, &many, false, false)?.0, [0.75, 1.5, 1.5]);
    many.push(lamps[2]);
    let integrated = pbr::RaySettings {
        direct_lighting: pbr::DirectLighting::Integrated,
        ..settings
    };
    let expected = draw(integrated, &many, false, false)?.0;
    let (sampled, enabled, _) = draw(settings, &many, false, false)?;
    assert!(enabled);
    check(sampled, [expected[0], expected[1], expected[2]]);
    // Spotlights facing away leave just three local emitters. Exercise
    // word 1, a partial 8x8 tile and the upper bound of the cluster list.
    let away = Light::new(
        LightKind::Spot {
            position: [0., 0., 2.],
            direction: [0., 0., 1.],
            inner_angle: 0.1,
            outer_angle: 0.4,
        },
        [100.; 3],
    );
    let mut sparse = vec![away; 61];
    sparse.extend(lamps);
    check(draw(settings, &sparse, false, false)?.0, [0.25, 0.5, 0.75]);
    check(draw(settings, &sparse, true, false)?.0, [0.25, 0., 0.75]);
    let filtered = pbr::RaySettings {
        indirect_denoise: [1., 0.25, 0.5],
        ..four
    };
    check(draw(filtered, &sparse, false, false)?.0, expected_four);
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn deferred_distinguishes_sky_from_a_single_offscreen_triangle() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let quad = Mesh::new(&ctx, &vertices(), QUAD)?;
    let triangle = Mesh::new(&ctx, &vertices(), &[0, 2, 1])?;
    let receiver = LodChain::new(&quad);
    let emitter = LodChain::new(&triangle);
    let instances = [
        pbr::Instance {
            geometry: &receiver,
            model: Mat4::IDENTITY,
            motion_id: 1,
            material: 0,
        },
        pbr::Instance {
            // Behind the camera, but visible to both NEE and BSDF rays.
            geometry: &emitter,
            model: Mat4::from_translation(Vec3::Z * 4.),
            motion_id: 2,
            material: 1,
        },
    ];
    let sky = GpuEnvironment::from_latlong(&d, [1, 1], &[[1., 0., 0.]])?;
    let mut renderer = Renderer3D::new(&ctx);
    let target = ctx.create_texture(9, 9)?;
    let settings = pbr::RaySettings {
        mode: TransportMode::Hybrid,
        direct_lighting: pbr::DirectLighting::Deferred,
        samples: 4,
        bounces: 1,
        environment: [0.; 3],
        ..Default::default()
    };
    // Keep the topology, descriptor count and analytic lamp mask constant.
    // A count-only shader key would misinterpret the triangle as the sky.
    for (environment, lit) in [
        (true, false),
        (false, true),
        (true, false),
        (true, true),
        (false, false),
    ] {
        renderer.set_ray_environment(environment.then(|| sky.clone()))?;
        let surface = pbr::Material {
            metallic: 0.,
            specular: 0.,
            color: [0.5, 0.5, 0.5, 1.],
            ..Default::default()
        };
        let lamp = pbr::Material {
            double_sided: true,
            color: [0., 0., 0., 1.],
            emissive: if lit { [0., 1., 0.] } else { [0.; 3] },
            emissive_strength: 2.,
            metallic: 0.,
            specular: 0.,
            ..Default::default()
        };
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &[surface, lamp],
            instances: &instances,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let frame = scene.render_rays(
            &mut renderer,
            &target,
            [9, 9],
            View::default(),
            settings,
            &[],
        )?;
        let fused = frame
            .submissions
            .iter()
            .any(|job| job.pass_info().unwrap().0 == "Hybrid lighting");
        frame.wait()?;
        if cfg!(feature = "dx12") {
            assert!(fused);
        }
        let pixels = d.read_f32(renderer.ray_output().unwrap())?;
        for channel in 0..3 {
            let sum: f32 = pixels.iter().map(|p| p[channel]).sum();
            assert!(sum.is_finite());
            assert_eq!(
                sum > 0.,
                [environment, lit, false][channel],
                "sky={environment}, mesh={lit}, channel={channel}, sum={sum}"
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn deferred_keeps_normal_maps_and_coat_when_switching_materials() -> Result<()> {
    use tileink::scene3d::AddressMode;
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (empty, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [([1, 1], &[255, 128, 255, 255][..])])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let instances = [pbr::Instance {
        geometry: &chain,
        model: Mat4::IDENTITY,
        motion_id: 1,
        material: 0,
    }];
    let mut renderer = Renderer3D::new(&ctx);
    let target = ctx.create_texture(9, 9)?;
    let mut material = pbr::Material {
        metallic: 0.,
        specular: 0.,
        coat_roughness: 0.4,
        ..Default::default()
    };
    let map = pbr::Map {
        image: 0,
        uv: 0,
        address: [AddressMode::Repeat; 2],
        nearest: false,
        minification: pbr::Minification::default(),
        offset: [0.; 2],
        scale: [1.; 2],
        rotation: 0.,
    };
    let light = [Light::lux([0., 0., -1.], [PI; 3])];
    for (mapped, coated) in [(false, false), (true, false), (true, true), (false, false)] {
        material.maps[pbr::Slot::Normal as usize] = mapped.then_some(map);
        material.clearcoat = if coated { 1. } else { 0. };
        let scene = pbr::Scene {
            atlas: if mapped { &atlas } else { &empty },
            materials: std::slice::from_ref(&material),
            instances: &instances,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let mut draw = |direct_lighting| -> Result<f32> {
            let frame = scene.render_rays(
                &mut renderer,
                &target,
                [9, 9],
                View::default(),
                pbr::RaySettings {
                    mode: TransportMode::Hybrid,
                    direct_lighting,
                    bounces: 0,
                    environment: [0.; 3],
                    ..Default::default()
                },
                &light,
            )?;
            if direct_lighting == pbr::DirectLighting::Deferred {
                let contains = |name| {
                    frame
                        .submissions
                        .iter()
                        .any(|j| j.pass_info().unwrap().0 == name)
                };
                assert_eq!(contains("Hybrid lighting"), contains("Raster visibility"));
                if cfg!(feature = "dx12") {
                    assert!(contains("Hybrid lighting"));
                }
            }
            frame.wait()?;
            Ok(d.read_f32(renderer.ray_output().unwrap())?[40][0])
        };
        let fused = draw(pbr::DirectLighting::Deferred)?;
        if coated {
            let reference = draw(pbr::DirectLighting::Integrated)?;
            assert!((fused - reference).abs() < 0.001, "{fused} vs {reference}");
            assert!(fused > 0.75, "missing clearcoat contribution {fused}");
        } else {
            let expected = if mapped { 1. / SQRT_2 } else { 1. };
            assert!((fused - expected).abs() < 0.001, "{fused} vs {expected}");
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn hybrid_spatial_filters_keep_full_sample_contributions() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let mut renderer = Renderer3D::new(&ctx);
    let target = ctx.create_texture(19, 11)?;
    let mut draw = |material: pbr::Material, indirect_denoise| -> Result<Option<Vec<[f32; 4]>>> {
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &[material],
            instances: &[pbr::Instance {
                motion_id: 1,
                model: Mat4::IDENTITY,
                material: 0,
                geometry: &chain,
            }],
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let settings = pbr::RaySettings {
            mode: TransportMode::Hybrid,
            direct_lighting: pbr::DirectLighting::Deferred,
            environment: [1.; 3],
            samples: 4,
            bounces: 1,
            indirect_denoise,
            ..Default::default()
        };
        let frame = scene.render_rays(
            &mut renderer,
            &target,
            [19, 11],
            View::default(),
            settings,
            &[],
        )?;
        let fused = frame
            .submissions
            .iter()
            .any(|j| j.pass_info().unwrap().0 == "Hybrid lighting");
        frame.wait()?;
        if cfg!(feature = "dx12") {
            assert!(fused);
        }
        if !fused {
            return Ok(None);
        }
        let pixels = d.read_f32(renderer.ray_output().unwrap())?;
        assert!(
            pixels
                .iter()
                .all(|p| p[3] == 1. && p.iter().all(|v| v.is_finite()))
        );
        Ok(Some(pixels))
    };
    let mirror = pbr::Material {
        roughness: 0.,
        ..Default::default()
    };
    let glass = pbr::Material {
        roughness: 0.,
        metallic: 0.,
        transmission: 1.,
        ior: 1.,
        ..Default::default()
    };
    for (material, channel) in [(mirror, 1), (glass, 2)] {
        let Some(full) = draw(material.clone(), [0.; 3])? else {
            return Ok(());
        };
        let mut strengths = [0.; 3];
        strengths[channel] = 1.;
        let filtered = draw(material, strengths)?.unwrap();
        let center = full.len() / 2;
        assert!(full[center][0] > 0.9, "{channel}: {:?}", full[center]);
        assert!(
            (filtered[center][0] - full[center][0]).abs() < 0.001,
            "{channel}: {:?}",
            filtered[center]
        );
    }
    let matte = pbr::Material {
        metallic: 0.,
        specular: 0.,
        ..Default::default()
    };
    let full = draw(matte.clone(), [0.; 3])?.unwrap();
    let other = draw(matte.clone(), [0., 1., 1.])?.unwrap();
    let filtered = draw(matte, [1., 0., 0.])?.unwrap();
    let mut changed = 0;
    for i in 0..full.len() {
        assert!((other[i][0] - full[i][0]).abs() < 0.001);
        changed += usize::from((filtered[i][0] - full[i][0]).abs() > 0.0001);
    }
    assert!(changed > 0);
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn roulette_compensates_only_the_indirect_suffix_and_tracks_palette_changes() -> Result<()> {
    check_suffix(TransportMode::Hybrid, PathSchedule::Megakernel)
}

#[test]
fn path_roulette_compensates_survivors_and_preserves_glass_across_dispatches() -> Result<()> {
    for schedule in [
        PathSchedule::Megakernel,
        PathSchedule::Local,
        PathSchedule::Wavefront,
        PathSchedule::Sorted,
    ] {
        check_suffix(TransportMode::Path, schedule)?;
    }
    Ok(())
}

fn check_suffix(mode: TransportMode, schedule: PathSchedule) -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let mut renderer = Renderer3D::new(&ctx);
    let size = [129, 97];
    let target = ctx.create_texture(size[0], size[1])?;
    let pair = |second| {
        [0, 1].map(|i| pbr::Instance {
            motion_id: i as u64 + 1,
            model: if i == 0 { Mat4::IDENTITY } else { second },
            material: i,
            geometry: &chain,
        })
    };
    // Two index-matched panes must retain their full transmitted tint.
    // For a non-transmissive control, fold the same white sky path with
    // two smooth mirrors. Near-normal incidence keeps the first tint exact.
    let instances = pair(Mat4::from_translation(-0.25 * Vec3::Z));
    let [first, second] = pair(Mat4::from_translation(-0.25 * Vec3::Z));
    let stack = [
        first,
        second,
        pbr::Instance {
            motion_id: 3,
            model: Mat4::from_translation(-0.5 * Vec3::Z) * Mat4::from_rotation_y(PI / 3.),
            material: 2,
            geometry: &chain,
        },
    ];
    let mirrors = pair(Mat4::from_translation(4. * Vec3::Z) * Mat4::from_rotation_y(PI / 3.));
    let pane = pbr::Material {
        metallic: 0.,
        roughness: 0.,
        transmission: 1.,
        ior: 1.,
        ..Default::default()
    };
    let cutoff = std::cell::Cell::new(pbr::RaySettings::DEFAULT_ROULETTE_THRESHOLD);
    let mut last_layout = None;
    let mut draw =
        |materials: &[pbr::Material], roulette, bounces| -> Result<Option<Vec<[f32; 4]>>> {
            let scene = pbr::Scene {
                atlas: &atlas,
                materials,
                instances: if materials.len() == 3 {
                    &stack
                } else if materials[0].transmission > 0. {
                    &instances
                } else {
                    &mirrors
                },
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 1,
            };
            let settings = pbr::RaySettings {
                mode,
                schedule,
                direct_lighting: pbr::DirectLighting::Deferred,
                environment: [1.; 3],
                path_roulette: roulette,
                roulette_threshold: cutoff.get(),
                bounces,
                ..Default::default()
            };
            let frame = scene.render_rays(
                &mut renderer,
                &target,
                size,
                View {
                    vertical_fov: 0.02,
                    ..View::default()
                },
                settings,
                &[],
            )?;
            let fused = frame
                .submissions
                .iter()
                .any(|j| matches!(j.pass_info(), Some(("Hybrid lighting", ..))));
            frame.wait()?;
            // Editing just the cutoff or switch must keep the resident BLAS.
            let layout = (bounces, materials[0].transmission > 0., materials.len());
            if last_layout.replace(layout) == Some(layout) {
                let resident = renderer
                    .ray_scene()
                    .ok_or("missing ray scene after roulette change")?;
                assert_eq!(resident.stats().mesh_builds, 0);
            }
            if mode == TransportMode::Path {
                assert!(!fused);
            } else if !fused {
                #[cfg(feature = "dx12")]
                return Err("expected Deferred Hybrid lighting".into());
                #[cfg(not(feature = "dx12"))]
                return Ok(None);
            }
            Ok(Some(d.read_f32(
                renderer.ray_output().ok_or("missing ray output")?,
            )?))
        };
    let mut panes = [pane.clone(), pane];
    panes[0].color = [0.125, 0.0625, 0., 1.];
    let Some(full) = draw(&panes, false, 2)? else {
        return Ok(());
    };
    let mut draw = |m: &[pbr::Material], enabled, depth| -> Result<Vec<[f32; 4]>> {
        draw(m, enabled, depth)?.ok_or_else(|| "lighting mode changed during the test".into())
    };
    let check = |image: &[[f32; 4]], value: f32| {
        assert!(
            image.iter().all(|v| (v[0] - value).abs() < 1e-5
                && (v[1] - value * 0.5).abs() < 1e-5
                && v[2].abs() < 1e-6
                && v[3] == 1.),
            "{:?}",
            image[image.len() / 2]
        );
    };
    check(&full, 0.125);
    check(&draw(&panes, true, 1)?, 0.125);
    check(&draw(&panes, true, 2)?, 0.125);
    let mut metal = [0, 1].map(|_| pbr::Material {
        roughness: 0.,
        metallic: 1.,
        ..Default::default()
    });
    for (threshold, tint, survivor) in [
        (0.25, 0.125, 0.25),
        (0.25, 0.015_625, 0.125),
        (0.03125, 0.015_625, 0.03125),
    ] {
        metal[0].color = [tint, tint * 0.5, 0., 1.];
        check(&draw(&metal, false, 2)?, tint);
        // Even a dark path keeps its full contribution above the chosen threshold.
        cutoff.set(tint * 0.5);
        check(&draw(&metal, true, 2)?, tint);
        cutoff.set(threshold);
        let pixels = draw(&metal, true, 2)?;
        let mut sum = 0.;
        for v in &pixels {
            assert!(
                v[3] == 1.
                    && (v[0] == 0. || (v[0] - survivor).abs() < 1e-5)
                    && (v[1] - v[0] * 0.5).abs() < 1e-5
                    && v[2].abs() < 1e-6,
                "{v:?}"
            );
            sum += v[0];
        }
        let mean = sum / pixels.len() as f32;
        assert!((mean - tint).abs() < 0.004, "{mean} vs {tint}");
    }
    if mode == TransportMode::Path {
        cutoff.set(0.25);
        // A mirror after one or two panes gets p = 0.125 / 0.25. The
        // single-pane path crosses the tinted pane again on its return.
        // That transmission must not trigger a second roulette decision.
        let window = [panes[0].clone(), metal[1].clone()];
        let layers = [panes[0].clone(), panes[1].clone(), metal[1].clone()];
        for materials in [&window[..], &layers[..]] {
            let full = draw(materials, false, 3)?;
            assert!(full.iter().all(|v| v[0] > 0. && v[0] <= 0.12501));
            let samples = draw(materials, true, 3)?;
            let mut alive = 0;
            for (sample, expected) in samples.iter().zip(&full) {
                assert_eq!(sample[3], 1.);
                let survived = sample[0] > 0.;
                alive += usize::from(survived);
                let weight = if survived { 2. } else { 0. };
                for c in 0..3 {
                    assert!(
                        (sample[c] - expected[c] * weight).abs() < 1e-5,
                        "{sample:?} vs {expected:?}"
                    );
                }
            }
            let fraction = alive as f32 / full.len() as f32;
            assert!((fraction - 0.5).abs() < 0.025, "{schedule:?} {fraction}");
            assert_eq!(draw(materials, false, 3)?, full);
        }
        ctx.check_validation()?;
        return Ok(());
    }
    // Change material features without changing topology, resolution or
    // sampling. A stale single-medium or clear-medium program leaks light.
    panes[0].color = [0.5, 0.25, 0., 1.];
    panes[0].thickness = 1.;
    check(&draw(&panes, true, 2)?, 0.5);
    panes[0].attenuation_color = [0.5; 3];
    panes[0].attenuation_distance = 1.;
    check(&draw(&panes, true, 2)?, 0.);
    panes[1].thickness = 1.;
    let nested = draw(&panes, true, 2)?;
    // The tinted first interval spans 0.25 at the central pixel.
    check(
        &nested[nested.len() / 2..=nested.len() / 2],
        0.5 * 0.5_f32.powf(0.25),
    );
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn deferred_mirror_tracks_an_offscreen_material_graph() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let mut renderer = Renderer3D::new(&ctx);
    let target = ctx.create_texture(17, 13)?;
    // The camera at Z=3 faces the mirror at zero. Only its reflection
    // sees the second plane at Z=4, behind the eye.
    let instances = [0, 1].map(|i| pbr::Instance {
        motion_id: i as u64 + 1,
        model: Mat4::from_translation(Vec3::Z * (i as f32 * 4.)),
        material: i,
        geometry: &chain,
    });
    let mut materials = [
        pbr::Material {
            metallic: 1.,
            roughness: 0.,
            ..Default::default()
        },
        pbr::Material {
            workflow: pbr::Workflow::Unlit,
            double_sided: true,
            color: [1., 0., 0., 1.],
            ..Default::default()
        },
    ];
    let settings = pbr::RaySettings {
        mode: TransportMode::Hybrid,
        direct_lighting: pbr::DirectLighting::Deferred,
        environment: [0.; 3],
        bounces: 2,
        ..Default::default()
    };
    let graph = Some(std::sync::Arc::new("color=rgb(0,1,0)".parse()?));
    for custom in [false, true, false] {
        materials[1].shader = if custom { graph.clone() } else { None };
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &materials,
            instances: &instances,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let frame = scene.render_rays(
            &mut renderer,
            &target,
            [17, 13],
            View::default(),
            settings,
            &[],
        )?;
        let fused = frame
            .submissions
            .iter()
            .any(|j| j.pass_info().unwrap().0 == "Hybrid lighting");
        frame.wait()?;
        if cfg!(feature = "dx12") {
            assert!(fused);
        }
        if !fused {
            return Ok(());
        }
        let c = d.read_f32(renderer.ray_output().unwrap())?[110];
        let channel = usize::from(custom);
        assert!(
            c[channel] > 0.999 && c[1 - channel] < 0.001 && c[2] < 0.001 && c[3] == 1.,
            "{custom} {c:?}"
        );
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn local_continuations_preserve_pixel_identity_across_partial_tiles_and_bands() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    // Three panes keep full and partial tiles active at either queue cut.
    // The final seven rows reuse the first band's slots.
    let size = [83, 727];
    let target = ctx.create_texture(size[0], size[1])?;
    let instances = [0, 1, 2, 3].map(|i| pbr::Instance {
        motion_id: i as u64 + 1,
        model: Mat4::from_translation(-0.25 * i as f32 * Vec3::Z),
        material: i,
        geometry: &chain,
    });
    let pane = pbr::Material {
        metallic: 0.,
        roughness: 0.,
        transmission: 1.,
        ior: 1.,
        ..Default::default()
    };
    let mut materials = [
        pane.clone(),
        pane.clone(),
        pane,
        pbr::Material {
            metallic: 0.,
            roughness: 0.7,
            color: [0.25, 0.5, 0.9, 1.],
            ..Default::default()
        },
    ];
    materials[0].color = [0.25, 0.25, 0.25, 1.];
    // Thin transmission owns no volume. Switching it off must select
    // the opaque one-sample programs for both the producer and the resume.
    let mut opaque = materials.clone();
    for material in &mut opaque {
        material.transmission = 0.;
        material.roughness = 0.5;
    }
    // The third interface sees the IOR set at the second one. Reloading
    // exterior IOR or sorting the stack by material would change its result.
    let mut nested = materials.clone();
    for (material, ior) in nested.iter_mut().zip([1.52, 1.24, 1.43]) {
        material.ior = ior;
        material.thickness = 0.1;
    }
    // Exercise the full footprint/medium record with the same geometry.
    let mut coated = nested.clone();
    coated[2].clearcoat = 0.3;
    let mut single = materials.clone();
    single[0].thickness = 0.1;
    use TransportMode::{Hybrid, Path};
    use pbr::DirectLighting::{Deferred, Integrated};
    // Only Deferred supports roulette and spatial filtering. The other
    // modes exercise both queue cuts, nested IORs and the full fallback.
    for (mode, direct_lighting, roulette) in [
        (Hybrid, Deferred, false),
        (Hybrid, Deferred, true),
        (Hybrid, Integrated, false),
        (Path, Integrated, false),
    ] {
        // Keep both renderers alive across palette changes. The same mesh
        // and camera must switch the producer and resume programs together.
        let mut mega = Renderer3D::new(&ctx);
        let mut local = Renderer3D::new(&ctx);
        let mut draw = |schedule, depth, palette: &[pbr::Material], filtered| -> Result<_> {
            let renderer = if schedule == PathSchedule::Local {
                &mut local
            } else {
                &mut mega
            };
            let scene = pbr::Scene {
                atlas: &atlas,
                materials: palette,
                instances: &instances[..depth],
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 1,
            };
            let settings = pbr::RaySettings {
                mode,
                direct_lighting,
                environment: [1.; 3],
                schedule,
                samples: if filtered { 3 } else { 1 },
                indirect_denoise: if filtered { [0.6, 1., 0.25] } else { [0.; 3] },
                bounces: 6,
                path_roulette: roulette,
                ..Default::default()
            };
            let pass = if direct_lighting == Deferred {
                assert!(settings.supports_deferred_direct());
                "Hybrid lighting"
            } else {
                "Ray transport"
            };
            // Force a cluster barrier in every padded workgroup.
            let lamps = [Light::lux([0., 0., -1.], [0.1; 3]); 10];
            let mut captures = Vec::new();
            for _ in 0..2 {
                let frame = scene.render_rays(
                    renderer,
                    &target,
                    size,
                    View {
                        vertical_fov: 0.02,
                        ..View::default()
                    },
                    settings,
                    if filtered { &lamps } else { &[] },
                )?;
                assert!(
                    frame
                        .submissions
                        .iter()
                        .any(|j| j.pass_info().unwrap().0 == pass)
                );
                frame.wait()?;
                assert_eq!(renderer.ray_schedule(), Some(schedule));
                captures.push(d.read_f32(renderer.ray_output().unwrap())?);
            }
            Ok(captures)
        };
        for (depth, palette, filtered) in [
            (4, &opaque, false),
            (4, &materials, false),
            (2, &materials, false),
            // A single solid keeps only one entry in the medium stack.
            (1, &nested, false),
            (4, &single, false),
            (4, &nested, false),
            (4, &single, false),
            (4, &coated, false),
            (4, &materials, true),
        ] {
            if filtered && direct_lighting != Deferred {
                continue;
            }
            let expected = draw(PathSchedule::Megakernel, depth, palette, filtered)?;
            let actual = draw(PathSchedule::Local, depth, palette, filtered)?;
            assert_eq!(actual.len(), expected.len());
            assert!(
                actual
                    .iter()
                    .all(|pixels| pixels.len() == (size[0] * size[1]) as usize)
            );
            for (a, b) in actual.iter().flatten().zip(expected.iter().flatten()) {
                assert!(a.iter().all(|x| x.is_finite()) && a[3] == 1.);
                assert_eq!(a, b, "{mode:?} {direct_lighting:?} {depth} panes");
            }
            assert!(expected[0].iter().any(|p| p[0] > 0.));
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn local_tree_tracks_sky_mixture_changes_without_changing_draws() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let instances = [0, 1].map(|i| pbr::Instance {
        geometry: &chain,
        motion_id: i as u64,
        material: i,
        model: if i == 0 {
            Mat4::IDENTITY
        } else {
            Mat4::from_translation(Vec3::new(1., 0., 4.)) * Mat4::from_scale(Vec3::splat(0.125))
        },
    });
    let materials = [
        pbr::Material {
            metallic: 0.,
            roughness: 0.8,
            ..Default::default()
        },
        pbr::Material {
            emissive: [0., 1., 0.],
            emissive_strength: 1.,
            double_sided: true,
            ..Default::default()
        },
    ];
    let scene = pbr::Scene {
        instances: &instances,
        materials: &materials,
        atlas: &atlas,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    // Same dimensions and leaf count. Only the concentrated map has zero
    // cosine weight. Both the forward draw and complementary MIS must switch.
    let mut rgb = [[1., 0., 0.]; 256];
    let broad = GpuEnvironment::from_latlong(&d, [256, 1], &rgb)?;
    rgb[64] = [4096., 0., 0.];
    let narrow = GpuEnvironment::from_latlong(&d, [256, 1], &rgb)?;
    let mut local = Renderer3D::new(&ctx);
    let mut mega = Renderer3D::new(&ctx);
    let size = [41, 33];
    let target = ctx.create_texture(size[0], size[1])?;
    for sky in [&narrow, &broad, &narrow] {
        let render = |r: &mut Renderer3D, schedule| -> Result<_> {
            r.set_ray_environment(Some(sky.clone()))?;
            let settings = pbr::RaySettings {
                mode: TransportMode::Hybrid,
                direct_lighting: pbr::DirectLighting::Deferred,
                samples: 1,
                bounces: 6,
                path_roulette: false,
                schedule,
                ..Default::default()
            };
            scene
                .render_rays(r, &target, size, View::default(), settings, &[])?
                .wait()?;
            assert_eq!(r.ray_schedule(), Some(schedule));
            Ok(d.read_f32(r.ray_output().unwrap())?)
        };
        let reference = render(&mut mega, PathSchedule::Megakernel)?;
        let actual = render(&mut local, PathSchedule::Local)?;
        assert!(actual.iter().any(|p| p[0] > 0.));
        assert!(actual.iter().any(|p| p[1] > 0.));
        for (a, b) in actual.iter().zip(reference) {
            assert_eq!(*a, b);
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn exact_lamp_keeps_the_environment_draw_and_complementary_weight() -> Result<()> {
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[pbr::Material {
            color: [1.; 4],
            metallic: 0.,
            specular: 0.,
            cutoff: Some(0.5),
            ..Default::default()
        }],
        instances: &[pbr::Instance {
            geometry: &chain,
            motion_id: 1,
            model: Mat4::IDENTITY,
            material: 0,
        }],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut renderer = Renderer3D::new(&ctx);
    let sky = GpuEnvironment::from_latlong(&device, [1, 1], &[[0., 0., 1.]])?;
    renderer.set_ray_environment(Some(sky))?;
    let size = [96, 96];
    let target = ctx.create_texture(size[0], size[1])?;
    // A bright red sun dominates the tree but is already summed exactly.
    // The remaining sky draw must not disappear whenever that sun wins.
    let sun = Light::lux([0., 0., -1.], [64. * PI, 0., 0.]);
    for bounces in [0, 1] {
        let settings = pbr::RaySettings {
            mode: TransportMode::Hybrid,
            direct_lighting: pbr::DirectLighting::Deferred,
            samples: 1,
            bounces,
            ..Default::default()
        };
        scene
            .render_rays(
                &mut renderer,
                &target,
                size,
                View::default(),
                settings,
                std::slice::from_ref(&sun),
            )?
            .wait()?;
        let direct = renderer.ray_plan().unwrap().direct;
        if cfg!(feature = "dx12") {
            assert_eq!(direct, pbr::DirectLighting::Deferred);
        }
        if direct != pbr::DirectLighting::Deferred {
            continue;
        }
        let pixels = device.read_f32(renderer.ray_output().unwrap())?;
        assert!(
            pixels
                .iter()
                .all(|p| (p[0] - 64.).abs() < 0.001 && p[3] == 1.)
        );
        let lit = pixels.iter().filter(|p| p[2] > 0.).count();
        assert!(lit > pixels.len() / 3, "only {lit} sky contributions");
        if bounces == 1 {
            // Unit Lambertian reflectance under unit sky radiance. Include
            // the complementary BSDF miss and test for a double count.
            let mean = pixels.iter().map(|p| p[2]).sum::<f32>() / pixels.len() as f32;
            assert!((mean - 1.).abs() < 0.04, "blue mean {mean}");
        }
    }
    ctx.check_validation()?;
    Ok(())
}
