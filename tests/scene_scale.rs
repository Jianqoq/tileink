#![cfg(tileink_native_runtime)]
#[path = "support/graphics.rs"]
mod graphics;
use tileink::{scene3d::*, *};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

#[test]
fn sampling_memory_keeps_in_flight_work_and_cloned_contexts_usable() -> TestResult {
    let ctx = graphics::context()?;
    let other = ctx.clone();
    let supported = ctx.memory_usage().is_some();
    let mut renderer = NativeRenderer::with_context(&ctx, 257, 113)?;
    let target = ctx.create_texture(257, 113)?;
    renderer.set_clear_color(peniko::Color::WHITE);
    let receipt = renderer.render_to_texture(&Canvas::new(257, 113, 1.), &target)?;
    let sample = other.memory_usage();
    assert_eq!(sample.is_some(), supported);
    receipt.wait()?;
    assert!(
        target
            .readback()?
            .readback()?
            .pixels
            .iter()
            .all(|&v| v == u32::MAX)
    );
    assert_eq!(ctx.memory_usage().is_some(), supported);
    Ok(())
}

#[test]
fn gpu_visibility_compacts_across_uniform_windows_without_losing_late_instances() -> TestResult {
    let ctx = graphics::context()?;
    let env = white(&ctx)?;
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let vertices = [[-0.3, -0.3], [0.3, -0.3], [0., 0.3]].map(|[x, y]| Vertex {
        position: [x, y, 0.],
        normal: [0., 0., 1.],
        uv: [0.; 2],
    });
    let mesh = Mesh::with_attributes(
        &ctx,
        &vertices,
        &[0, 1, 2],
        &[pbr::Attributes::default(); 3],
    )?;
    let other = Mesh::with_attributes(
        &ctx,
        &vertices,
        &[0, 1, 2],
        &[pbr::Attributes::default(); 3],
    )?;
    let shapes = [LodChain::new(&mesh), LodChain::new(&other)];
    let mut lighting = Lighting::new(&env);
    lighting.shadow = Some(ShadowMap {
        center: Vec3::ZERO,
        radius: 12.,
        bias: 0.001,
    });
    let dst = ctx.create_texture(129, 97)?;
    let mut renderer = Renderer3D::new(&ctx);
    let mut render = |many: bool| -> TestResult<_> {
        let list = (0..1051)
            .filter_map(|i| {
                let x = match i {
                    127 => -1.,
                    128 => 0.,
                    1050 => 1.,
                    _ if many => 8.,
                    _ => return None,
                };
                Some(pbr::Instance {
                    motion_id: i + 1,
                    geometry: &shapes[(i as usize / 73) % 2],
                    model: Mat4::from_translation(Vec3::X * x),
                    material: 0,
                })
            })
            .collect::<Vec<_>>();
        let stats = pbr::Scene {
            atlas: &atlas,
            materials: &[pbr::Material::default()],
            instances: &list,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            contact_radius: 0.,
            max_transparent_layers: 1,
        }
        .render(&mut renderer, &dst, [129, 97], View::default(), lighting)?
        .wait()?;
        assert_eq!(
            stats.gpu_visibility,
            many && cfg!(any(feature = "dx12", feature = "vulkan"))
        );
        Ok(dst.readback()?.readback()?.pixels)
    };
    let reference = render(false)?;
    assert!(reference.iter().any(|&p| p != 0));
    assert_eq!(render(true)?, reference);
    ctx.check_validation()?;
    Ok(())
}

fn mesh(ctx: &NativeContext, split: bool) -> TestResult<Mesh> {
    let vertices = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.], [0., 0.]].map(|[x, y]| Vertex {
        position: [x, y, 0.],
        normal: [0., 0., 1.],
        uv: [0.5, 0.5],
    });
    let indices: &[u32] = if split {
        &[0, 1, 4, 1, 2, 4, 2, 3, 4, 3, 0, 4]
    } else {
        &[0, 1, 2, 0, 2, 3]
    };
    Ok(Mesh::new(ctx, &vertices, indices)?)
}
fn white(ctx: &NativeContext) -> TestResult<NativeTexture> {
    let t = ctx.create_texture(1, 1)?;
    let mut ui = NativeRenderer::with_context(ctx, 1, 1)?;
    ui.set_clear_color(peniko::Color::WHITE);
    ui.render_to_texture(&Canvas::new(1, 1, 1.), &t)?.wait()?;
    Ok(t)
}

#[test]
fn lod_visibility_preserves_the_image_at_frustum_edges_and_across_edits() -> TestResult {
    let ctx = graphics::context()?;
    let full = mesh(&ctx, true)?;
    let low = mesh(&ctx, false)?;
    let mut chain = LodChain::new(&full);
    assert!(chain.push(&low, 0.).is_err());
    assert!(chain.push(&low, f32::INFINITY).is_err());
    chain.push(&low, 0.025)?;
    assert!(chain.push(&low, 0.01).is_err());
    let sky = white(&ctx)?;
    let mut scene = Scene3D::new(&ctx);
    let mut renderer = Renderer3D::new(&ctx);
    let light = Lighting::new(&sky);
    let target = ctx.create_texture(128, 128)?;
    let view = View::default();
    let mut baseline = Vec::new();
    for (id, x, z) in [
        (0, 0., -16.),
        (1, 2.6, 0.),
        (2, -2.6, 0.),
        (3, 0., 5.),
        (4, 19., 0.),
    ] {
        let model = Mat4::from_translation(Vec3::new(x, 0., z));
        let material = Material::new(&sky);
        scene.set(
            id,
            SceneInstance {
                geometry: &chain,
                material,
                model,
            },
        )?;
        baseline.push(LitInstance {
            motion_id: baseline.len() as u64,
            mesh: &full,
            material,
            model,
        });
    }
    for receipt in renderer.render_lit(&target, [128, 128], view, &baseline, light)? {
        receipt.wait()?;
    }
    let expected = target.readback()?.readback()?;
    let settings = RenderSettings {
        max_error_pixels: 0.5,
        ..Default::default()
    };
    let stats = scene
        .render(&mut renderer, &target, [128, 128], view, light, settings)?
        .wait()?;
    assert_eq!(
        (stats.culled, stats.simplified, stats.triangles),
        (2, 1, 10)
    );
    let actual = target.readback()?.readback()?;
    assert_eq!(expected.pixels, actual.pixels);
    assert_ne!(actual.pixels[64 * 128], 0);
    assert_ne!(actual.pixels[64 * 128 + 127], 0);
    let stamp = scene.revision();
    let invalid = SceneInstance {
        geometry: &chain,
        material: Material::new(&sky),
        model: Mat4::ZERO,
    };
    assert!(scene.set(0, invalid).is_err());
    assert_eq!(scene.revision(), stamp);
    assert!(scene.remove(0));
    assert!(!scene.remove(0));
    assert!(scene.revision() > stamp);
    scene
        .render(&mut renderer, &target, [128, 128], view, light, settings)?
        .wait()?;
    assert_eq!(target.readback()?.readback()?.pixels[64 * 128 + 64], 0);
    let model = Mat4::from_scale(Vec3::new(-0.3, 0.8, 1.));
    scene.set(1, SceneInstance { model, ..invalid })?;
    scene
        .render(&mut renderer, &target, [128, 128], view, light, settings)?
        .wait()?;
    assert_ne!(target.readback()?.readback()?.pixels[64 * 128 + 64], 0);
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn adjacent_instances_share_geometry_without_reusing_the_wrong_texture_or_transform() -> TestResult
{
    let ctx = graphics::context()?;
    let a = mesh(&ctx, true)?;
    let b = mesh(&ctx, false)?;
    let target = ctx.create_texture(192, 64)?;
    let first = white(&ctx)?;
    let second = white(&ctx)?;
    let mut ui = NativeRenderer::with_context(&ctx, 1, 1)?;
    ui.set_clear_color(peniko::Color::from_rgb8(0, 0, 255));
    ui.render_to_texture(&Canvas::new(1, 1, 1.), &second)?
        .wait()?;
    let mut renderer = Renderer3D::new(&ctx);
    let colors = [
        [1., 0., 0., 1.],
        [0., 1., 0., 1.],
        [1.; 4],
        [1.; 4],
        [1.; 4],
    ];
    let draws = std::array::from_fn::<_, 5, _>(|i| Instance {
        mesh: if i == 3 { &b } else { &a },
        albedo: if i == 2 || i == 3 { &second } else { &first },
        model: Mat4::from_translation(Vec3::new((i as f32 - 2.) * 2., 0., 0.))
            * Mat4::from_scale(Vec3::splat(0.6)),
        tint: colors[i],
    });
    renderer
        .render(&target, [192, 64], View::default(), &draws)?
        .ok_or("paused")?
        .wait()?;
    let result = target.readback()?.readback()?;
    for (x, rgb) in [
        (22, [255, 0, 0]),
        (59, [0, 255, 0]),
        (96, [0, 0, 255]),
        (133, [0, 0, 255]),
        (170, [255, 255, 255]),
    ] {
        assert_eq!(result.pixels[32 * 192 + x].to_le_bytes()[..3], rgb);
    }
    // Cross two 16 KiB windows. Equal-depth copies of the first red mesh
    // must not shift the texture or per-instance tint of any following draw.
    for count in [126, 127, 128, 255, 256] {
        let mut repeated = Vec::new();
        repeated.extend(std::iter::repeat_n(draws[0], count));
        repeated.extend(draws);
        renderer
            .render(&target, [192, 64], View::default(), &repeated)?
            .ok_or("paused")?
            .wait()?;
        assert_eq!(target.readback()?.readback()?.pixels, result.pixels);
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn active_surface_budget_is_enforced_per_view_and_never_hides_an_offscreen_caster() -> TestResult {
    let ctx = graphics::context()?;
    let sky = white(&ctx)?;
    let full = mesh(&ctx, true)?;
    let geometry = LodChain::new(&full);
    let mut scene = Scene3D::new(&ctx);
    for (id, model) in [
        (1, Mat4::IDENTITY),
        (
            2,
            Mat4::from_translation(Vec3::new(2., 0., 1.)) * Mat4::from_scale(Vec3::splat(0.35)),
        ),
    ] {
        scene.set(
            id,
            SceneInstance {
                geometry: &geometry,
                model,
                material: Material::new(&sky),
            },
        )?;
    }
    let view = View {
        light: Vec3::new(2., 0., 1.),
        ..Default::default()
    };
    let light = Lighting {
        environment_scale: 0.,
        shadow: Some(ShadowMap {
            center: Vec3::ZERO,
            radius: 3.,
            bias: 0.001,
        }),
        ..Lighting::new(&sky)
    };
    let mut a = Renderer3D::new(&ctx);
    let mut b = Renderer3D::new(&ctx);
    let first = ctx.create_texture(129, 129)?;
    let second = ctx.create_texture(65, 65)?;
    assert!(attachment_bytes([u32::MAX; 2], true).is_err());
    assert_eq!(attachment_bytes([0, u32::MAX], true)?, 0);
    let normal = RenderSettings::default();
    let mut budget = normal;
    budget.surface_budget = Some(0);
    assert!(
        scene
            .render(&mut a, &first, [129, 129], view, light, budget)
            .is_err()
    );
    let paused = scene.render(&mut a, &first, [0, 129], view, light, budget)?;
    assert!(paused.submissions.is_empty());
    let frame = scene.render(&mut a, &first, [129, 129], view, light, normal)?;
    assert_eq!(frame.stats.culled, 0);
    assert!(frame.stats.shadows);
    assert_eq!(frame.stats.surface_bytes, attachment_bytes([129; 2], true)?);
    budget.surface_budget = Some(frame.stats.surface_bytes - 1);
    assert!(
        scene
            .render(&mut a, &first, [129, 129], view, light, budget)
            .is_err()
    );
    let other = scene.render(&mut b, &second, [65, 65], view, light, budget)?;
    assert!(other.stats.shadows);
    frame.wait()?;
    other.wait()?;
    assert_eq!(
        first.readback()?.readback()?.pixels[64 * 129 + 64].to_le_bytes(),
        [0, 0, 0, 255]
    );
    budget.allow_shadow_fallback = true;
    let stats = scene
        .render(&mut a, &first, [129, 129], view, light, budget)?
        .wait()?;
    assert!(!stats.shadows);
    assert_eq!(stats.culled, 1);
    assert!(first.readback()?.readback()?.pixels[64 * 129 + 64].to_le_bytes()[0] > 50);
    assert_eq!(
        second.readback()?.readback()?.pixels[32 * 65 + 32].to_le_bytes(),
        [0, 0, 0, 255]
    );
    ctx.check_validation()?;
    Ok(())
}
#[test]
fn resident_lod_reacts_to_tolerance_and_current_occluders_on_an_odd_target() -> TestResult {
    let ctx = graphics::context()?;
    let env = white(&ctx)?;
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let quad = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.], [0., 0.]].map(|[x, y]| Vertex {
        position: [x, y, 0.],
        normal: [0., 0., 1.],
        uv: [0.5; 2],
    });
    let make = |color, indices: &[u32]| {
        Mesh::with_attributes(
            &ctx,
            &quad,
            indices,
            &[pbr::Attributes {
                color,
                ..Default::default()
            }; 5],
        )
    };
    let high = make([1., 0., 0., 1.], &[0, 1, 4, 1, 2, 4, 2, 3, 4, 3, 0, 4])?;
    let low = make([0., 1., 0., 1.], &[0, 1, 2, 2, 3, 0])?;
    let mut chain = LodChain::new(&high);
    chain.push(&low, 0.02)?;
    let front = LodChain::new(&high);
    let mut renderer = Renderer3D::new(&ctx);
    let size = [133, 117];
    let dst = ctx.create_texture(size[0], size[1])?;
    let mut run = |large: bool, x: f32, tolerance: f32| -> TestResult<_> {
        let instances = (0..if large { 1027 } else { 2 })
            .map(|i| pbr::Instance {
                geometry: if i == 1 { &chain } else { &front },
                motion_id: i + 1,
                material: 0,
                model: match i {
                    0 => Mat4::from_translation(Vec3::new(x, 0., 0.)),
                    1 => {
                        Mat4::from_translation(Vec3::new(0., 0., -6.))
                            * Mat4::from_scale(Vec3::splat(0.28))
                    }
                    _ => Mat4::from_translation(Vec3::new(20., 0., 0.)),
                },
            })
            .collect::<Vec<_>>();
        let stats = pbr::Scene {
            atlas: &atlas,
            materials: &[pbr::Material::default()],
            instances: &instances,
            msaa: Msaa::Off,
            max_error_pixels: tolerance,
            contact_radius: 0.15,
            max_transparent_layers: 1,
        }
        .render(
            &mut renderer,
            &dst,
            size,
            View::default(),
            Lighting::new(&env),
        )?
        .wait()?;
        let driven = large && cfg!(any(feature = "dx12", feature = "vulkan"));
        assert_eq!(stats.lod_candidates > 0, driven);
        assert_eq!(stats.hierarchical_z, driven);
        Ok((stats, dst.readback()?.readback()?.pixels))
    };
    let covered = run(false, 0., 2.)?.1;
    let coarse = run(false, 4., 2.)?.1;
    let detailed = run(false, 4., 0.001)?.1;
    assert_ne!(coarse, detailed);
    assert_ne!(covered, coarse);
    let (first, image) = run(true, 0., 2.)?;
    assert_eq!(image, covered);
    assert_eq!(first.candidate_bytes, first.resident_bytes);
    let (edited, image) = run(true, 4., 2.)?;
    assert_eq!(image, coarse);
    if edited.gpu_visibility {
        assert!(edited.candidate_bytes > 0 && edited.candidate_bytes < first.candidate_bytes / 100);
    }
    let (uniform, image) = run(true, 4., 0.001)?;
    assert_eq!(image, detailed);
    assert_eq!(uniform.candidate_bytes, 0);
    assert_eq!(run(true, 0., 2.)?.1, covered);
    ctx.check_validation()?;
    Ok(())
}
