use super::*;

#[test]
fn ray_budget_rejects_invalid_values_without_resetting() -> Result<(), NativeError> {
    let ctx = crate::native::scene3d::lifetime_tests::context()?;
    let mut renderer = Renderer3D::new(&ctx);
    let budget = RayBudget {
        max_distance: 20.,
        max_reflection_roughness: 0.6,
        secondary_sun: false,
    };
    renderer.set_ray_budget(budget)?;
    for (max_distance, max_reflection_roughness) in [
        (0., 1.),
        (1e-10, 1.),
        (1e-8, 0.),
        (f32::INFINITY, 0.),
        (1., f32::NAN),
        (1., 1.1),
    ] {
        assert!(
            renderer
                .set_ray_budget(RayBudget {
                    max_distance,
                    max_reflection_roughness,
                    ..budget
                })
                .is_err()
        );
        assert_eq!(renderer.ray_budget(), budget);
    }
    Ok(())
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[test]
fn rigid_updates_reuse_faces_after_queue_acceptance_and_pack_only_active_signals()
-> Result<(), NativeError> {
    let ctx = crate::native::scene3d::lifetime_tests::context()?;
    if !ctx.supports_ray_queries() {
        return Ok(());
    }
    let mesh = super::super::super::tests::quad();
    let mat = Material::default();
    let scene = |n, dx: f32| {
        Scene::new(
            (0..n)
                .map(|i| {
                    Instance::new(
                        &mesh,
                        Mat4::from_translation(Vec3::X * (dx + i as f32)),
                        &mat,
                    )
                    .unwrap()
                })
                .collect(),
        )
    };
    let mut renderer = Renderer3D::new(&ctx);
    let one = scene(1, 0.);
    let effects = RayEffects {
        shadows: true,
        traversal: Traversal::Hardware,
        ..Default::default()
    };
    renderer.set_ray_effects(&one, effects)?;
    let Index::Native(prior) = &renderer.rays.as_ref().unwrap().pool.nodes else {
        unreachable!()
    };
    assert!(acceleration::build_with(&ctx, &[&mesh], &one, Some(prior.clone()), &[]).is_err());
    let faces = Rc::clone(&renderer.rays.as_ref().unwrap().pool.faces.state);
    let foreign = crate::native::scene3d::lifetime_tests::context()?;
    let depth = ctx.create_texture(32, 32)?;
    depth.upload_rgba8(vec![0; 4096])?.wait()?;
    let mut frames = Vec::new();
    for (i, mask) in [1u32, 1, 2, 3, 4, 5, 6, 7].into_iter().enumerate() {
        let moved = scene(if i < 3 { 1 } else { 2 }, i as f32 * 0.01);
        renderer.set_ray_effects(
            &moved,
            RayEffects {
                shadows: mask & 1 != 0,
                reflections: mask & 2 != 0,
                indirect: mask & 4 != 0,
                ..effects
            },
        )?;
        let trace = renderer.rays.as_mut().unwrap();
        assert!(Rc::ptr_eq(&faces, &trace.pool.faces.state));
        trace.configure(
            &ctx,
            crate::native::scene3d::resolution::Plan::native([32; 2]),
        )?;
        let normal = trace.prepare(&ctx, true)?.unwrap();
        normal
            .upload_rgba8([128, 128, 255, 255].repeat(1024))?
            .wait()?;
        let (result, ticket) = trace.trace(
            &ctx,
            &mut [[0.; 4]; 102],
            (&depth, &normal, None),
            Camera::default(),
            0.,
        )?;
        assert_eq!(result.size, [32, 32 * mask.count_ones()]);
        let maps = trace.maps.as_ref().unwrap();
        assert_eq!(maps.combined.is_none(), mask.is_power_of_two());
        let Index::Native(current) = &trace.pool.nodes else {
            unreachable!()
        };
        assert!(current.built.get());
        assert!(
            acceleration::build_with(&foreign, &[&mesh], &moved, Some(current.clone()), &[])
                .is_err()
        );
        frames.push(ticket);
    }
    for ticket in frames {
        ticket.wait()?;
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn rigid_motion_keeps_camera_jitter_but_resets_ray_history() -> Result<(), NativeError> {
    use crate::scene3d::AntiAliasing;
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let mesh = super::super::super::tests::quad();
    let mat = Material::default();
    let scene = |x| {
        Scene::new(vec![
            Instance::new(&mesh, Mat4::from_translation(Vec3::X * x), &mat).unwrap(),
        ])
    };
    let mut renderer = Renderer3D::new(&ctx);
    renderer.set_anti_aliasing(AntiAliasing::Taa);
    let effects = RayEffects {
        shadows: true,
        traversal: Traversal::Compute,
        ..Default::default()
    };
    renderer.set_ray_effects(&scene(0.), effects)?;
    let first = renderer.post.begin(&ctx, [32; 2], Mat4::IDENTITY)?;
    renderer.post.accepted(None);
    renderer.rays.as_mut().unwrap().iteration = 4;
    renderer.set_ray_effects(&scene(0.25), effects)?;
    assert_eq!(renderer.rays.as_ref().unwrap().iteration, 0);
    assert_ne!(renderer.post.begin(&ctx, [32; 2], Mat4::IDENTITY)?, first);
    renderer.set_ray_effects(
        &scene(0.25),
        RayEffects {
            indirect: true,
            ..effects
        },
    )?;
    assert_eq!(renderer.post.begin(&ctx, [32; 2], Mat4::IDENTITY)?, first);
    Ok(())
}

#[test]
fn staggered_pose_ids_preserve_jitter_until_material_changes() -> Result<(), NativeError> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let a = super::super::super::tests::quad();
    let b = super::super::super::tests::quad();
    let pose = |source: &Mesh| {
        source.refit(
            &[[-1., -1., 0.], [1., -1., 0.], [1., 1., 0.], [-1., 1., 0.]],
            &[0, 1, 2, 0, 2, 3],
        )
    };
    let old = pose(&a)?;
    let keep = pose(&b)?;
    let next = pose(&a)?;
    let matte = Material {
        metallic: 0.,
        ..Default::default()
    };
    let glow = Material {
        emissive: [0., 1., 0.],
        ..Default::default()
    };
    let mut renderer = Renderer3D::new(&ctx);
    renderer.set_anti_aliasing(crate::scene3d::AntiAliasing::Taa);
    let effects = RayEffects {
        shadows: true,
        traversal: Traversal::Compute,
        ..Default::default()
    };
    let mut samples = Vec::new();
    for (mesh, mat) in [(&old, &matte), (&next, &matte), (&next, &glow)] {
        let scene = Scene::new(vec![
            Instance::new(mesh, Mat4::IDENTITY, mat).unwrap(),
            Instance::new(&keep, Mat4::IDENTITY, &glow).unwrap(),
        ]);
        renderer.set_ray_effects(&scene, effects)?;
        samples.push(renderer.post.begin(&ctx, [32; 2], Mat4::IDENTITY)?);
        renderer.post.accepted(None);
    }
    assert_ne!(samples[0], samples[1]);
    assert_eq!(samples[0], samples[2]);
    Ok(())
}
