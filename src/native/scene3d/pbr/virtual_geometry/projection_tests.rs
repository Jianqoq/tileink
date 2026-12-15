//! Compact into distinct per-face instance windows. The reference path
//! submits the same ordered material list and clips each light projection.
use crate::scene3d::{
    Lighting, LodChain, Mat4, Mesh, Msaa, Renderer3D, ShadowMap, Vec3, View, pbr,
};

#[test]
fn gpu_visibility_matches_host_for_layered_materials_and_shadow_pages()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let env = ctx.create_texture(1, 1)?;
    env.upload_rgba8(vec![100, 100, 100, 255])?.wait()?;
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let (vertices, indices) = super::tests::grid(1);
    let mesh = Mesh::with_attributes(&ctx, &vertices, &indices, &[pbr::Attributes::default(); 4])?;
    let chain = LodChain::new(&mesh);
    let materials = [
        pbr::Material {
            metallic: 0.,
            ..Default::default()
        },
        pbr::Material {
            color: [1., 0., 0., 0.5],
            blend: true,
            ..Default::default()
        },
    ];
    let mut instances: Vec<_> = (0..131)
        .map(|i| pbr::Instance {
            geometry: &chain,
            material: 0,
            motion_id: i + 1,
            model: Mat4::from_translation(Vec3::X * 32.),
        })
        .collect();
    instances[0].model = Mat4::IDENTITY;
    // Exercise inclusive rank on both sides of each 32-lane visibility word.
    for (j, i) in [31, 32, 63, 64, 95, 96].into_iter().enumerate() {
        instances[i].model = Mat4::from_translation(Vec3::new(-0.75 + 0.3 * j as f32, 0.6, 0.25))
            * Mat4::from_scale(Vec3::splat(0.08));
    }
    instances[127].model =
        Mat4::from_translation(Vec3::Z * 0.25) * Mat4::from_scale(Vec3::splat(0.25));
    instances[128].material = 1;
    instances[128].model =
        Mat4::from_translation(Vec3::Z * 0.5) * Mat4::from_scale(Vec3::splat(0.5));
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        contact_radius: 0.,
        max_transparent_layers: 2,
    };
    let mut primary = Lighting::new(&env);
    primary.samples = 1;
    primary.shadow = Some(ShadowMap {
        center: Vec3::ZERO,
        radius: 2.,
        bias: 0.0001,
    });
    let mut light = pbr::Illumination::from(primary);
    // The remote casters are invisible to both camera and sun. A point
    // light can still see them and must get the same faces on either path.
    let lights = [pbr::Light::Point {
        position: Vec3::new(32., 0., 2.),
        intensity: Vec3::ONE,
        range: 8.,
    }];
    light.local_shadows = true;
    light.lights = &lights;
    light.cascades = true;
    light.quality.resolution = 512;
    light.quality.atlas_limit = 1024;
    light.quality.virtual_pages = true;
    let dst = ctx.create_texture(96, 96)?;
    let mut captures = Vec::new();
    for threshold in [usize::MAX, 1] {
        let mut renderer = Renderer3D::new(&ctx);
        renderer.set_gpu_visibility_threshold(threshold);
        let stats = scene
            .render(&mut renderer, &dst, [96; 2], View::default(), light)?
            .wait()?;
        assert_eq!(stats.gpu_visibility, threshold == 1);
        let pixels = dst.readback()?.readback()?.pixels;
        assert_ne!(pixels[48 * 96 + 48], pixels[48 * 96 + 24]);
        assert!(!stats.shadow_reused);
        assert!(
            renderer
                .pbr
                .as_ref()
                .unwrap()
                .shadow_hits
                .get()
                .1
                .iter()
                .any(|&count| count > 0)
        );
        // Let receiver priorities settle before checking the static cache.
        scene
            .render(&mut renderer, &dst, [96; 2], View::default(), light)?
            .wait()?;
        let pixels = dst.readback()?.readback()?.pixels;
        let steady = scene
            .render(&mut renderer, &dst, [96; 2], View::default(), light)?
            .wait()?;
        assert!(steady.shadow_reused);
        assert_eq!(pixels, dst.readback()?.readback()?.pixels);
        let maps = renderer
            .pbr
            .as_ref()
            .unwrap()
            .shadow
            .as_ref()
            .unwrap()
            .1
            .readback()?
            .readback()?
            .pixels;
        let covered: Vec<_> = maps.into_iter().map(|pixel| pixel >> 24 != 0).collect();
        assert!(covered.iter().any(|v| *v));
        captures.push((pixels, covered));
        let mut moved = instances
            .iter()
            .map(|i| pbr::Instance { ..*i })
            .collect::<Vec<_>>();
        moved[0].model = Mat4::from_translation(Vec3::Y * 0.3);
        let moved_scene = pbr::Scene {
            instances: &moved,
            ..scene
        };
        // Freeze demand for the reference. Moving the object can change
        // next frame's receiver priorities and thus physical tile order.
        let previous = renderer.pbr.as_ref().unwrap().shadow_hits.get();
        let changed = moved_scene
            .render(&mut renderer, &dst, [96; 2], View::default(), light)?
            .wait()?;
        assert!(!changed.shadow_reused);
        assert!(changed.shadow_cached >= 6);
        assert!(changed.shadow_redrawn > 0);
        let partial = renderer
            .pbr
            .as_ref()
            .unwrap()
            .shadow
            .as_ref()
            .unwrap()
            .1
            .readback()?
            .readback()?
            .pixels;
        renderer.pbr.as_mut().unwrap().shadow_key = None;
        renderer.pbr.as_ref().unwrap().shadow_hits.set(previous);
        moved_scene
            .render(&mut renderer, &dst, [96; 2], View::default(), light)?
            .wait()?;
        let full = renderer
            .pbr
            .as_ref()
            .unwrap()
            .shadow
            .as_ref()
            .unwrap()
            .1
            .readback()?
            .readback()?
            .pixels;
        let differences = partial.iter().zip(&full).filter(|(a, b)| a != b).count();
        assert_eq!(differences, 0, "partial refresh must erase old silhouettes");
        let restored = scene
            .render(&mut renderer, &dst, [96; 2], View::default(), light)?
            .wait()?;
        assert!(!restored.shadow_reused);
        // Only a distant local light sees this caster. In particular the
        // final directional page is clean. Using its absence to infer the
        // indirect argument base would fetch unrelated instance data.
        let mut remote = instances
            .iter()
            .map(|i| pbr::Instance { ..*i })
            .collect::<Vec<_>>();
        remote[1].model = Mat4::from_translation(Vec3::new(33., 1., 0.));
        let remote_scene = pbr::Scene {
            instances: &remote,
            ..scene
        };
        let render_remote = |r: &mut Renderer3D| -> Result<_, Box<dyn std::error::Error>> {
            let stats = remote_scene
                .render(r, &dst, [96; 2], View::default(), light)?
                .wait()?;
            let pixels = r
                .pbr
                .as_ref()
                .unwrap()
                .shadow
                .as_ref()
                .unwrap()
                .1
                .readback()?
                .readback()?
                .pixels;
            Ok((stats, pixels))
        };
        let (partial, tiles) = render_remote(&mut renderer)?;
        assert!(partial.shadow_redrawn > 0 && partial.shadow_cached > 0);
        renderer.pbr.as_mut().unwrap().shadow_key = None;
        let (_, expected) = render_remote(&mut renderer)?;
        assert!(
            tiles == expected,
            "local-only page updates must retain the correct indirect argument base"
        );
    }
    assert_eq!(
        captures[0]
            .1
            .iter()
            .zip(&captures[1].1)
            .filter(|(a, b)| a != b)
            .count(),
        0,
        "shadow atlas coverage changed"
    );
    assert_eq!(
        captures[0]
            .0
            .iter()
            .zip(&captures[1].0)
            .filter(|(a, b)| a != b)
            .count(),
        0,
        "peeling or shading changed"
    );
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn mixed_visibility_interleaves_indirect_windows_and_virtual_pages()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let env = ctx.create_texture(1, 1)?;
    env.upload_rgba8(vec![120, 120, 120, 255])?.wait()?;
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let (v, i) = super::tests::grid(1);
    let mesh = Mesh::with_attributes(&ctx, &v, &i, &[pbr::Attributes::default(); 4])?;
    let quad = LodChain::new(&mesh);
    let (v, i) = super::tests::grid(32);
    let a = vec![pbr::Attributes::default(); v.len()];
    let dst = ctx.create_texture(128, 112)?;
    for page in [
        Mesh::virtualized(&ctx, &v, &i, &a)?,
        Mesh::streamed(&ctx, &v, &i, &a, 4 << 20)?,
    ] {
        let chain = LodChain::new(&page);
        let mats = [
            pbr::Material {
                color: [1., 0.2, 0., 1.],
                ..Default::default()
            },
            pbr::Material {
                color: [0., 0.3, 1., 1.],
                ..Default::default()
            },
        ];
        let objects = (0..260)
            .map(|slot| {
                let x = match slot {
                    0 => -0.7,
                    1 => -0.3,
                    128 => 0.,
                    129 => 0.35,
                    259 => 0.7,
                    _ => 500.,
                };
                let virtualized = matches!(slot, 1 | 128 | 259);
                pbr::Instance {
                    geometry: if virtualized { &chain } else { &quad },
                    motion_id: slot + 1,
                    material: usize::from(virtualized),
                    model: Mat4::from_translation(Vec3::X * x)
                        * Mat4::from_scale(Vec3::splat(0.15)),
                }
            })
            .collect::<Vec<_>>();
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &mats,
            instances: &objects,
            msaa: Msaa::Off,
            max_error_pixels: 1.,
            contact_radius: 0.,
            max_transparent_layers: 2,
        };
        let mut captures = Vec::new();
        for threshold in [usize::MAX, 1] {
            let mut renderer = Renderer3D::new(&ctx);
            renderer.set_gpu_visibility_threshold(threshold);
            for _ in 0..3 {
                let stats = scene
                    .render(
                        &mut renderer,
                        &dst,
                        [128, 112],
                        View::default(),
                        pbr::Illumination::from(Lighting::new(&env)),
                    )?
                    .wait()?;
                assert!(stats.meshlets > 0);
                if threshold == 1 {
                    assert_eq!(stats.culled, 0);
                    assert!(stats.resident_bytes > 257 * 176);
                }
            }
            captures.push(dst.readback()?.readback()?.pixels);
        }
        assert!(captures[0].windows(2).any(|v| v[0] != v[1]));
        assert_eq!(
            captures[0]
                .iter()
                .zip(&captures[1])
                .filter(|(a, b)| a != b)
                .count(),
            0
        );
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn finer_shadow_view_limits_lod_independently_of_camera_resolution()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let upload = |n| {
        let (vertices, indices) = super::tests::grid(n);
        Mesh::with_attributes(
            &ctx,
            &vertices,
            &indices,
            &vec![pbr::Attributes::default(); vertices.len()],
        )
    };
    let fine = upload(2)?;
    let coarse = upload(1)?;
    let mut chain = LodChain::new(&fine);
    chain.push(&coarse, 0.005)?;
    let view = Mat4::from_translation(Vec3::Z * 0.5);
    let choose = |side| {
        chain
            .select_views(Mat4::IDENTITY, [(view, [32; 2]), (view, [side; 2])], 1.)
            .unwrap()
    };
    assert!(std::ptr::eq(choose(32), &coarse));
    assert!(std::ptr::eq(choose(1024), &fine));
    Ok(())
}
