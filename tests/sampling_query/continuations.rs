use super::*;
use std::f32::consts::PI;
use tileink::scene3d::{Msaa, Renderer3D, View, pbr};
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
            frame.wait()?;
            // Editing just the cutoff or switch must keep the resident BLAS.
            let layout = (bounces, materials[0].transmission > 0., materials.len());
            if last_layout.replace(layout) == Some(layout) {
                let resident = renderer
                    .ray_scene()
                    .ok_or("missing ray scene after roulette change")?;
                assert_eq!(resident.stats().mesh_builds, 0);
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
    let mode = TransportMode::Path;
    for roulette in [false, true] {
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
                environment: [1.; 3],
                schedule,
                samples: if filtered { 3 } else { 1 },
                bounces: 6,
                path_roulette: roulette,
                ..Default::default()
            };
            let pass = "Ray transport";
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
                assert_eq!(a, b, "{mode:?} {depth} panes");
            }
            assert!(expected[0].iter().any(|p| p[0] > 0.));
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn local_nee_at_tracks_sky_mixture_changes_without_changing_draws() -> Result<()> {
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
                mode: TransportMode::Path,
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
