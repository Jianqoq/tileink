//! A narrow red strip can be wholly inside a pixel without covering its center.
use super::*;
use tileink::scene3d::{Msaa, Renderer3D, View, pbr};

#[test]
fn hybrid_cutouts_match_closest_hits_and_rebind_coverage() -> Result<()> {
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    // The first texel is transparent. Use opposite UV0 and UV3 values on
    // the extended mesh so a lost vertex input cannot pass this test.
    let texels = [255, 255, 255, 0, 255, 255, 255, 255];
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [([2, 1], &texels[..])])?;
    upload.wait()?;
    let size = [32, 16];
    let target = ctx.create_texture(size[0], size[1])?;
    for extended in [false, true] {
        let mut quad = vertices();
        let mut extra = [pbr::Attributes::default(); 4];
        for (v, attr) in quad.iter_mut().zip(&mut extra) {
            let u = 0.5 + v.position[0] / 8.;
            attr.extra_uv[2] = [u, 0.5];
            attr.color[3] = 0.5;
            v.uv = [if extended { 1. - u } else { u }, 0.5];
        }
        let mesh = if extended {
            Mesh::with_attributes(&ctx, &quad, QUAD, &extra)?
        } else {
            Mesh::new(&ctx, &quad, QUAD)?
        };
        let chain = LodChain::new(&mesh);
        let mut renderer = Renderer3D::new(&ctx);
        let mut reference = Renderer3D::new(&ctx);
        let instances = [0, 1].map(|i| pbr::Instance {
            geometry: &chain,
            motion_id: i as u64 + 1,
            material: i,
            model: Mat4::from_translation(Vec3::Z * if i == 0 { 0.25 } else { 0. }),
        });
        let value = if extended { 0.5 } else { 1. };
        for (shift, nearest, blend, factor, expected) in [
            (0., true, false, 1., [false, true]),
            (0.5, true, false, 1., [true, false]),
            (0., false, false, 1., [false, true]),
            (0., true, true, 0.4, [false, false]),
            (0., true, true, 1., [false, true]),
        ] {
            let mut front = pbr::Material {
                color: [0., 0., 0., factor],
                emissive: [1., 0., 0.],
                emissive_strength: 1.,
                cutoff: (!blend).then_some(0.5 * value),
                blend,
                ..Default::default()
            };
            front.maps[0] = Some(pbr::Map {
                image: 0,
                uv: if extended { 3 } else { 0 },
                address: [tileink::scene3d::AddressMode::Repeat; 2],
                nearest,
                minification: pbr::Minification::default(),
                offset: [shift, 0.],
                scale: [1., 1.],
                rotation: 0.,
            });
            let back = pbr::Material {
                color: [0., 0., 0., 1.],
                emissive: [0., 1., 0.],
                emissive_strength: 1.,
                ..Default::default()
            };
            let scene = pbr::Scene {
                atlas: &atlas,
                instances: &instances,
                materials: &[front, back],
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 1,
            };
            let settings = pbr::RaySettings {
                mode: TransportMode::Hybrid,
                bounces: 0,
                environment: [0.; 3],
                direct_lighting: pbr::DirectLighting::Deferred,
                ..Default::default()
            };
            let frame =
                scene.render_rays(&mut renderer, &target, size, View::default(), settings, &[])?;
            let raster = frame
                .submissions
                .iter()
                .any(|j| j.pass_info().unwrap().0 == "Raster visibility");
            if cfg!(feature = "dx12") {
                assert!(raster);
            }
            assert_eq!(
                raster,
                frame
                    .submissions
                    .iter()
                    .any(|j| j.pass_info().unwrap().0 == "Hybrid lighting")
            );
            frame.wait()?;
            let pixels = device.read_f32(renderer.ray_output().unwrap())?;
            scene
                .render_rays(
                    &mut reference,
                    &target,
                    size,
                    View::default(),
                    pbr::RaySettings {
                        mode: TransportMode::Path,
                        direct_lighting: pbr::DirectLighting::Integrated,
                        ..settings
                    },
                    &[],
                )?
                .wait()?;
            let traced = device.read_f32(reference.ray_output().unwrap())?;
            for (x, visible) in [8, 23].into_iter().zip(expected) {
                let hit = pixels[8 * 32 + x];
                // A registered emitter uses continuous coverage for its energy
                // even though the closest-hit test itself is binary.
                let red = if blend { value * factor } else { 1. };
                let color = if visible {
                    [red, 0., 0., 1.]
                } else {
                    [0., 1., 0., 1.]
                };
                for actual in [hit, traced[8 * 32 + x]] {
                    assert!(
                        actual.iter().zip(color).all(|(a, b)| (a - b).abs() < 1e-5),
                        "extended={extended} blend={blend} nearest={nearest} shift={shift} factor={factor} x={x} expected {color:?}, got {actual:?}"
                    );
                }
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn hybrid_resolves_subpixel_visibility_before_lighting() -> Result<()> {
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let view = View::default();
    let material = pbr::Material {
        color: [1., 0., 0., 1.],
        metallic: 0.,
        specular: 0.,
        ..Default::default()
    };
    let sun = Light::lux([0., 0., -1.], [std::f32::consts::PI, 0., 0.]);
    // Isolate coverage from light selection. Integrated samples one source,
    // while Deferred can evaluate the directional lamp exactly.
    let emitter = pbr::Material {
        color: [0., 0., 0., 1.],
        emissive: [1., 0., 0.],
        emissive_strength: 1.,
        metallic: 0.,
        specular: 0.,
        ..Default::default()
    };
    let mut renderer = Renderer3D::new(&ctx);
    let mut draw = |samples,
                    offset: f32,
                    schedule,
                    direct_lighting,
                    filter: Option<RayFilter>|
     -> Result<Vec<[f32; 4]>> {
        let size = if filter.is_some() {
            [321, 181]
        } else {
            [17, 13]
        };
        let target = ctx.create_texture(size[0], size[1])?;
        let pixel = 6. * (view.vertical_fov * 0.5).tan() / size[1] as f32;
        let integrated = direct_lighting == pbr::DirectLighting::Integrated;
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: std::slice::from_ref(if integrated { &emitter } else { &material }),
            instances: &[pbr::Instance {
                motion_id: 1,
                model: Mat4::from_translation(Vec3::X * (offset * pixel))
                    * Mat4::from_scale(Vec3::new(0.4 * pixel / 8., 1., 1.)),
                material: 0,
                geometry: &chain,
            }],
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        scene
            .render_rays(
                &mut renderer,
                &target,
                size,
                view,
                pbr::RaySettings {
                    samples,
                    bounces: 0,
                    mode: TransportMode::Hybrid,
                    direct_lighting,
                    filter,
                    single_frame: filter.is_some()
                        && !matches!(filter, Some(RayFilter::RayReconstruction(RayModel::F))),
                    schedule,
                    environment: [0., 1., 0.],
                    ..Default::default()
                },
                if integrated {
                    &[]
                } else {
                    std::slice::from_ref(&sun)
                },
            )?
            .wait()?;
        Ok(device.read_f32(renderer.ray_output().ok_or("missing radiance")?)?)
    };
    use PathSchedule::{Local, Megakernel};
    use pbr::DirectLighting::{Deferred, Integrated};
    assert_eq!(draw(1, 0.25, Local, Deferred, None)?[110], [0., 1., 0., 1.]);
    for direct in [Deferred, Integrated] {
        for schedule in [Megakernel, Local] {
            for offset in [0.25, -0.25] {
                let pixels = draw(4, offset, schedule, direct, None)?;
                let c = pixels[110];
                assert!(
                    (c[0] - 0.5).abs() < 0.001 && (c[1] - 0.5).abs() < 0.001,
                    "lost coverage or misweighted direct light: {direct:?} {schedule:?} {c:?}"
                );
                assert_eq!(c[3], 1.);
                assert_eq!(pixels[109], [0., 1., 0., 1.]);
            }
        }
    }
    for offset in [-0.25, 0., 0.25] {
        let pixels = draw(64, offset, Local, Integrated, None)?;
        for y in 0..13 {
            let c = pixels[y * 17 + 8];
            assert!(
                (c[0] - 0.4).abs() < 0.06 && (c[1] - 0.6).abs() < 0.06,
                "{offset} {c:?}"
            );
        }
    }
    // The first hit can be a miss or the thin emitter. Neither guide
    // describes both surfaces. Check the final SDK composition as well.
    for (sdk, method) in [
        ("TILEINK_NRD", RayFilter::Reblur),
        ("TILEINK_NRD", RayFilter::Relax),
        (
            "TILEINK_DLSS_RR",
            RayFilter::RayReconstruction(RayModel::Default),
        ),
        // A continuous frame must also integrate every primary sample.
        ("TILEINK_DLSS_RR", RayFilter::RayReconstruction(RayModel::F)),
    ] {
        if std::env::var_os(sdk).is_none() {
            continue;
        }
        for offset in [0., 0.25] {
            let pixels = draw(64, offset, Local, Integrated, Some(method))?;
            let c = pixels[90 * 321 + 160];
            assert!(
                (c[0] - 0.4).abs() < 0.06 && (c[1] - 0.6).abs() < 0.06,
                "mixed surface lost during {method:?} composition: {offset} {c:?}"
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn masked_reconstruction_reuses_raster_guides_after_an_opaque_frame() -> Result<()> {
    let Some((ctx, _)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let mut renderer = Renderer3D::new(&ctx);
    let size = [321, 181];
    let target = ctx.create_texture(size[0], size[1])?;
    for (sdk, filter) in [
        (
            "TILEINK_DLSS_RR",
            RayFilter::RayReconstruction(RayModel::Default),
        ),
        ("TILEINK_NRD", RayFilter::Reblur),
        ("TILEINK_NRD", RayFilter::Relax),
    ] {
        if std::env::var_os(sdk).is_none() {
            continue;
        }
        for cutoff in [None, Some(0.5), None] {
            let scene = pbr::Scene {
                atlas: &atlas,
                materials: &[pbr::Material {
                    cutoff,
                    ..Default::default()
                }],
                instances: &[pbr::Instance {
                    geometry: &chain,
                    model: Mat4::IDENTITY,
                    motion_id: 1,
                    material: 0,
                }],
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 1,
            };
            let frame = scene.render_rays(
                &mut renderer,
                &target,
                size,
                View::default(),
                pbr::RaySettings {
                    mode: TransportMode::Hybrid,
                    direct_lighting: pbr::DirectLighting::Deferred,
                    filter: Some(filter),
                    schedule: PathSchedule::Local,
                    single_frame: true,
                    ..Default::default()
                },
                &[],
            )?;
            let has = |name| {
                frame
                    .submissions
                    .iter()
                    .any(|j| j.pass_info().unwrap().0 == name)
            };
            if cfg!(feature = "dx12") || has("Raster visibility") {
                assert!(!has("Primary visibility"));
                assert!(has("Raster visibility") && has("G-buffer resolve"));
                assert!(has("Hybrid lighting"));
                assert_eq!(
                    renderer.ray_plan().unwrap().direct,
                    pbr::DirectLighting::Deferred
                );
            }
            assert!(has("Ray filter"));
            frame.wait()?;
        }
    }
    ctx.check_validation()?;
    Ok(())
}
